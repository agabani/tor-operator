use std::{collections::HashMap, time::Duration};

use opentelemetry::{KeyValue, trace::TracerProvider as _};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_otlp::{
    Compression, Protocol, WithExportConfig, WithHttpConfig, WithTonicConfig,
    tonic_types::{metadata::MetadataMap, transport::ClientTlsConfig},
};
use opentelemetry_sdk::{
    logs::SdkLoggerProvider, metrics::SdkMeterProvider, trace::SdkTracerProvider,
};
use tracing_opentelemetry::OpenTelemetryLayer;
use tracing_subscriber::{
    EnvFilter, Layer as _, layer::SubscriberExt as _, util::SubscriberInitExt as _,
};

use crate::{
    Error, Result,
    cli::{
        CliArgs, CliArgsOtelExporter, CliArgsOtelExporterOtlpCompression,
        CliArgsOtelExporterOtlpProtocol,
    },
};

pub struct Provider {
    logger: SdkLoggerProvider,
    meter: SdkMeterProvider,
    service_name: String,
    tracer: SdkTracerProvider,
}

impl Provider {
    /// # Errors
    ///
    /// Will return `Err` if OTEL endpoint or protocol configuration is missing.
    pub fn new(cli: &CliArgs) -> Result<Self> {
        Ok(Self {
            logger: logger_provider(cli)?,
            meter: meter_provider(cli)?,
            service_name: service_name(cli),
            tracer: tracer_provider(cli)?,
        })
    }

    #[must_use]
    pub fn meter(&self) -> &SdkMeterProvider {
        &self.meter
    }

    pub fn init_tracing_subscriber(&self) {
        let logger_layer =
            OpenTelemetryTracingBridge::new(&self.logger).with_filter(external_component_filter());

        let tracer_layer = OpenTelemetryLayer::new(self.tracer.tracer(self.service_name.clone()))
            .with_filter(external_component_filter());

        let fmt_layer = tracing_subscriber::fmt::layer()
            .with_thread_names(true)
            .with_filter(EnvFilter::from_default_env());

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
        if let Err(e) = self.meter.shutdown() {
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
/// The filter levels are set as follows:
/// - Allow `info` level and above by default.
/// - Completely restrict logs from `hyper`, `tonic`, `h2`, and `reqwest`.
///
/// Note: This filtering will also drop logs from these components even when
/// they are used outside of the OTLP Exporter.
fn external_component_filter() -> EnvFilter {
    EnvFilter::from_default_env()
        .add_directive("hyper=off".parse().unwrap())
        .add_directive("tonic=off".parse().unwrap())
        .add_directive("h2=off".parse().unwrap())
        .add_directive("reqwest=off".parse().unwrap())
}

fn resource(cli: &CliArgs) -> opentelemetry_sdk::Resource {
    opentelemetry_sdk::Resource::builder()
        .with_attributes(resource_attributes(cli))
        .with_service_name(service_name(cli))
        .build()
}

fn resource_attributes(cli: &CliArgs) -> impl Iterator<Item = KeyValue> {
    cli.otel_resource_attributes
        .iter()
        .flat_map(|attributes| attributes.split(','))
        .filter_map(|attribute| attribute.split_once('='))
        .map(|(key, value)| KeyValue::new(key.trim().to_owned(), value.trim().to_owned()))
}

fn service_name(cli: &CliArgs) -> String {
    cli.otel_service_name.clone()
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

    fn options(self, cli: &CliArgs) -> OtlpOptions<'_> {
        match self {
            Self::Logs => OtlpOptions {
                compression: cli.otel_exporter_otlp_logs_compression,
                endpoint: cli.otel_exporter_otlp_logs_endpoint.as_deref(),
                headers: cli.otel_exporter_otlp_logs_headers.as_deref(),
                protocol: cli.otel_exporter_otlp_logs_protocol,
                timeout: cli.otel_exporter_otlp_logs_timeout,
            },
            Self::Metrics => OtlpOptions {
                compression: cli.otel_exporter_otlp_metrics_compression,
                endpoint: cli.otel_exporter_otlp_metrics_endpoint.as_deref(),
                headers: cli.otel_exporter_otlp_metrics_headers.as_deref(),
                protocol: cli.otel_exporter_otlp_metrics_protocol,
                timeout: cli.otel_exporter_otlp_metrics_timeout,
            },
            Self::Traces => OtlpOptions {
                compression: cli.otel_exporter_otlp_traces_compression,
                endpoint: cli.otel_exporter_otlp_traces_endpoint.as_deref(),
                headers: cli.otel_exporter_otlp_traces_headers.as_deref(),
                protocol: cli.otel_exporter_otlp_traces_protocol,
                timeout: cli.otel_exporter_otlp_traces_timeout,
            },
        }
    }
}

/// The OTLP exporter options as given, for one signal or shared by all of them.
#[derive(Clone, Copy, Default)]
struct OtlpOptions<'a> {
    compression: Option<CliArgsOtelExporterOtlpCompression>,
    endpoint: Option<&'a str>,
    headers: Option<&'a str>,
    protocol: Option<CliArgsOtelExporterOtlpProtocol>,
    timeout: Option<u64>,
}

impl<'a> OtlpOptions<'a> {
    fn shared(cli: &'a CliArgs) -> Self {
        Self {
            compression: cli.otel_exporter_otlp_compression,
            endpoint: cli.otel_exporter_otlp_endpoint.as_deref(),
            headers: cli.otel_exporter_otlp_headers.as_deref(),
            protocol: cli.otel_exporter_otlp_protocol,
            timeout: Some(cli.otel_exporter_otlp_timeout),
        }
    }
}

/// One signal's OTLP exporter settings: each is the signal's own option when
/// set, otherwise the shared one.
#[derive(Debug)]
struct OtlpSettings<'a> {
    compression: Option<Compression>,
    endpoint: String,
    headers: Option<&'a str>,
    protocol: Protocol,
    timeout: Duration,
}

impl<'a> OtlpSettings<'a> {
    fn from_cli(cli: &'a CliArgs, signal: Signal) -> Result<Self> {
        Self::new(signal, signal.options(cli), OtlpOptions::shared(cli))
    }

    fn new(signal: Signal, own: OtlpOptions<'a>, shared: OtlpOptions<'a>) -> Result<Self> {
        let protocol: Protocol = own
            .protocol
            .or(shared.protocol)
            .ok_or(Error::MissingConfiguration(signal.missing_protocol()))?
            .into();

        let endpoint = match (own.endpoint, shared.endpoint) {
            (Some(endpoint), _) => endpoint.to_string(),
            (None, Some(endpoint)) => match protocol {
                Protocol::Grpc => endpoint.to_string(),
                Protocol::HttpBinary | Protocol::HttpJson => {
                    format!("{endpoint}{}", signal.endpoint_path())
                }
                _ => return Err(Error::UnsupportedOtlpProtocol(protocol)),
            },
            (None, None) => return Err(Error::MissingConfiguration(signal.missing_endpoint())),
        };

        Ok(Self {
            compression: own.compression.or(shared.compression).map(Into::into),
            endpoint,
            headers: own.headers.or(shared.headers),
            protocol,
            timeout: Duration::from_millis(own.timeout.or(shared.timeout).unwrap_or_default()),
        })
    }
}

fn logger_provider(cli: &CliArgs) -> Result<SdkLoggerProvider> {
    let mut provider_builder = SdkLoggerProvider::builder().with_resource(resource(cli));

    let Some(exporter) = &cli.otel_logs_exporter else {
        return Ok(provider_builder.build());
    };

    if exporter.contains(&CliArgsOtelExporter::Console) {
        let exporter_builder = opentelemetry_stdout::LogExporter::default();
        provider_builder = provider_builder.with_simple_exporter(exporter_builder);
    }

    if exporter.contains(&CliArgsOtelExporter::Otlp) {
        let settings = OtlpSettings::from_cli(cli, Signal::Logs)?;
        let builder = opentelemetry_otlp::LogExporter::builder();

        let exporter = match settings.protocol {
            Protocol::Grpc => grpc_exporter(builder.with_tonic(), &settings).build()?,
            Protocol::HttpBinary | Protocol::HttpJson => {
                http_exporter(builder.with_http(), &settings).build()?
            }
            _ => return Err(Error::UnsupportedOtlpProtocol(settings.protocol)),
        };

        provider_builder = provider_builder.with_batch_exporter(exporter);
    }

    Ok(provider_builder.build())
}

fn meter_provider(cli: &CliArgs) -> Result<SdkMeterProvider> {
    let mut provider_builder = SdkMeterProvider::builder().with_resource(resource(cli));

    let Some(exporter) = &cli.otel_metrics_exporter else {
        return Ok(provider_builder.build());
    };

    if exporter.contains(&CliArgsOtelExporter::Console) {
        let exporter_builder = opentelemetry_stdout::MetricExporterBuilder::default();
        provider_builder = provider_builder.with_periodic_exporter(exporter_builder.build());
    }

    if exporter.contains(&CliArgsOtelExporter::Otlp) {
        let settings = OtlpSettings::from_cli(cli, Signal::Metrics)?;
        let builder = opentelemetry_otlp::MetricExporter::builder();

        let exporter = match settings.protocol {
            Protocol::Grpc => grpc_exporter(builder.with_tonic(), &settings).build()?,
            Protocol::HttpBinary | Protocol::HttpJson => {
                http_exporter(builder.with_http(), &settings).build()?
            }
            _ => return Err(Error::UnsupportedOtlpProtocol(settings.protocol)),
        };

        provider_builder = provider_builder.with_periodic_exporter(exporter);
    }

    Ok(provider_builder.build())
}

fn tracer_provider(cli: &CliArgs) -> Result<SdkTracerProvider> {
    let mut provider_builder = SdkTracerProvider::builder().with_resource(resource(cli));

    let Some(exporter) = &cli.otel_traces_exporter else {
        return Ok(provider_builder.build());
    };

    if exporter.contains(&CliArgsOtelExporter::Console) {
        let exporter_builder = opentelemetry_stdout::SpanExporter::default();
        provider_builder = provider_builder.with_simple_exporter(exporter_builder);
    }

    if exporter.contains(&CliArgsOtelExporter::Otlp) {
        let settings = OtlpSettings::from_cli(cli, Signal::Traces)?;
        let builder = opentelemetry_otlp::SpanExporter::builder();

        let exporter = match settings.protocol {
            Protocol::Grpc => grpc_exporter(builder.with_tonic(), &settings).build()?,
            Protocol::HttpBinary | Protocol::HttpJson => {
                http_exporter(builder.with_http(), &settings).build()?
            }
            _ => return Err(Error::UnsupportedOtlpProtocol(settings.protocol)),
        };

        provider_builder = provider_builder.with_batch_exporter(exporter);
    }

    Ok(provider_builder.build())
}

fn grpc_exporter<B: WithExportConfig + WithTonicConfig>(builder: B, settings: &OtlpSettings) -> B {
    let mut builder = builder
        .with_endpoint(settings.endpoint.clone())
        .with_metadata(parse_headers_metadata_map(settings.headers))
        .with_protocol(settings.protocol)
        .with_timeout(settings.timeout);

    if let Some(compression) = settings.compression {
        builder = builder.with_compression(compression);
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
        .with_protocol(settings.protocol)
        .with_timeout(settings.timeout);

    if let Some(compression) = settings.compression {
        builder = builder.with_compression(compression);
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

fn parse_headers<'a>(
    headers: &'a str,
) -> std::iter::Map<std::str::Split<'a, char>, impl FnMut(&'a str) -> (&'a str, &'a str)> {
    headers.split(',').map(|header| {
        let mut parts = header.splitn(2, '=');
        let key = parts
            .next()
            .expect("splitn(2) always yields at least one element");
        let value = parts.next().unwrap_or("");
        (key, value)
    })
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
mod test {
    use clap::Parser as _;

    use super::*;

    fn cli(args: &[&str]) -> CliArgs {
        CliArgs::try_parse_from(
            std::iter::once(&"tor-operator")
                .chain(args)
                .chain(&["crd", "generate"]),
        )
        .unwrap()
    }

    fn otlp_cli(protocol: &str, endpoint: &str) -> CliArgs {
        let logs_endpoint = format!("{endpoint}/logs");
        let metrics_endpoint = format!("{endpoint}/metrics");
        let traces_endpoint = format!("{endpoint}/traces");
        cli(&[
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
    fn grpc_tls_config_http() {
        let actual = grpc_tls_config("http://localhost:4317");

        assert!(actual.is_none());
    }

    #[test]
    fn grpc_tls_config_https() {
        let actual = grpc_tls_config("https://localhost:4317");

        assert!(actual.is_some());

        let actual = grpc_tls_config("HTTPS://localhost:4317");

        assert!(actual.is_some());
    }

    #[test]
    fn otlp_settings_from_cli_logs_returns_the_logs_options() {
        // Arrange
        let cli = otlp_cli("grpc", "http://collector:4317");

        // Act
        let actual = OtlpSettings::from_cli(&cli, Signal::Logs).unwrap();

        // Assert
        assert_eq!(actual.endpoint, "http://collector:4317/logs");
    }

    #[test]
    fn otlp_settings_from_cli_metrics_returns_the_metrics_options() {
        // Arrange
        let cli = otlp_cli("grpc", "http://collector:4317");

        // Act
        let actual = OtlpSettings::from_cli(&cli, Signal::Metrics).unwrap();

        // Assert
        assert_eq!(actual.endpoint, "http://collector:4317/metrics");
    }

    #[test]
    fn otlp_settings_from_cli_traces_returns_the_traces_options() {
        // Arrange
        let cli = otlp_cli("grpc", "http://collector:4317");

        // Act
        let actual = OtlpSettings::from_cli(&cli, Signal::Traces).unwrap();

        // Assert
        assert_eq!(actual.endpoint, "http://collector:4317/traces");
    }

    #[test]
    fn otlp_settings_new_no_endpoint_returns_missing_configuration() {
        // Arrange
        let shared = OtlpOptions {
            protocol: Some(CliArgsOtelExporterOtlpProtocol::Grpc),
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
            protocol: Some(CliArgsOtelExporterOtlpProtocol::HttpProtobuf),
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
            compression: Some(CliArgsOtelExporterOtlpCompression::Zstd),
            endpoint: Some("http://own:4317"),
            headers: Some("own=1"),
            protocol: Some(CliArgsOtelExporterOtlpProtocol::Grpc),
            timeout: Some(1),
        };
        let shared = OtlpOptions {
            compression: Some(CliArgsOtelExporterOtlpCompression::Gzip),
            endpoint: Some("http://shared:4318"),
            headers: Some("shared=1"),
            protocol: Some(CliArgsOtelExporterOtlpProtocol::HttpJson),
            timeout: Some(2),
        };

        // Act
        let actual = OtlpSettings::new(Signal::Metrics, own, shared).unwrap();

        // Assert
        assert_eq!(actual.compression, Some(Compression::Zstd));
        assert_eq!(actual.endpoint, "http://own:4317");
        assert_eq!(actual.headers, Some("own=1"));
        assert_eq!(actual.protocol, Protocol::Grpc);
        assert_eq!(actual.timeout, Duration::from_millis(1));
    }

    #[test]
    fn otlp_settings_new_shared_endpoint_with_grpc_returns_it_unchanged() {
        // Arrange
        let shared = OtlpOptions {
            endpoint: Some("http://shared:4317"),
            protocol: Some(CliArgsOtelExporterOtlpProtocol::Grpc),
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
            protocol: Some(CliArgsOtelExporterOtlpProtocol::HttpProtobuf),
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
            compression: Some(CliArgsOtelExporterOtlpCompression::Gzip),
            endpoint: Some("http://shared:4318"),
            headers: Some("shared=1"),
            protocol: Some(CliArgsOtelExporterOtlpProtocol::HttpJson),
            timeout: Some(2),
        };

        // Act
        let actual = OtlpSettings::new(Signal::Traces, OtlpOptions::default(), shared).unwrap();

        // Assert
        assert_eq!(actual.compression, Some(Compression::Gzip));
        assert_eq!(actual.endpoint, "http://shared:4318/v1/traces");
        assert_eq!(actual.headers, Some("shared=1"));
        assert_eq!(actual.protocol, Protocol::HttpJson);
        assert_eq!(actual.timeout, Duration::from_millis(2));
    }

    #[test]
    fn parse_headers_hashmap_some() {
        let headers = Some("key1=value1,key2=value2,key3=");

        let actual = parse_headers_hashmap(headers);

        assert_eq!(actual.len(), 3);
        assert_eq!(actual.get("key1").unwrap(), "value1");
        assert_eq!(actual.get("key2").unwrap(), "value2");
        assert_eq!(actual.get("key3").unwrap(), "");
    }

    #[test]
    fn parse_headers_metadata_map_some() {
        let headers = Some("key1=value1,key2=value2,key3=");

        let actual = parse_headers_metadata_map(headers);

        assert_eq!(actual.len(), 3);
        assert_eq!(actual.get("key1").unwrap(), "value1");
        assert_eq!(actual.get("key2").unwrap(), "value2");
        assert_eq!(actual.get("key3").unwrap(), "");
    }

    #[test]
    fn provider_new_no_exporters_returns_provider() {
        // Arrange
        let cli = cli(&[]);

        // Act
        let actual = Provider::new(&cli);

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn provider_new_otlp_grpc_exporters_returns_provider() {
        // Arrange
        let cli = otlp_cli("grpc", "https://localhost:4317");

        // Act
        let actual = Provider::new(&cli);

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn provider_new_otlp_http_exporters_returns_provider() {
        // Arrange
        let cli = otlp_cli("http/protobuf", "http://localhost:4318");

        // Act
        let actual = Provider::new(&cli);

        // Assert
        assert!(actual.is_ok());
    }

    #[test]
    fn provider_shutdown_console_exporters_returns_ok() {
        // Arrange
        let provider = Provider::new(&cli(&[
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
        let cli = cli(&["--otel-resource-attributes", "team=shop, env = prod"]);

        // Act
        let actual = resource(&cli);

        // Assert
        assert_eq!(
            [actual.get(&"team".into()), actual.get(&"env".into())],
            [Some("shop".into()), Some("prod".into())]
        );
    }

    #[test]
    fn resource_service_name_in_attributes_returns_the_service_name_option() {
        // Arrange
        let cli = cli(&["--otel-resource-attributes", "service.name=other"]);

        // Act
        let actual = resource(&cli);

        // Assert
        assert_eq!(
            actual.get(&"service.name".into()),
            Some("tor-operator".into())
        );
    }
}
