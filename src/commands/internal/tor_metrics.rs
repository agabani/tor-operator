use std::{
    collections::{BTreeMap, BTreeSet},
    future, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use clap::Args;
use k8s_openapi::jiff::{Timestamp, tz::TimeZone};
use opentelemetry::{
    KeyValue,
    metrics::{AsyncInstrument, Meter},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpStream,
    time::timeout,
};

use crate::{
    commands::shutdown_signal::shutdown_signal,
    kubernetes::pod::layout::{METRICS_ADDRESS, ONIONBALANCE_STATUS_SOCKET},
    telemetry::{attribute, otel},
    tor::{Metric, MetricKind, get_onionbalance_status, parse_metrics, parse_onionbalance_status},
};

/// tor's page has about 32 kB.
const PAGE_LIMIT: usize = 1024 * 1024;

const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Keeps the metrics recent when they are sent.
const READS_PER_EXPORT: u32 = 4;

const ONION_BALANCE: Source = Source {
    name: "Onion Balance",
    up: "tor_operator.onion_balance.up",
};

const TOR: Source = Source {
    name: "tor",
    up: "tor_operator.tor.up",
};

/// What metrics are read from.
struct Source {
    name: &'static str,

    /// The name of the metric that says whether it answers.
    up: &'static str,
}

type Metrics = BTreeMap<String, Metric>;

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

    /// Onion Balance's status socket, in the pod of an `OnionBalance`
    #[arg(long)]
    pub onionbalance_status_socket: Option<PathBuf>,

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

/// The `tor-metrics` container's further arguments, in the pod of an `OnionBalance`.
pub(crate) fn onionbalance_container_args() -> [String; 2] {
    ["--onionbalance-status-socket", ONIONBALANCE_STATUS_SOCKET].map(str::to_string)
}

/// Sends the metrics of tor, and of Onion Balance if it runs in the pod, until told to stop. While
/// one doesn't answer, it sends only that.
pub async fn run(args: &TorMetricsArgs, provider: &otel::Provider) {
    let meter = provider.meter();
    let export_interval = provider.metric_export_interval();

    let onion_balance = async {
        let Some(socket) = &args.onionbalance_status_socket else {
            return future::pending().await;
        };
        let forwarder = Forwarder::new(args, ONION_BALANCE, meter.clone());
        forward(args, forwarder, export_interval, async || {
            read_onion_balance(socket).await
        })
        .await;
    };
    let tor = forward(
        args,
        Forwarder::new(args, TOR, meter.clone()),
        export_interval,
        async || read_tor(&args.tor_metrics_address).await,
    );

    tokio::select! {
        () = onion_balance => {},
        () = shutdown_signal() => {},
        () = tor => {},
    }
}

async fn forward(
    args: &TorMetricsArgs,
    mut forwarder: Forwarder,
    export_interval: Duration,
    read: impl AsyncFn() -> io::Result<Metrics>,
) {
    let mut reported = None;

    loop {
        // Also before the first read, as what it reads starts at the same time.
        tokio::time::sleep(export_interval / READS_PER_EXPORT).await;

        let (metrics, error) = match read().await {
            Ok(metrics) => (Some(metrics), None),
            Err(error) => (None, Some(error.to_string())),
        };
        forwarder.set(metrics);
        if error != reported {
            log_change(args, forwarder.source.name, error.as_deref());
            reported = error;
        }
    }
}

/// Logs that `source` stopped answering, with the `error`, or that it answers again.
fn log_change(args: &TorMetricsArgs, source: &str, error: Option<&str>) {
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
            "could not read the metrics of {source}: {error}"
        );
    } else {
        tracing::info!(
            name: "tor_operator.tor_metrics.read_recovered",
            {
                { attribute::RESOURCE_KIND } = kind,
                { attribute::RESOURCE_NAMESPACE } = namespace,
                { attribute::RESOURCE_NAME } = name,
            },
            "reading the metrics of {source} again"
        );
    }
}

async fn read_onion_balance(socket: &Path) -> io::Result<Metrics> {
    let status = timeout(READ_TIMEOUT, get_onionbalance_status(socket)).await??;
    let now = Timestamp::now().to_zoned(TimeZone::UTC).datetime();
    parse_onionbalance_status(&status, now).map_err(io::Error::other)
}

async fn read_tor(address: &str) -> io::Result<Metrics> {
    get_page(address).await.map(|page| parse_metrics(&page))
}

/// Reads no further than the page: tor keeps the connection open.
async fn get_page(address: &str) -> io::Result<String> {
    timeout(READ_TIMEOUT, async {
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

/// Holds the latest metrics for the exporter, which asks for them when it sends.
struct Forwarder {
    attributes: Vec<KeyValue>,
    /// Kept while the source doesn't answer: a delta exporter would otherwise send a counter's
    /// whole value again when it answers.
    latest: Arc<Mutex<Metrics>>,
    meter: Meter,
    observed: BTreeSet<String>,
    source: Source,
    up: Arc<AtomicBool>,
}

impl Forwarder {
    fn new(args: &TorMetricsArgs, source: Source, meter: Meter) -> Self {
        let forwarder = Self {
            attributes: vec![
                KeyValue::new(attribute::RESOURCE_KIND, args.kind.clone()),
                KeyValue::new(attribute::RESOURCE_NAME, args.name.clone()),
                KeyValue::new(attribute::RESOURCE_NAMESPACE, args.namespace.clone()),
            ],
            latest: Arc::default(),
            meter,
            observed: BTreeSet::new(),
            source,
            up: Arc::default(),
        };
        forwarder.observe_up();
        forwarder
    }

    /// The other metrics keep their last values while the source doesn't answer, so only this tells.
    fn observe_up(&self) {
        let attributes = self.attributes.clone();
        let up = Arc::clone(&self.up);
        self.meter
            .u64_observable_gauge(self.source.up)
            .with_description(format!("Whether {} answers.", self.source.name))
            .with_unit("1")
            .with_callback(move |observer| {
                observer.observe(up.load(Ordering::Relaxed).into(), &attributes);
            })
            .build();
    }

    /// Sets what the source answered, or nothing if it didn't.
    fn set(&mut self, metrics: Option<Metrics>) {
        self.up.store(metrics.is_some(), Ordering::Relaxed);
        let Some(metrics) = metrics else {
            return;
        };

        for (name, metric) in &metrics {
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
                for (labels, value) in latest.get(&name).iter().flat_map(|metric| &metric.samples) {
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
                    .with_unit(metric.unit)
                    .with_callback(callback)
                    .build();
            }
            MetricKind::Gauge => {
                self.meter
                    .f64_observable_gauge(name)
                    .with_description(description)
                    .with_unit(metric.unit)
                    .with_callback(callback)
                    .build();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use opentelemetry::metrics::MeterProvider as _;
    use tokio::{net::TcpListener, sync::mpsc::unbounded_channel, time::Instant};

    use super::*;
    #[cfg(unix)]
    use crate::temp_dir::TempDir;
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
            onionbalance_status_socket: None,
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
    async fn forward_export_interval_returns_more_than_one_read_in_it() {
        // Arrange
        let args = args();
        let forwarder = Forwarder::new(&args, TOR, TestMetrics::new().provider.meter("test"));
        let export_interval = Duration::from_secs(1);
        let (sender, mut receiver) = unbounded_channel();
        let read = async || {
            sender.send(Instant::now()).unwrap();
            Ok(Metrics::new())
        };
        let reads = async {
            [
                receiver.recv().await.unwrap(),
                receiver.recv().await.unwrap(),
            ]
        };

        // Act
        let [first, second] = tokio::select! {
            () = forward(&args, forwarder, export_interval, read) => unreachable!(),
            reads = reads => reads,
        };

        // Assert
        let actual = second - first;
        assert!(actual < export_interval, "{actual:?}");
    }

    #[tokio::test]
    async fn forward_start_returns_the_first_read_after_a_wait() {
        // Arrange
        let args = args();
        let forwarder = Forwarder::new(&args, TOR, TestMetrics::new().provider.meter("test"));
        let export_interval = Duration::from_secs(1);
        let (sender, mut receiver) = unbounded_channel();
        let read = async || {
            sender.send(Instant::now()).unwrap();
            Ok(Metrics::new())
        };
        let start = Instant::now();

        // Act
        let first = tokio::select! {
            () = forward(&args, forwarder, export_interval, read) => unreachable!(),
            first = receiver.recv() => first.unwrap(),
        };

        // Assert
        let actual = first - start;
        assert!(actual >= export_interval / READS_PER_EXPORT, "{actual:?}");
    }

    #[test]
    fn forwarder_set_none_returns_the_last_metrics() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), TOR, test.provider.meter("test"));
        forwarder.set(Some(parse_metrics(PAGE)));

        // Act
        forwarder.set(None);
        let actual = test.series("tor_hs_intro_established_count");

        // Assert
        assert_eq!(
            actual,
            [
                "tor_operator.resource.kind=OnionService tor_operator.resource.name=web tor_operator.resource.namespace=shop 6"
            ]
        );
    }

    #[test]
    fn forwarder_set_returns_metrics_with_their_resource() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), TOR, test.provider.meter("test"));

        // Act
        forwarder.set(Some(parse_metrics(PAGE)));
        let actual = test.series("tor_hs_app_read_bytes_total");

        // Assert
        assert_eq!(
            actual,
            [
                "port=80 tor_operator.resource.kind=OnionService tor_operator.resource.name=web tor_operator.resource.namespace=shop 5"
            ]
        );
    }

    #[test]
    fn forwarder_set_twice_returns_the_latest() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), TOR, test.provider.meter("test"));
        forwarder.set(Some(parse_metrics(PAGE)));

        // Act
        forwarder.set(Some(parse_metrics(&PAGE.replace("} 6", "} 3"))));
        let actual = test.series("tor_hs_intro_established_count");

        // Assert
        assert_eq!(
            actual,
            [
                "tor_operator.resource.kind=OnionService tor_operator.resource.name=web tor_operator.resource.namespace=shop 3"
            ]
        );
    }

    #[test]
    fn forwarder_up_returns_whether_tor_answers() {
        // Arrange
        let test = TestMetrics::new();
        let mut forwarder = Forwarder::new(&args(), TOR, test.provider.meter("test"));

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
        let actual = logged(async { log_change(&args(), "tor", Some("refused")) }).await;

        // Assert
        assert_eq!(
            actual,
            [
                r#"WARN could not read the metrics of tor: refused tor_operator.resource.kind="OnionService" tor_operator.resource.namespace="shop" tor_operator.resource.name="web""#
            ]
        );
    }

    #[tokio::test]
    async fn log_change_no_error_returns_that_tor_answers_again() {
        // Act
        let actual = logged(async { log_change(&args(), "tor", None) }).await;

        // Assert
        assert_eq!(
            actual,
            [
                r#"INFO reading the metrics of tor again tor_operator.resource.kind="OnionService" tor_operator.resource.namespace="shop" tor_operator.resource.name="web""#
            ]
        );
    }

    #[test]
    fn onionbalance_container_args_returns_parsed_socket() {
        // Arrange
        let mut argv = vec!["tor-operator".to_string()];
        argv.extend(container_args("OnionBalance", "web", "shop"));
        argv.extend(onionbalance_container_args());

        // Act
        let actual = parse_internal(argv);

        // Assert
        let InternalCommands::Tor(TorCommands::Metrics(actual)) = actual else {
            panic!("not tor metrics");
        };
        assert_eq!(
            actual.onionbalance_status_socket,
            Some("/run/onionbalance/status".into())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_onion_balance_socket_returns_metrics() {
        // Arrange
        let dir = TempDir::new("tor-metrics-onion-balance");
        let socket = dir.0.join("status");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let status = br#"{"services": [{"instances": [{"introPointsNum": 3}]}]}"#;
            stream.write_all(status).await.unwrap();
        });

        // Act
        let actual = read_onion_balance(&socket).await.unwrap();

        // Assert
        let points = &actual["tor_operator.onion_balance.onion_service.introduction_points"];
        assert!(points.samples.values().eq(&[3.0]), "{points:?}");
    }
}
