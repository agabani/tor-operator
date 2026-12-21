use std::{
    io::{self, IsTerminal as _},
    time::Duration,
};

use opentelemetry::{
    KeyValue,
    metrics::{Meter, MeterProvider as _, NoopMeterProvider},
    trace::TracerProvider as _,
};
use opentelemetry_appender_tracing::layer::{OpenTelemetryTracingBridge, TracingSpanAttributes};
use opentelemetry_otlp::{
    ExporterBuildError, OTEL_EXPORTER_OTLP_ENDPOINT, OTEL_EXPORTER_OTLP_LOGS_ENDPOINT,
    OTEL_EXPORTER_OTLP_LOGS_PROTOCOL, OTEL_EXPORTER_OTLP_METRICS_ENDPOINT,
    OTEL_EXPORTER_OTLP_METRICS_PROTOCOL, OTEL_EXPORTER_OTLP_PROTOCOL,
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT, OTEL_EXPORTER_OTLP_TRACES_PROTOCOL, Protocol,
    WithExportConfig, WithTonicConfig, tonic_types::transport::ClientTlsConfig,
};
use opentelemetry_sdk::{
    Resource,
    logs::SdkLoggerProvider,
    metrics::{PeriodicReader, SdkMeterProvider, exporter::PushMetricExporter},
    trace::SdkTracerProvider,
};
use tracing::Subscriber;
use tracing_subscriber::{
    EnvFilter, Layer, layer::SubscriberExt as _, registry::LookupSpan, util::SubscriberInitExt as _,
};
use uuid::Uuid;

use super::{LogFormat, attribute, logs, scope, span};

type Result<T, E = Error> = std::result::Result<T, E>;

/// Reads an environment variable, with an empty one as unset.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What traces hold, whatever `RUST_LOG` is. `kube_runtime` adds what triggered a reconcile;
/// `kube_client` would add whole responses.
const TRACES: &str = "info,kube_client=off";

const OTEL_METRIC_EXPORT_INTERVAL: &str = "OTEL_METRIC_EXPORT_INTERVAL";

const OTEL_METRIC_EXPORT_INTERVAL_DEFAULT: Duration = Duration::from_mins(1);

const OTEL_SERVICE_NAME: &str = "OTEL_SERVICE_NAME";

const OTEL_RESOURCE_ATTRIBUTES: &str = "OTEL_RESOURCE_ATTRIBUTES";

/// The service name when neither `OTEL_SERVICE_NAME` nor `OTEL_RESOURCE_ATTRIBUTES` sets one.
const SERVICE_NAME: &str = "tor-operator";

const SERVICE_NAME_ATTRIBUTE: &str = "service.name";

/// Why telemetry could not be set up.
#[derive(Debug)]
pub enum Error {
    ExporterBuild(ExporterBuildError),
    InvalidConfiguration(String),
}

impl std::error::Error for Error {}

impl From<ExporterBuildError> for Error {
    fn from(error: ExporterBuildError) -> Self {
        Self::ExporterBuild(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ExporterBuild(error) => write!(f, "OTLP exporter error: {error}"),
            Self::InvalidConfiguration(message) => write!(f, "invalid configuration: {message}"),
        }
    }
}

/// An environment variable, as `std::env::var` reads it, with an empty one as unset.
#[must_use]
pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

pub struct Provider {
    logger: SdkLoggerProvider,
    meter: Option<SdkMeterProvider>,
    metric_export_interval: Duration,
    tracer: SdkTracerProvider,
}

impl Provider {
    /// Sets up the exporters that the `OTEL_*` variables in `env` ask for.
    ///
    /// # Errors
    ///
    /// Will return `Err` if a variable is invalid, or an exporter cannot be built.
    pub fn new(env: Env) -> Result<Self> {
        let resource = resource(env);
        let metric_export_interval = metric_export_interval(env)?;

        Ok(Self {
            logger: logger_provider(env, resource.clone())?,
            meter: meter_provider(env, resource.clone(), metric_export_interval)?,
            metric_export_interval,
            tracer: tracer_provider(env, resource)?,
        })
    }

    /// Exports nothing.
    #[must_use]
    pub fn without_exporters() -> Self {
        Self {
            logger: SdkLoggerProvider::builder().build(),
            meter: None,
            metric_export_interval: OTEL_METRIC_EXPORT_INTERVAL_DEFAULT,
            tracer: SdkTracerProvider::builder().build(),
        }
    }

    #[must_use]
    pub fn meter(&self) -> Meter {
        self.meter.as_ref().map_or_else(
            || NoopMeterProvider::new().meter_with_scope(scope()),
            |provider| provider.meter_with_scope(scope()),
        )
    }

    #[must_use]
    pub fn metric_export_interval(&self) -> Duration {
        self.metric_export_interval
    }

    pub fn init_tracing_subscriber(&self, log_format: LogFormat) {
        let logger_layer =
            logger_layer(&self.logger).with_filter(without_exporters(logs::filter_from_env()));

        let tracer_layer = span::layer(
            self.tracer.tracer_with_scope(scope()),
            without_exporters(EnvFilter::new(TRACES)),
        );

        let fmt_layer = logs::layer(log_format, io::stdout, io::stdout().is_terminal())
            .with_filter(logs::filter_from_env());

        tracing_subscriber::registry()
            .with(logger_layer)
            .with(tracer_layer)
            .with(fmt_layer)
            .init();
    }

    /// # Errors
    ///
    /// Will return `Err` if open telemetry providers could not shutdown.
    pub fn shutdown(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
        let mut shutdown_errors = Vec::new();
        if let Err(e) = self.tracer.shutdown() {
            shutdown_errors.push(format!("tracer provider: {e}"));
        }
        if let Some(meter) = &self.meter
            && let Err(e) = meter.shutdown()
        {
            shutdown_errors.push(format!("meter provider: {e}"));
        }
        if let Err(e) = self.logger.shutdown() {
            shutdown_errors.push(format!("logger provider: {e}"));
        }
        if !shutdown_errors.is_empty() {
            return Err(format!(
                "Failed to shutdown providers:{}",
                shutdown_errors.join("\n")
            )
            .into());
        }

        Ok(())
    }
}

/// To prevent a telemetry-induced-telemetry loop, OpenTelemetry's own internal
/// logging is properly suppressed. However, logs emitted by external components
/// (such as reqwest, tonic, etc.) are not suppressed as they do not propagate
/// OpenTelemetry context. Until this issue is addressed
/// <https://github.com/open-telemetry/opentelemetry-rust/issues/2877>,
/// filtering like this is the best way to suppress such logs.
///
/// This drops everything from `hyper`, `tonic`, `h2`, and `reqwest`.
///
/// Note: This filtering will also drop logs from these components even when
/// they are used outside of the OTLP Exporter.
fn without_exporters(filter: EnvFilter) -> EnvFilter {
    filter
        .add_directive("hyper=off".parse().unwrap())
        .add_directive("tonic=off".parse().unwrap())
        .add_directive("h2=off".parse().unwrap())
        .add_directive("reqwest=off".parse().unwrap())
}

#[derive(Clone, Copy, Debug)]
enum Signal {
    Logs,
    Metrics,
    Traces,
}

impl Signal {
    fn endpoint_variable(self) -> &'static str {
        match self {
            Self::Logs => OTEL_EXPORTER_OTLP_LOGS_ENDPOINT,
            Self::Metrics => OTEL_EXPORTER_OTLP_METRICS_ENDPOINT,
            Self::Traces => OTEL_EXPORTER_OTLP_TRACES_ENDPOINT,
        }
    }

    fn exporter_variable(self) -> &'static str {
        match self {
            Self::Logs => "OTEL_LOGS_EXPORTER",
            Self::Metrics => "OTEL_METRICS_EXPORTER",
            Self::Traces => "OTEL_TRACES_EXPORTER",
        }
    }

    fn protocol_variable(self) -> &'static str {
        match self {
            Self::Logs => OTEL_EXPORTER_OTLP_LOGS_PROTOCOL,
            Self::Metrics => OTEL_EXPORTER_OTLP_METRICS_PROTOCOL,
            Self::Traces => OTEL_EXPORTER_OTLP_TRACES_PROTOCOL,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exporter {
    Console,
    Otlp,
}

/// The exporters that the signal's `OTEL_*_EXPORTER` lists: none when it is unset.
fn exporters(env: Env, signal: Signal) -> Result<Vec<Exporter>> {
    let variable = signal.exporter_variable();
    env(variable)
        .iter()
        .flat_map(|value| value.split(','))
        .filter_map(|exporter| match exporter.trim() {
            "console" => Some(Ok(Exporter::Console)),
            "none" => None,
            "otlp" => Some(Ok(Exporter::Otlp)),
            other => Some(Err(Error::InvalidConfiguration(format!(
                "{variable} has an unknown exporter: {other}"
            )))),
        })
        .collect()
}

/// The signal's OTLP protocol, from its own variable or the shared one, by default
/// `http/protobuf`.
fn protocol(env: Env, signal: Signal) -> Result<Protocol> {
    let variable = signal.protocol_variable();
    match env(variable)
        .or_else(|| env(OTEL_EXPORTER_OTLP_PROTOCOL))
        .as_deref()
    {
        Some("grpc") => Ok(Protocol::Grpc),
        Some("http/json") => Ok(Protocol::HttpJson),
        None | Some("http/protobuf") => Ok(Protocol::HttpBinary),
        Some(other) => Err(Error::InvalidConfiguration(format!(
            "{variable} or {OTEL_EXPORTER_OTLP_PROTOCOL} has an unknown protocol: {other}"
        ))),
    }
}

fn metric_export_interval(env: Env) -> Result<Duration> {
    let Some(value) = env(OTEL_METRIC_EXPORT_INTERVAL) else {
        return Ok(OTEL_METRIC_EXPORT_INTERVAL_DEFAULT);
    };
    value
        .parse()
        .ok()
        .filter(|milliseconds| *milliseconds > 0)
        .map(Duration::from_millis)
        .ok_or_else(|| {
            Error::InvalidConfiguration(format!(
                "{OTEL_METRIC_EXPORT_INTERVAL} must be a number of milliseconds above 0"
            ))
        })
}

fn resource(env: Env) -> Resource {
    let attributes = resource_attributes(env).collect::<Vec<_>>();
    let service_name = env(OTEL_SERVICE_NAME)
        .or_else(|| {
            attributes
                .iter()
                .find(|attribute| attribute.key.as_str() == SERVICE_NAME_ATTRIBUTE)
                .map(|attribute| attribute.value.to_string())
        })
        .unwrap_or_else(|| SERVICE_NAME.into());

    Resource::builder_empty()
        .with_attributes([
            KeyValue::new("service.instance.id", Uuid::new_v4().to_string()),
            KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
        ])
        .with_attributes(attributes)
        .with_service_name(service_name)
        .build()
}

fn resource_attributes(env: Env) -> impl Iterator<Item = KeyValue> {
    env(OTEL_RESOURCE_ATTRIBUTES)
        .into_iter()
        .flat_map(|attributes| {
            attributes
                .split(',')
                .filter_map(|attribute| attribute.split_once('='))
                .map(|(key, value)| KeyValue::new(key.trim().to_owned(), value.trim().to_owned()))
                .collect::<Vec<_>>()
        })
}

fn logger_provider(env: Env, resource: Resource) -> Result<SdkLoggerProvider> {
    let mut provider_builder = SdkLoggerProvider::builder().with_resource(resource);

    for exporter in exporters(env, Signal::Logs)? {
        provider_builder = match exporter {
            Exporter::Console => {
                provider_builder.with_simple_exporter(opentelemetry_stdout::LogExporter::default())
            }
            Exporter::Otlp => {
                let builder = opentelemetry_otlp::LogExporter::builder();
                let exporter = match protocol(env, Signal::Logs)? {
                    Protocol::Grpc => {
                        grpc_exporter(builder.with_tonic(), env, Signal::Logs).build()
                    }
                    protocol => builder.with_http().with_protocol(protocol).build(),
                }?;
                provider_builder.with_batch_exporter(exporter)
            }
        };
    }

    Ok(provider_builder.build())
}

/// Exports logs, with the resource from the span that each is in.
fn logger_layer<S>(provider: &SdkLoggerProvider) -> impl Layer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    OpenTelemetryTracingBridge::builder(provider)
        .with_tracing_span_attributes(TracingSpanAttributes::allowlist([
            attribute::RESOURCE_KIND,
            attribute::RESOURCE_NAME,
            attribute::RESOURCE_NAMESPACE,
        ]))
        .build()
}

/// Returns nothing without an exporter, as a provider without one logs an error for each metric
/// that it would have to observe.
fn meter_provider(
    env: Env,
    resource: Resource,
    interval: Duration,
) -> Result<Option<SdkMeterProvider>> {
    let exporters = exporters(env, Signal::Metrics)?;
    if exporters.is_empty() {
        return Ok(None);
    }
    let mut provider_builder = SdkMeterProvider::builder().with_resource(resource);

    for exporter in exporters {
        provider_builder = match exporter {
            Exporter::Console => provider_builder.with_reader(periodic_reader(
                opentelemetry_stdout::MetricExporterBuilder::default().build(),
                interval,
            )),
            Exporter::Otlp => {
                let builder = opentelemetry_otlp::MetricExporter::builder();
                let exporter = match protocol(env, Signal::Metrics)? {
                    Protocol::Grpc => {
                        grpc_exporter(builder.with_tonic(), env, Signal::Metrics).build()
                    }
                    protocol => builder.with_http().with_protocol(protocol).build(),
                }?;
                provider_builder.with_reader(periodic_reader(exporter, interval))
            }
        };
    }

    Ok(Some(provider_builder.build()))
}

fn periodic_reader<E: PushMetricExporter>(exporter: E, interval: Duration) -> PeriodicReader<E> {
    PeriodicReader::builder(exporter)
        .with_interval(interval)
        .build()
}

fn tracer_provider(env: Env, resource: Resource) -> Result<SdkTracerProvider> {
    let mut provider_builder = SdkTracerProvider::builder().with_resource(resource);

    for exporter in exporters(env, Signal::Traces)? {
        provider_builder = match exporter {
            Exporter::Console => {
                provider_builder.with_simple_exporter(opentelemetry_stdout::SpanExporter::default())
            }
            Exporter::Otlp => {
                let builder = opentelemetry_otlp::SpanExporter::builder();
                let exporter = match protocol(env, Signal::Traces)? {
                    Protocol::Grpc => {
                        grpc_exporter(builder.with_tonic(), env, Signal::Traces).build()
                    }
                    protocol => builder.with_http().with_protocol(protocol).build(),
                }?;
                provider_builder.with_batch_exporter(exporter)
            }
        };
    }

    Ok(provider_builder.build())
}

/// The exporter builds itself from the `OTEL_EXPORTER_OTLP_*` variables, but trusts no
/// certificate authority for an `https` endpoint unless given the system's.
fn grpc_exporter<B: WithExportConfig + WithTonicConfig>(builder: B, env: Env, signal: Signal) -> B {
    let endpoint = env(signal.endpoint_variable()).or_else(|| env(OTEL_EXPORTER_OTLP_ENDPOINT));
    match endpoint.as_deref().and_then(grpc_tls_config) {
        Some(tls_config) => builder.with_tls_config(tls_config),
        None => builder,
    }
}

fn grpc_tls_config(endpoint: &str) -> Option<ClientTlsConfig> {
    endpoint
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        .then(|| ClientTlsConfig::new().with_native_roots())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use opentelemetry_sdk::{logs::InMemoryLogExporter, metrics::InMemoryMetricExporter};
    use tokio::time::timeout;

    use super::*;
    use crate::telemetry::{logged, span::tests::with_subscriber};

    fn env_of(variables: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let variables = variables
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect::<HashMap<_, _>>();
        move |name| variables.get(name).cloned()
    }

    #[test]
    fn exporters_list_returns_each_but_none() {
        // Arrange
        let env = env_of(&[("OTEL_LOGS_EXPORTER", "console, none,otlp")]);

        // Act
        let actual = exporters(&env, Signal::Logs).unwrap();

        // Assert
        assert_eq!(actual, [Exporter::Console, Exporter::Otlp]);
    }

    #[test]
    fn exporters_unknown_returns_invalid_configuration() {
        // Arrange
        let env = env_of(&[("OTEL_TRACES_EXPORTER", "jaeger")]);

        // Act
        let actual = exporters(&env, Signal::Traces);

        // Assert
        assert_eq!(
            actual.unwrap_err().to_string(),
            "invalid configuration: OTEL_TRACES_EXPORTER has an unknown exporter: jaeger"
        );
    }

    #[test]
    fn exporters_unset_returns_none() {
        // Act
        let actual = exporters(&env_of(&[]), Signal::Metrics).unwrap();

        // Assert
        assert_eq!(actual, []);
    }

    #[test]
    fn grpc_tls_config_http_returns_none() {
        // Act
        let actual = grpc_tls_config("http://localhost:4317");

        // Assert
        assert!(actual.is_none());
    }

    #[test]
    fn grpc_tls_config_https_in_any_case_returns_config() {
        // Arrange
        let endpoints = ["https://localhost:4317", "HTTPS://localhost:4317"];

        // Act
        let actual = endpoints.map(|endpoint| grpc_tls_config(endpoint).is_some());

        // Assert
        assert_eq!(actual, [true, true]);
    }

    #[tokio::test]
    async fn logger_layer_log_in_a_span_returns_it_with_only_the_resource() {
        // Arrange
        let exporter = InMemoryLogExporter::default();
        let provider = SdkLoggerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        let subscriber = tracing_subscriber::registry().with(logger_layer(&provider));

        // Act
        with_subscriber(subscriber, async {
            tracing::info_span!(
                "reconcile",
                { attribute::RESOURCE_KIND } = "OnionKey",
                { attribute::RESOURCE_NAME } = "web",
                { attribute::RESOURCE_NAMESPACE } = "shop",
                other = "other"
            )
            .in_scope(|| tracing::info!("updated"));
        })
        .await;

        // Assert
        let logs = exporter.get_emitted_logs().unwrap();
        let actual = logs[0]
            .record
            .attributes_iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect::<HashMap<_, _>>();
        assert_eq!(
            actual,
            HashMap::from([
                ("tor_operator.resource.kind", "OnionKey".into()),
                ("tor_operator.resource.name", "web".into()),
                ("tor_operator.resource.namespace", "shop".into()),
            ])
        );
    }

    #[test]
    fn metric_export_interval_set_returns_it() {
        // Arrange
        let env = env_of(&[("OTEL_METRIC_EXPORT_INTERVAL", "5000")]);

        // Act
        let actual = metric_export_interval(&env).unwrap();

        // Assert
        assert_eq!(actual, Duration::from_secs(5));
    }

    #[test]
    fn metric_export_interval_unset_returns_a_minute() {
        // Act
        let actual = metric_export_interval(&env_of(&[])).unwrap();

        // Assert
        assert_eq!(actual, Duration::from_mins(1));
    }

    #[test]
    fn metric_export_interval_zero_returns_invalid_configuration() {
        // Arrange
        let env = env_of(&[("OTEL_METRIC_EXPORT_INTERVAL", "0")]);

        // Act
        let actual = metric_export_interval(&env);

        // Assert
        assert!(actual.is_err());
    }

    #[tokio::test]
    async fn periodic_reader_interval_returns_metrics_after_it() {
        // Arrange
        let exporter = InMemoryMetricExporter::default();
        let provider = SdkMeterProvider::builder()
            .with_reader(periodic_reader(exporter.clone(), Duration::from_millis(1)))
            .build();

        // Act
        provider
            .meter("test")
            .u64_counter("test")
            .build()
            .add(1, &[]);

        // Assert
        let sent = async {
            while exporter.get_finished_metrics().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        timeout(Duration::from_secs(30), sent).await.unwrap();
    }

    #[test]
    fn protocol_own_variable_returns_it_over_the_shared_one() {
        // Arrange
        let env = env_of(&[
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
            ("OTEL_EXPORTER_OTLP_LOGS_PROTOCOL", "http/json"),
        ]);

        // Act
        let actual = [Signal::Logs, Signal::Metrics].map(|signal| protocol(&env, signal).unwrap());

        // Assert
        assert_eq!(actual, [Protocol::HttpJson, Protocol::Grpc]);
    }

    #[test]
    fn protocol_unknown_returns_invalid_configuration() {
        // Arrange
        let env = env_of(&[("OTEL_EXPORTER_OTLP_PROTOCOL", "http")]);

        // Act
        let actual = protocol(&env, Signal::Metrics);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn protocol_unset_returns_http_protobuf() {
        // Act
        let actual = protocol(&env_of(&[]), Signal::Traces).unwrap();

        // Assert
        assert_eq!(actual, Protocol::HttpBinary);
    }

    #[tokio::test]
    async fn provider_meter_no_exporter_returns_meter_that_logs_nothing() {
        // Arrange
        let provider = Provider::new(&env_of(&[])).unwrap();

        // Act
        let actual = logged(async {
            provider
                .meter()
                .u64_observable_gauge("test")
                .with_callback(|_| {})
                .build();
        })
        .await;

        // Assert
        assert_eq!(actual, Vec::<String>::new());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn provider_new_otlp_grpc_exporters_returns_provider() {
        // Arrange
        let env = env_of(&[
            ("OTEL_LOGS_EXPORTER", "otlp"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_TRACES_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "https://localhost:4317"),
        ]);

        // Act
        let actual = Provider::new(&env);

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn provider_new_otlp_http_exporters_returns_provider() {
        // Arrange
        let env = env_of(&[
            ("OTEL_LOGS_EXPORTER", "otlp"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_TRACES_EXPORTER", "otlp"),
        ]);

        // Act
        let actual = Provider::new(&env);

        // Assert
        assert!(actual.is_ok());
    }

    #[test]
    fn provider_shutdown_console_exporters_returns_ok() {
        // Arrange
        let provider = Provider::new(&env_of(&[
            ("OTEL_LOGS_EXPORTER", "console"),
            ("OTEL_METRICS_EXPORTER", "console"),
            ("OTEL_TRACES_EXPORTER", "console"),
        ]))
        .unwrap();

        // Act
        let actual = provider.shutdown();

        // Assert
        assert!(actual.is_ok());
    }

    #[test]
    fn resource_attributes_variable_returns_each_attribute() {
        // Arrange
        let env = env_of(&[("OTEL_RESOURCE_ATTRIBUTES", "team=shop, env = prod")]);

        // Act
        let actual = resource(&env);

        // Assert
        assert_eq!(
            [actual.get(&"team".into()), actual.get(&"env".into())],
            [Some("shop".into()), Some("prod".into())]
        );
    }

    #[test]
    fn resource_instance_id_in_attributes_returns_it() {
        // Arrange
        let env = env_of(&[("OTEL_RESOURCE_ATTRIBUTES", "service.instance.id=web")]);

        // Act
        let actual = resource(&env);

        // Assert
        assert_eq!(
            actual.get(&"service.instance.id".into()),
            Some("web".into())
        );
    }

    #[test]
    fn resource_returns_an_instance_id_of_its_own() {
        // Act
        let actual = [(); 2].map(|()| resource(&env_of(&[])).get(&"service.instance.id".into()));

        // Assert
        assert!(actual[0].is_some());
        assert_ne!(actual[0], actual[1]);
    }

    #[test]
    fn resource_returns_the_operator_version() {
        // Act
        let actual = resource(&env_of(&[]));

        // Assert
        assert_eq!(
            actual.get(&"service.version".into()),
            Some(env!("CARGO_PKG_VERSION").into())
        );
    }

    #[test]
    fn resource_service_name_in_attributes_returns_it() {
        // Arrange
        let env = env_of(&[("OTEL_RESOURCE_ATTRIBUTES", "service.name=other")]);

        // Act
        let actual = resource(&env);

        // Assert
        assert_eq!(actual.get(&"service.name".into()), Some("other".into()));
    }

    #[test]
    fn resource_service_name_unset_returns_tor_operator() {
        // Act
        let actual = resource(&env_of(&[]));

        // Assert
        assert_eq!(
            actual.get(&"service.name".into()),
            Some("tor-operator".into())
        );
    }

    #[test]
    fn resource_service_name_variable_returns_it_over_the_attributes() {
        // Arrange
        let env = env_of(&[
            ("OTEL_RESOURCE_ATTRIBUTES", "service.name=other"),
            ("OTEL_SERVICE_NAME", "tor-metrics"),
        ]);

        // Act
        let actual = resource(&env);

        // Assert
        assert_eq!(
            actual.get(&"service.name".into()),
            Some("tor-metrics".into())
        );
    }
}
