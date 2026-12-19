use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use clap::Args;
use opentelemetry::{
    KeyValue,
    metrics::{AsyncInstrument, Meter, MeterProvider as _},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpStream,
    time::timeout,
};

use crate::{
    commands::shutdown_signal::shutdown_signal,
    kubernetes::pod::layout::METRICS_ADDRESS,
    telemetry::{attribute, otel, scope},
    tor::{Metric, MetricKind, parse_metrics},
};

/// tor's page has about 32 kB.
const PAGE_LIMIT: usize = 1024 * 1024;

const PAGE_TIMEOUT: Duration = Duration::from_secs(5);

/// Keeps the metrics recent when they are sent.
const READS_PER_EXPORT: u32 = 4;

#[derive(Args, Debug, PartialEq, Eq)]
pub struct TorMetricsArgs {
    /// Kind of the resource the pod belongs to
    #[arg(long)]
    pub kind: String,

    /// Name of the resource
    #[arg(long)]
    pub name: String,

    /// Namespace of the resource
    #[arg(long)]
    pub namespace: String,

    /// Address of tor's `MetricsPort`
    #[arg(long, env, default_value = METRICS_ADDRESS)]
    pub tor_metrics_address: String,
}

/// The `tor-metrics` container's arguments, for the resource it belongs to.
pub(crate) fn container_args(kind: &str, name: &str, namespace: &str) -> Vec<String> {
    [
        "internal",
        "tor",
        "metrics",
        "--kind",
        kind,
        "--name",
        name,
        "--namespace",
        namespace,
    ]
    .map(str::to_string)
    .to_vec()
}

/// Sends tor's metrics until told to stop. While tor doesn't answer, it sends only that.
pub async fn run(args: &TorMetricsArgs, provider: &otel::Provider) {
    let meter = provider.meter().meter_with_scope(scope());

    tokio::select! {
        () = forward(args, Forwarder::new(args, meter), provider.metric_export_interval()) => {},
        () = shutdown_signal() => {},
    }
}

async fn forward(args: &TorMetricsArgs, mut forwarder: Forwarder, export_interval: Duration) {
    let mut reported = None;

    loop {
        let page = get_page(&args.tor_metrics_address).await;
        forwarder.set(page.as_deref().ok().map(parse_metrics));

        let error = page.err().map(|error| error.to_string());
        if error != reported {
            log_change(args, error.as_deref());
            reported = error;
        }

        tokio::time::sleep(export_interval / READS_PER_EXPORT).await;
    }
}

/// Logs that tor stopped answering, with the `error`, or that it answers again.
fn log_change(args: &TorMetricsArgs, error: Option<&str>) {
    let TorMetricsArgs {
        kind,
        name,
        namespace,
        ..
    } = args;

    if let Some(error) = error {
        tracing::warn!(
            name: "tor_operator.tor_metrics.read_failed",
            {
                { attribute::RESOURCE_KIND } = kind,
                { attribute::RESOURCE_NAMESPACE } = namespace,
                { attribute::RESOURCE_NAME } = name,
            },
            "could not read tor's metrics: {error}"
        );
    } else {
        tracing::info!(
            name: "tor_operator.tor_metrics.read_recovered",
            {
                { attribute::RESOURCE_KIND } = kind,
                { attribute::RESOURCE_NAMESPACE } = namespace,
                { attribute::RESOURCE_NAME } = name,
            },
            "reading tor's metrics again"
        );
    }
}

/// Reads no further than the page: tor keeps the connection open.
async fn get_page(address: &str) -> io::Result<String> {
    timeout(PAGE_TIMEOUT, async {
        let mut stream = BufReader::new(TcpStream::connect(address).await?);
        stream.write_all(b"GET /metrics HTTP/1.0\r\n\r\n").await?;

        let mut status_line = String::new();
        stream.read_line(&mut status_line).await?;
        if !status_line.starts_with("HTTP/1.0 200 ") {
            return Err(io::Error::other(format!(
                "tor answered {:?}",
                status_line.trim_end()
            )));
        }

        let mut page = vec![0; content_length(&mut stream).await?.min(PAGE_LIMIT)];
        stream.read_exact(&mut page).await?;
        String::from_utf8(page).map_err(io::Error::other)
    })
    .await?
}

/// Reads an answer's headers, for its `Content-Length`.
async fn content_length<S: AsyncBufRead + Unpin>(stream: &mut S) -> io::Result<usize> {
    let mut length = 0;

    loop {
        let mut header = String::new();
        stream.read_line(&mut header).await?;
        let Some((name, value)) = header.split_once(':') else {
            return Ok(length);
        };
        if name.eq_ignore_ascii_case("Content-Length") {
            length = value.trim().parse().map_err(io::Error::other)?;
        }
    }
}

/// Holds tor's latest metrics for the exporter, which asks for them when it sends.
struct Forwarder {
    attributes: Vec<KeyValue>,
    /// `None` while tor doesn't answer.
    latest: Arc<Mutex<Option<BTreeMap<String, Metric>>>>,
    meter: Meter,
    observed: BTreeSet<String>,
}

impl Forwarder {
    fn new(args: &TorMetricsArgs, meter: Meter) -> Self {
        let forwarder = Self {
            attributes: vec![
                KeyValue::new(attribute::RESOURCE_KIND, args.kind.clone()),
                KeyValue::new(attribute::RESOURCE_NAME, args.name.clone()),
                KeyValue::new(attribute::RESOURCE_NAMESPACE, args.namespace.clone()),
            ],
            latest: Arc::default(),
            meter,
            observed: BTreeSet::new(),
        };
        forwarder.observe_up();
        forwarder
    }

    /// tor's own metrics are gone when it doesn't answer, which no alert on their values sees.
    fn observe_up(&self) {
        let attributes = self.attributes.clone();
        let latest = Arc::clone(&self.latest);
        self.meter
            .u64_observable_gauge("tor_operator.tor.up")
            .with_description("Whether tor answers with its metrics.")
            .with_unit("1")
            .with_callback(move |observer| {
                let up = latest.lock().expect("no holder panics").is_some();
                observer.observe(up.into(), &attributes);
            })
            .build();
    }

    fn set(&mut self, metrics: Option<BTreeMap<String, Metric>>) {
        for (name, metric) in metrics.iter().flatten() {
            if self.observed.insert(name.clone()) {
                self.observe(name, metric);
            }
        }

        *self.latest.lock().expect("no holder panics") = metrics;
    }

    fn observe(&self, name: &str, metric: &Metric) {
        let callback = {
            let attributes = self.attributes.clone();
            let latest = Arc::clone(&self.latest);
            let name = name.to_string();
            move |observer: &dyn AsyncInstrument<f64>| {
                let latest = latest.lock().expect("no holder panics");
                for (labels, value) in latest
                    .iter()
                    .filter_map(|metrics| metrics.get(&name))
                    .flat_map(|metric| &metric.samples)
                {
                    let labels = labels
                        .iter()
                        .map(|(key, value)| KeyValue::new(key.clone(), value.clone()));
                    let attributes = attributes.iter().cloned().chain(labels);
                    observer.observe(*value, &attributes.collect::<Vec<_>>());
                }
            }
        };

        let name = name.to_string();
        let description = metric.description.clone();
        match metric.kind {
            MetricKind::Counter => {
                self.meter
                    .f64_observable_counter(name)
                    .with_description(description)
                    .with_callback(callback)
                    .build();
            }
            MetricKind::Gauge => {
                self.meter
                    .f64_observable_gauge(name)
                    .with_description(description)
                    .with_callback(callback)
                    .build();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::{net::TcpListener, time::Instant};

    use super::*;
    use crate::{
        cli::{InternalCommands, TorCommands, parse_internal},
        telemetry::{TestMetrics, logged},
    };

    const PAGE: &str = r#"
# TYPE tor_hs_app_read_bytes_total counter
tor_hs_app_read_bytes_total{onion="a",port="80"} 5
# TYPE tor_hs_intro_established_count gauge
tor_hs_intro_established_count{onion="a"} 6
"#;

    fn args() -> TorMetricsArgs {
        TorMetricsArgs {
            kind: "OnionService".into(),
            name: "web".into(),
            namespace: "shop".into(),
            tor_metrics_address: METRICS_ADDRESS.into(),
        }
    }

    /// The address of a tor that answers one request with `answer`, and keeps the connection open.
    async fn tor(answer: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 25];
            stream.read_exact(&mut request).await.unwrap();
            stream.write_all(answer.as_bytes()).await.unwrap();
            stream.read_to_end(&mut vec![]).await.unwrap();
        });
        address
    }

    #[test]
    fn container_args_returns_parsed_tor_metrics() {
        // Arrange
        let mut argv = vec!["tor-operator".to_string()];
        argv.extend(container_args("OnionService", "web", "shop"));

        // Act
        let actual = parse_internal(argv);

        // Assert
        let InternalCommands::Tor(TorCommands::Metrics(actual)) = actual else {
            panic!("not tor metrics");
        };
        assert_eq!(actual, args());
    }

    #[tokio::test]
    async fn forward_export_interval_returns_tor_read_more_than_once_in_it() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = TorMetricsArgs {
            tor_metrics_address: listener.local_addr().unwrap().to_string(),
            ..args()
        };
        let forwarder = Forwarder::new(&args, TestMetrics::new().provider.meter("test"));
        let export_interval = Duration::from_secs(1);
        let reads = async {
            listener.accept().await.unwrap();
            let first = Instant::now();
            listener.accept().await.unwrap();
            first.elapsed()
        };

        // Act
        let actual = tokio::select! {
            () = forward(&args, forwarder, export_interval) => unreachable!(),
            elapsed = reads => elapsed,
        };

        // Assert
        assert!(actual < export_interval, "{actual:?}");
    }

    #[test]
    fn forwarder_set_none_returns_no_metrics() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), test.provider.meter("test"));
        forwarder.set(Some(parse_metrics(PAGE)));

        // Act
        forwarder.set(None);

        // Assert
        assert_eq!(
            test.series("tor_hs_intro_established_count"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn forwarder_set_returns_metrics_with_their_resource() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), test.provider.meter("test"));

        // Act
        forwarder.set(Some(parse_metrics(PAGE)));

        // Assert
        assert_eq!(
            test.series("tor_hs_app_read_bytes_total"),
            [
                "port=80 tor_operator.resource.kind=OnionService tor_operator.resource.name=web tor_operator.resource.namespace=shop 5"
            ]
        );
    }

    #[test]
    fn forwarder_set_twice_returns_the_latest() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), test.provider.meter("test"));
        forwarder.set(Some(parse_metrics(PAGE)));

        // Act
        forwarder.set(Some(parse_metrics(&PAGE.replace("} 6", "} 3"))));

        // Assert
        assert_eq!(
            test.series("tor_hs_intro_established_count"),
            [
                "tor_operator.resource.kind=OnionService tor_operator.resource.name=web tor_operator.resource.namespace=shop 3"
            ]
        );
    }

    #[test]
    fn forwarder_up_returns_whether_tor_answers() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), test.provider.meter("test"));

        // Act
        let actual = [Some(BTreeMap::new()), None].map(|metrics| {
            forwarder.set(metrics);
            test.series("tor_operator.tor.up")
        });

        // Assert
        let resource = "tor_operator.resource.kind=OnionService tor_operator.resource.name=web tor_operator.resource.namespace=shop";
        assert_eq!(
            actual,
            [[format!("{resource} 1")], [format!("{resource} 0")]]
        );
    }

    #[tokio::test]
    async fn get_page_closed_connection_returns_error() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.read_exact(&mut [0; 25]).await.unwrap();
        });

        // Act
        let actual = get_page(&address).await;

        // Assert
        assert_eq!(actual.unwrap_err().to_string(), r#"tor answered """#);
    }

    #[tokio::test]
    async fn get_page_not_found_returns_error() {
        // Arrange
        let address = tor("HTTP/1.0 404 Not Found\r\n\r\n").await;

        // Act
        let actual = get_page(&address).await;

        // Assert
        assert_eq!(
            actual.unwrap_err().to_string(),
            r#"tor answered "HTTP/1.0 404 Not Found""#
        );
    }

    #[tokio::test]
    async fn get_page_ok_returns_the_page() {
        // Arrange
        let address = tor("HTTP/1.0 200 OK\r\nContent-Length: 4\r\n\r\na 1\n").await;

        // Act
        let actual = get_page(&address).await;

        // Assert
        assert_eq!(actual.unwrap(), "a 1\n");
    }

    #[tokio::test]
    async fn log_change_error_returns_it_with_the_resource() {
        // Act
        let actual = logged(async { log_change(&args(), Some("refused")) }).await;

        // Assert
        assert_eq!(
            actual,
            [
                r#"WARN could not read tor's metrics: refused tor_operator.resource.kind="OnionService" tor_operator.resource.namespace="shop" tor_operator.resource.name="web""#
            ]
        );
    }

    #[tokio::test]
    async fn log_change_no_error_returns_that_tor_answers_again() {
        // Act
        let actual = logged(async { log_change(&args(), None) }).await;

        // Assert
        assert_eq!(
            actual,
            [
                r#"INFO reading tor's metrics again tor_operator.resource.kind="OnionService" tor_operator.resource.namespace="shop" tor_operator.resource.name="web""#
            ]
        );
    }
}
