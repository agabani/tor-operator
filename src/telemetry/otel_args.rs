use clap::{Args, ValueEnum, value_parser};

#[derive(Args, Debug)]
pub struct OtelArgs {
    /// Sets the value of the service.name resource attribute.
    #[arg(long, env, default_value = "tor-operator")]
    pub otel_service_name: String,

    /// Key-value pairs to be used as resource attributes.
    #[arg(long, env)]
    pub otel_resource_attributes: Option<String>,

    /// Specifies which exporters are used for logs.
    #[arg(long, env, value_delimiter = ',')]
    pub otel_logs_exporter: Option<Vec<OtelExporter>>,

    /// Specifies which exporters are used for metrics.
    #[arg(long, env, value_delimiter = ',')]
    pub otel_metrics_exporter: Option<Vec<OtelExporter>>,

    /// The time between two exports of metrics in milliseconds.
    #[arg(long, env, default_value_t = 60000, value_parser = value_parser!(u64).range(1..))]
    pub otel_metric_export_interval: u64,

    /// Specifies which exporters are used for traces.
    #[arg(long, env, value_delimiter = ',')]
    pub otel_traces_exporter: Option<Vec<OtelExporter>>,

    /// Specifies the OTLP transport compression to be used for all telemetry data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_compression: Option<OtlpCompression>,

    /// A base endpoint URL for any signal type, with an optionally-specified port number. Helpful for when you’re sending more than one signal to the same endpoint and want one environment variable to control the endpoint.
    #[arg(long, env)]
    pub otel_exporter_otlp_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing data (traces, metrics, and logs).
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for all telemetry data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_protocol: Option<OtlpProtocol>,

    /// The timeout value for all outgoing data (traces, metrics, and logs) in milliseconds.
    #[arg(long, env, default_value_t = 10000)]
    pub otel_exporter_otlp_timeout: u64,

    /// Specifies the OTLP transport compression to be used for log data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_logs_compression: Option<OtlpCompression>,

    /// Endpoint URL for log data only, with an optionally-specified port number. Typically ends with `v1/logs` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_logs_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing logs.
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_logs_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for log data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_logs_protocol: Option<OtlpProtocol>,

    /// The timeout value for all outgoing logs in milliseconds.
    #[arg(long, env)]
    pub otel_exporter_otlp_logs_timeout: Option<u64>,

    /// Specifies the OTLP transport compression to be used for metrics data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_metrics_compression: Option<OtlpCompression>,

    /// Endpoint URL for metric data only, with an optionally-specified port number. Typically ends with `v1/metrics` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_metrics_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing metrics.
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_metrics_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for metrics data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_metrics_protocol: Option<OtlpProtocol>,

    /// The timeout value for all outgoing metrics in milliseconds.
    #[arg(long, env)]
    pub otel_exporter_otlp_metrics_timeout: Option<u64>,

    /// Specifies the OTLP transport compression to be used for trace data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_traces_compression: Option<OtlpCompression>,

    /// Endpoint URL for trace data only, with an optionally-specified port number. Typically ends with `v1/traces` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_traces_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing traces.
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_traces_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for trace data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_traces_protocol: Option<OtlpProtocol>,

    /// The timeout value for all outgoing traces in milliseconds.
    #[arg(long, env)]
    pub otel_exporter_otlp_traces_timeout: Option<u64>,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtelExporter {
    #[value(name = "console")]
    Console,
    #[value(name = "otlp")]
    Otlp,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtlpCompression {
    #[value(name = "gzip")]
    Gzip,
    #[value(name = "zstd")]
    Zstd,
}

impl From<OtlpCompression> for opentelemetry_otlp::Compression {
    fn from(value: OtlpCompression) -> Self {
        match value {
            OtlpCompression::Gzip => Self::Gzip,
            OtlpCompression::Zstd => Self::Zstd,
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtlpProtocol {
    #[value(name = "grpc")]
    Grpc,
    #[value(name = "http/json")]
    HttpJson,
    #[value(name = "http/protobuf")]
    HttpProtobuf,
}

impl From<OtlpProtocol> for opentelemetry_otlp::Protocol {
    fn from(value: OtlpProtocol) -> Self {
        match value {
            OtlpProtocol::Grpc => Self::Grpc,
            OtlpProtocol::HttpJson => Self::HttpJson,
            OtlpProtocol::HttpProtobuf => Self::HttpBinary,
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    #[test]
    fn otel_args_headers_returns_values_hidden_from_help() {
        // Arrange
        let command = OtelArgs::augment_args(clap::Command::new("test"));

        // Act
        let actual = command
            .get_arguments()
            .filter(|arg| arg.get_id().as_str().ends_with("headers"))
            .map(clap::Arg::is_hide_env_values_set)
            .collect::<Vec<_>>();

        // Assert
        assert_eq!(actual, [true; 4]);
    }

    #[test]
    fn otel_args_metric_export_interval_zero_returns_error() {
        // Arrange
        let command = OtelArgs::augment_args(clap::Command::new("test"));

        // Act
        let actual = command.try_get_matches_from(["test", "--otel-metric-export-interval", "0"]);

        // Assert
        assert_eq!(actual.unwrap_err().kind(), ErrorKind::ValueValidation);
    }
}
