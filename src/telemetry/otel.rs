use std::{
    collections::HashMap,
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
    ExporterBuildError, WithExportConfig, WithHttpConfig, WithTonicConfig,
    tonic_types::{metadata::MetadataMap, transport::ClientTlsConfig},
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

use super::{
    LogFormat, OtelArgs, OtelExporter, OtlpCompression, OtlpProtocol, attribute, logs, scope, span,
};

type Result<T, E = Error> = std::result::Result<T, E>;

/// What traces hold, whatever `RUST_LOG` is. `kube_runtime` adds what triggered a reconcile;
/// `kube_client` would add whole responses.
const TRACES: &str = "info,kube_client=off";

/// Why telemetry could not be set up.
#[derive(Debug)]
pub enum Error {
    ExporterBuild(ExporterBuildError),
    MissingConfiguration(&'static str),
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
            Self::MissingConfiguration(message) => write!(f, "missing configuration: {message}"),
        }
    }
}

pub struct Provider {
    logger: SdkLoggerProvider,
    meter: Option<SdkMeterProvider>,
    metric_export_interval: Duration,
    tracer: SdkTracerProvider,
}

impl Provider {
    /// # Errors
    ///
    /// Will return `Err` if OTEL endpoint or protocol configuration is missing.
    pub fn new(args: &OtelArgs) -> Result<Self> {
        let resource = resource(args);

        Ok(Self {
            logger: logger_provider(args, resource.clone())?,
            meter: meter_provider(args, resource.clone())?,
            metric_export_interval: Duration::from_millis(args.otel_metric_export_interval),
            tracer: tracer_provider(args, resource)?,
        })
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

fn resource(args: &OtelArgs) -> Resource {
    Resource::builder()
        .with_attributes([
            KeyValue::new("service.instance.id", Uuid::new_v4().to_string()),
            KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
        ])
        .with_attributes(resource_attributes(args))
        .with_service_name(args.otel_service_name.clone())
        .build()
}

fn resource_attributes(args: &OtelArgs) -> impl Iterator<Item = KeyValue> {
    args.otel_resource_attributes
        .iter()
        .flat_map(|attributes| attributes.split(','))
        .filter_map(|attribute| attribute.split_once('='))
        .map(|(key, value)| KeyValue::new(key.trim().to_owned(), value.trim().to_owned()))
}

#[derive(Clone, Copy, Debug)]
enum Signal {
    Logs,
    Metrics,
    Traces,
}

impl Signal {
    fn endpoint_path(self) -> &'static str {
        match self {
            Self::Logs => "/v1/logs",
            Self::Metrics => "/v1/metrics",
            Self::Traces => "/v1/traces",
        }
    }

    fn missing_endpoint(self) -> &'static str {
        match self {
            Self::Logs => {
                "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT or OTEL_EXPORTER_OTLP_ENDPOINT must be set"
            }
            Self::Metrics => {
                "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT or OTEL_EXPORTER_OTLP_ENDPOINT must be set"
            }
            Self::Traces => {
                "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT or OTEL_EXPORTER_OTLP_ENDPOINT must be set"
            }
        }
    }

    fn missing_protocol(self) -> &'static str {
        match self {
            Self::Logs => {
                "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL or OTEL_EXPORTER_OTLP_PROTOCOL must be set"
            }
            Self::Metrics => {
                "OTEL_EXPORTER_OTLP_METRICS_PROTOCOL or OTEL_EXPORTER_OTLP_PROTOCOL must be set"
            }
            Self::Traces => {
                "OTEL_EXPORTER_OTLP_TRACES_PROTOCOL or OTEL_EXPORTER_OTLP_PROTOCOL must be set"
            }
        }
    }

    fn options(self, args: &OtelArgs) -> OtlpOptions<'_> {
        match self {
            Self::Logs => OtlpOptions {
                compression: args.otel_exporter_otlp_logs_compression,
                endpoint: args.otel_exporter_otlp_logs_endpoint.as_deref(),
                headers: args.otel_exporter_otlp_logs_headers.as_deref(),
                protocol: args.otel_exporter_otlp_logs_protocol,
                timeout: args.otel_exporter_otlp_logs_timeout,
            },
            Self::Metrics => OtlpOptions {
                compression: args.otel_exporter_otlp_metrics_compression,
                endpoint: args.otel_exporter_otlp_metrics_endpoint.as_deref(),
                headers: args.otel_exporter_otlp_metrics_headers.as_deref(),
                protocol: args.otel_exporter_otlp_metrics_protocol,
                timeout: args.otel_exporter_otlp_metrics_timeout,
            },
            Self::Traces => OtlpOptions {
                compression: args.otel_exporter_otlp_traces_compression,
                endpoint: args.otel_exporter_otlp_traces_endpoint.as_deref(),
                headers: args.otel_exporter_otlp_traces_headers.as_deref(),
                protocol: args.otel_exporter_otlp_traces_protocol,
                timeout: args.otel_exporter_otlp_traces_timeout,
            },
        }
    }
}

/// The OTLP exporter options as given, for one signal or shared by all of them.
#[derive(Clone, Copy, Default)]
struct OtlpOptions<'a> {
    compression: Option<OtlpCompression>,
    endpoint: Option<&'a str>,
    headers: Option<&'a str>,
    protocol: Option<OtlpProtocol>,
    timeout: Option<u64>,
}

impl<'a> OtlpOptions<'a> {
    fn shared(args: &'a OtelArgs) -> Self {
        Self {
            compression: args.otel_exporter_otlp_compression,
            endpoint: args.otel_exporter_otlp_endpoint.as_deref(),
            headers: args.otel_exporter_otlp_headers.as_deref(),
            protocol: args.otel_exporter_otlp_protocol,
            timeout: Some(args.otel_exporter_otlp_timeout),
        }
    }
}

/// One signal's OTLP exporter settings: each is the signal's own option when
/// set, otherwise the shared one.
#[cfg_attr(test, derive(Debug, PartialEq))]
struct OtlpSettings<'a> {
    compression: Option<OtlpCompression>,
    endpoint: String,
    headers: Option<&'a str>,
    protocol: OtlpProtocol,
    timeout: Duration,
}

impl<'a> OtlpSettings<'a> {
    fn from_args(args: &'a OtelArgs, signal: Signal) -> Result<Self> {
        Self::new(signal, signal.options(args), OtlpOptions::shared(args))
    }

    fn new(signal: Signal, own: OtlpOptions<'a>, shared: OtlpOptions<'a>) -> Result<Self> {
        let protocol = own
            .protocol
            .or(shared.protocol)
            .ok_or_else(|| Error::MissingConfiguration(signal.missing_protocol()))?;

        let endpoint = match (own.endpoint, shared.endpoint, protocol) {
            (Some(endpoint), _, _) | (None, Some(endpoint), OtlpProtocol::Grpc) => endpoint.into(),
            (None, Some(endpoint), OtlpProtocol::HttpJson | OtlpProtocol::HttpProtobuf) => {
                format!("{endpoint}{}", signal.endpoint_path())
            }
            (None, None, _) => {
                return Err(Error::MissingConfiguration(signal.missing_endpoint()));
            }
        };

        Ok(Self {
            compression: own.compression.or(shared.compression),
            endpoint,
            headers: own.headers.or(shared.headers),
            protocol,
            timeout: Duration::from_millis(own.timeout.or(shared.timeout).unwrap_or_default()),
        })
    }
}

fn logger_provider(args: &OtelArgs, resource: Resource) -> Result<SdkLoggerProvider> {
    let mut provider_builder = SdkLoggerProvider::builder().with_resource(resource);

    let Some(exporter) = &args.otel_logs_exporter else {
        return Ok(provider_builder.build());
    };

    if exporter.contains(&OtelExporter::Console) {
        let exporter_builder = opentelemetry_stdout::LogExporter::default();
        provider_builder = provider_builder.with_simple_exporter(exporter_builder);
    }

    if exporter.contains(&OtelExporter::Otlp) {
        let settings = OtlpSettings::from_args(args, Signal::Logs)?;
        let builder = opentelemetry_otlp::LogExporter::builder();

        let exporter = match settings.protocol {
            OtlpProtocol::Grpc => grpc_exporter(builder.with_tonic(), &settings).build()?,
            OtlpProtocol::HttpJson | OtlpProtocol::HttpProtobuf => {
                http_exporter(builder.with_http(), &settings).build()?
            }
        };

        provider_builder = provider_builder.with_batch_exporter(exporter);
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
fn meter_provider(args: &OtelArgs, resource: Resource) -> Result<Option<SdkMeterProvider>> {
    let Some(exporter) = &args.otel_metrics_exporter else {
        return Ok(None);
    };
    let mut provider_builder = SdkMeterProvider::builder().with_resource(resource);
    let interval = Duration::from_millis(args.otel_metric_export_interval);

    if exporter.contains(&OtelExporter::Console) {
        let exporter_builder = opentelemetry_stdout::MetricExporterBuilder::default();
        provider_builder =
            provider_builder.with_reader(periodic_reader(exporter_builder.build(), interval));
    }

    if exporter.contains(&OtelExporter::Otlp) {
        let settings = OtlpSettings::from_args(args, Signal::Metrics)?;
        let builder = opentelemetry_otlp::MetricExporter::builder();

        let exporter = match settings.protocol {
            OtlpProtocol::Grpc => grpc_exporter(builder.with_tonic(), &settings).build()?,
            OtlpProtocol::HttpJson | OtlpProtocol::HttpProtobuf => {
                http_exporter(builder.with_http(), &settings).build()?
            }
        };

        provider_builder = provider_builder.with_reader(periodic_reader(exporter, interval));
    }

    Ok(Some(provider_builder.build()))
}

fn periodic_reader<E: PushMetricExporter>(exporter: E, interval: Duration) -> PeriodicReader<E> {
    PeriodicReader::builder(exporter)
        .with_interval(interval)
        .build()
}

fn tracer_provider(args: &OtelArgs, resource: Resource) -> Result<SdkTracerProvider> {
    let mut provider_builder = SdkTracerProvider::builder().with_resource(resource);

    let Some(exporter) = &args.otel_traces_exporter else {
        return Ok(provider_builder.build());
    };

    if exporter.contains(&OtelExporter::Console) {
        let exporter_builder = opentelemetry_stdout::SpanExporter::default();
        provider_builder = provider_builder.with_simple_exporter(exporter_builder);
    }

    if exporter.contains(&OtelExporter::Otlp) {
        let settings = OtlpSettings::from_args(args, Signal::Traces)?;
        let builder = opentelemetry_otlp::SpanExporter::builder();

        let exporter = match settings.protocol {
            OtlpProtocol::Grpc => grpc_exporter(builder.with_tonic(), &settings).build()?,
            OtlpProtocol::HttpJson | OtlpProtocol::HttpProtobuf => {
                http_exporter(builder.with_http(), &settings).build()?
            }
        };

        provider_builder = provider_builder.with_batch_exporter(exporter);
    }

    Ok(provider_builder.build())
}

fn grpc_exporter<B: WithExportConfig + WithTonicConfig>(builder: B, settings: &OtlpSettings) -> B {
    let mut builder = builder
        .with_endpoint(settings.endpoint.clone())
        .with_metadata(parse_headers_metadata_map(settings.headers))
        .with_protocol(settings.protocol.into())
        .with_timeout(settings.timeout);

    if let Some(compression) = settings.compression {
        builder = builder.with_compression(compression.into());
    }

    if let Some(tls_config) = grpc_tls_config(&settings.endpoint) {
        builder = builder.with_tls_config(tls_config);
    }

    builder
}

fn http_exporter<B: WithExportConfig + WithHttpConfig>(builder: B, settings: &OtlpSettings) -> B {
    let mut builder = builder
        .with_endpoint(settings.endpoint.clone())
        .with_headers(parse_headers_hashmap(settings.headers))
        .with_protocol(settings.protocol.into())
        .with_timeout(settings.timeout);

    if let Some(compression) = settings.compression {
        builder = builder.with_compression(compression.into());
    }

    builder
}

fn parse_headers_hashmap(headers: Option<&str>) -> HashMap<String, String> {
    headers.map_or_default(|headers| {
        parse_headers(headers)
            .map(|(key, value)| (key.into(), value.into()))
            .collect()
    })
}

fn parse_headers_metadata_map(headers: Option<&str>) -> MetadataMap {
    headers.map_or_default(|headers| {
        MetadataMap::from_headers(
            parse_headers(headers)
                .filter_map(|(key, value)| Some((key.parse().ok()?, value.parse().ok()?)))
                .collect(),
        )
    })
}

fn parse_headers(headers: &str) -> impl Iterator<Item = (&str, &str)> {
    headers
        .split(',')
        .map(|header| header.split_once('=').unwrap_or((header, "")))
}

/// The gRPC exporter's default TLS config enables no trust roots, so every certificate fails verification.
/// Enable the platform's trusted certs.
fn grpc_tls_config(endpoint: &str) -> Option<ClientTlsConfig> {
    endpoint
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        .then(|| ClientTlsConfig::new().with_native_roots())
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;
    use opentelemetry_sdk::{logs::InMemoryLogExporter, metrics::InMemoryMetricExporter};
    use tokio::time::timeout;

    use super::*;
    use crate::telemetry::{logged, span::tests::with_subscriber};

    #[derive(clap::Parser)]
    struct Command {
        #[command(flatten)]
        args: OtelArgs,
    }

    fn args(options: &[&str]) -> OtelArgs {
        Command::try_parse_from(std::iter::once(&"test").chain(options))
            .unwrap()
            .args
    }

    fn otlp_args(protocol: &str, endpoint: &str) -> OtelArgs {
        let logs_endpoint = format!("{endpoint}/logs");
        let metrics_endpoint = format!("{endpoint}/metrics");
        let traces_endpoint = format!("{endpoint}/traces");
        args(&[
            "--otel-logs-exporter",
            "otlp",
            "--otel-metrics-exporter",
            "otlp",
            "--otel-traces-exporter",
            "otlp",
            "--otel-exporter-otlp-compression",
            "gzip",
            "--otel-exporter-otlp-headers",
            "key1=value1",
            "--otel-exporter-otlp-logs-endpoint",
            &logs_endpoint,
            "--otel-exporter-otlp-logs-protocol",
            protocol,
            "--otel-exporter-otlp-metrics-endpoint",
            &metrics_endpoint,
            "--otel-exporter-otlp-metrics-protocol",
            protocol,
            "--otel-exporter-otlp-timeout",
            "100",
            "--otel-exporter-otlp-traces-endpoint",
            &traces_endpoint,
            "--otel-exporter-otlp-traces-protocol",
            protocol,
        ])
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
    fn otlp_settings_from_args_each_signal_returns_its_own_options() {
        // Arrange
        let args = otlp_args("grpc", "http://collector:4317");

        // Act
        let actual = [Signal::Logs, Signal::Metrics, Signal::Traces]
            .map(|signal| OtlpSettings::from_args(&args, signal).unwrap().endpoint);

        // Assert
        assert_eq!(
            actual,
            [
                "http://collector:4317/logs",
                "http://collector:4317/metrics",
                "http://collector:4317/traces",
            ]
        );
    }

    #[test]
    fn otlp_settings_new_no_endpoint_returns_missing_configuration() {
        // Arrange
        let shared = OtlpOptions {
            protocol: Some(OtlpProtocol::Grpc),
            ..Default::default()
        };

        // Act
        let actual = OtlpSettings::new(Signal::Logs, OtlpOptions::default(), shared);

        // Assert
        assert_eq!(
            actual.unwrap_err().to_string(),
            "missing configuration: OTEL_EXPORTER_OTLP_LOGS_ENDPOINT or OTEL_EXPORTER_OTLP_ENDPOINT must be set"
        );
    }

    #[test]
    fn otlp_settings_new_no_protocol_returns_missing_configuration() {
        // Arrange
        let shared = OtlpOptions {
            endpoint: Some("http://shared:4317"),
            ..Default::default()
        };

        // Act
        let actual = OtlpSettings::new(Signal::Traces, OtlpOptions::default(), shared);

        // Assert
        assert_eq!(
            actual.unwrap_err().to_string(),
            "missing configuration: OTEL_EXPORTER_OTLP_TRACES_PROTOCOL or OTEL_EXPORTER_OTLP_PROTOCOL must be set"
        );
    }

    #[test]
    fn otlp_settings_new_own_endpoint_returns_it_unchanged() {
        // Arrange
        let own = OtlpOptions {
            endpoint: Some("http://own:4318/custom"),
            ..Default::default()
        };
        let shared = OtlpOptions {
            endpoint: Some("http://shared:4318"),
            protocol: Some(OtlpProtocol::HttpProtobuf),
            ..Default::default()
        };

        // Act
        let actual = OtlpSettings::new(Signal::Logs, own, shared).unwrap();

        // Assert
        assert_eq!(actual.endpoint, "http://own:4318/custom");
    }

    #[test]
    fn otlp_settings_new_own_options_returns_them_over_the_shared_ones() {
        // Arrange
        let own = OtlpOptions {
            compression: Some(OtlpCompression::Zstd),
            endpoint: Some("http://own:4317"),
            headers: Some("own=1"),
            protocol: Some(OtlpProtocol::Grpc),
            timeout: Some(1),
        };
        let shared = OtlpOptions {
            compression: Some(OtlpCompression::Gzip),
            endpoint: Some("http://shared:4318"),
            headers: Some("shared=1"),
            protocol: Some(OtlpProtocol::HttpJson),
            timeout: Some(2),
        };

        // Act
        let actual = OtlpSettings::new(Signal::Metrics, own, shared).unwrap();

        // Assert
        assert_eq!(
            actual,
            OtlpSettings {
                compression: Some(OtlpCompression::Zstd),
                endpoint: "http://own:4317".into(),
                headers: Some("own=1"),
                protocol: OtlpProtocol::Grpc,
                timeout: Duration::from_millis(1),
            }
        );
    }

    #[test]
    fn otlp_settings_new_shared_endpoint_with_grpc_returns_it_unchanged() {
        // Arrange
        let shared = OtlpOptions {
            endpoint: Some("http://shared:4317"),
            protocol: Some(OtlpProtocol::Grpc),
            ..Default::default()
        };

        // Act
        let actual = OtlpSettings::new(Signal::Metrics, OtlpOptions::default(), shared).unwrap();

        // Assert
        assert_eq!(actual.endpoint, "http://shared:4317");
    }

    #[test]
    fn otlp_settings_new_shared_endpoint_with_http_returns_the_signal_path() {
        // Arrange
        let shared = OtlpOptions {
            endpoint: Some("http://shared:4318"),
            protocol: Some(OtlpProtocol::HttpProtobuf),
            ..Default::default()
        };

        // Act
        let actual = [Signal::Logs, Signal::Metrics, Signal::Traces].map(|signal| {
            OtlpSettings::new(signal, OtlpOptions::default(), shared)
                .unwrap()
                .endpoint
        });

        // Assert
        assert_eq!(
            actual,
            [
                "http://shared:4318/v1/logs",
                "http://shared:4318/v1/metrics",
                "http://shared:4318/v1/traces",
            ]
        );
    }

    #[test]
    fn otlp_settings_new_shared_options_returns_them() {
        // Arrange
        let shared = OtlpOptions {
            compression: Some(OtlpCompression::Gzip),
            endpoint: Some("http://shared:4318"),
            headers: Some("shared=1"),
            protocol: Some(OtlpProtocol::HttpJson),
            timeout: Some(2),
        };

        // Act
        let actual = OtlpSettings::new(Signal::Traces, OtlpOptions::default(), shared).unwrap();

        // Assert
        assert_eq!(
            actual,
            OtlpSettings {
                compression: Some(OtlpCompression::Gzip),
                endpoint: "http://shared:4318/v1/traces".into(),
                headers: Some("shared=1"),
                protocol: OtlpProtocol::HttpJson,
                timeout: Duration::from_millis(2),
            }
        );
    }

    #[test]
    fn parse_headers_hashmap_pairs_returns_each_header() {
        // Act
        let actual = parse_headers_hashmap(Some("key1=value1,key2=value2,key3="));

        // Assert
        assert_eq!(
            actual,
            HashMap::from([
                ("key1".into(), "value1".into()),
                ("key2".into(), "value2".into()),
                ("key3".into(), String::new()),
            ])
        );
    }

    #[test]
    fn parse_headers_metadata_map_pairs_returns_each_header() {
        // Act
        let actual = parse_headers_metadata_map(Some("key1=value1,key2=value2,key3="));

        // Assert
        assert_eq!(
            ["key1", "key2", "key3"].map(|key| actual.get(key).unwrap()),
            ["value1", "value2", ""]
        );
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

    #[tokio::test]
    async fn provider_meter_no_exporter_returns_meter_that_logs_nothing() {
        // Arrange
        let provider = Provider::new(&args(&[])).unwrap();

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

    #[test]
    fn provider_new_no_exporters_returns_provider() {
        // Arrange
        let args = args(&[]);

        // Act
        let actual = Provider::new(&args);

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn provider_new_otlp_grpc_exporters_returns_provider() {
        // Arrange
        let args = otlp_args("grpc", "https://localhost:4317");

        // Act
        let actual = Provider::new(&args);

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn provider_new_otlp_http_exporters_returns_provider() {
        // Arrange
        let args = otlp_args("http/protobuf", "http://localhost:4318");

        // Act
        let actual = Provider::new(&args);

        // Assert
        assert!(actual.is_ok());
    }

    #[test]
    fn provider_shutdown_console_exporters_returns_ok() {
        // Arrange
        let provider = Provider::new(&args(&[
            "--otel-logs-exporter",
            "console",
            "--otel-metrics-exporter",
            "console",
            "--otel-traces-exporter",
            "console",
        ]))
        .unwrap();

        // Act
        let actual = provider.shutdown();

        // Assert
        assert!(actual.is_ok());
    }

    #[test]
    fn resource_attributes_option_returns_each_attribute() {
        // Arrange
        let args = args(&["--otel-resource-attributes", "team=shop, env = prod"]);

        // Act
        let actual = resource(&args);

        // Assert
        assert_eq!(
            [actual.get(&"team".into()), actual.get(&"env".into())],
            [Some("shop".into()), Some("prod".into())]
        );
    }

    #[test]
    fn resource_instance_id_in_attributes_returns_it() {
        // Arrange
        let args = args(&["--otel-resource-attributes", "service.instance.id=web"]);

        // Act
        let actual = resource(&args);

        // Assert
        assert_eq!(
            actual.get(&"service.instance.id".into()),
            Some("web".into())
        );
    }

    #[test]
    fn resource_returns_an_instance_id_of_its_own() {
        // Act
        let actual = [(); 2].map(|()| resource(&args(&[])).get(&"service.instance.id".into()));

        // Assert
        assert!(actual[0].is_some());
        assert_ne!(actual[0], actual[1]);
    }

    #[test]
    fn resource_returns_the_operator_version() {
        // Act
        let actual = resource(&args(&[]));

        // Assert
        assert_eq!(
            actual.get(&"service.version".into()),
            Some(env!("CARGO_PKG_VERSION").into())
        );
    }

    #[test]
    fn resource_service_name_in_attributes_returns_the_service_name_option() {
        // Arrange
        let args = args(&["--otel-resource-attributes", "service.name=other"]);

        // Act
        let actual = resource(&args);

        // Assert
        assert_eq!(
            actual.get(&"service.name".into()),
            Some("tor-operator".into())
        );
    }
}
