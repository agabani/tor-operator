use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::commands::{
    controller_run::ControllerRunArgs,
    crd_generate::CrdGenerateArgs,
    internal::{
        binary_copy::BinaryCopyArgs, http_wait::HttpWaitArgs,
        markdown_generate::MarkdownGenerateArgs, onionbalance_run::OnionbalanceRunArgs,
        resource_wait::ResourceWaitArgs, tor_check::TorCheckArgs, tor_run::TorRunArgs,
    },
    onion_key_generate::OnionKeyGenerateArgs,
};

#[expect(
    clippy::module_name_repetitions,
    reason = "`Args` alone would read like clap's own trait"
)]
#[derive(Parser, Debug)]
#[command(about, version)]
pub struct CliArgs {
    #[command(subcommand)]
    pub command: CliCommands,

    /// Sets the value of the service.name resource attribute.
    #[arg(long, env, default_value = "tor-operator")]
    pub otel_service_name: String,

    /// Key-value pairs to be used as resource attributes.
    #[arg(long, env)]
    pub otel_resource_attributes: Option<String>,

    /// Specifies which exporters are used for logs.
    #[arg(long, env, value_delimiter = ',')]
    pub otel_logs_exporter: Option<Vec<CliArgsOtelExporter>>,

    /// Specifies which exporters are used for metrics.
    #[arg(long, env, value_delimiter = ',')]
    pub otel_metrics_exporter: Option<Vec<CliArgsOtelExporter>>,

    /// Specifies which exporters are used for traces.
    #[arg(long, env, value_delimiter = ',')]
    pub otel_traces_exporter: Option<Vec<CliArgsOtelExporter>>,

    /// Specifies the OTLP transport compression to be used for all telemetry data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_compression: Option<CliArgsOtelExporterOtlpCompression>,

    /// A base endpoint URL for any signal type, with an optionally-specified port number. Helpful for when you’re sending more than one signal to the same endpoint and want one environment variable to control the endpoint.
    #[arg(long, env)]
    pub otel_exporter_otlp_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing data (traces, metrics, and logs).
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for all telemetry data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_protocol: Option<CliArgsOtelExporterOtlpProtocol>,

    /// The timeout value for all outgoing data (traces, metrics, and logs) in milliseconds.
    #[arg(long, env, default_value_t = 10000)]
    pub otel_exporter_otlp_timeout: u64,

    /// Specifies the OTLP transport compression to be used for log data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_logs_compression: Option<CliArgsOtelExporterOtlpCompression>,

    /// Endpoint URL for log data only, with an optionally-specified port number. Typically ends with `v1/logs` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_logs_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing logs.
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_logs_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for log data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_logs_protocol: Option<CliArgsOtelExporterOtlpProtocol>,

    /// The timeout value for all outgoing logs in milliseconds.
    #[arg(long, env)]
    pub otel_exporter_otlp_logs_timeout: Option<u64>,

    /// Specifies the OTLP transport compression to be used for metrics data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_metrics_compression: Option<CliArgsOtelExporterOtlpCompression>,

    /// Endpoint URL for metric data only, with an optionally-specified port number. Typically ends with `v1/metrics` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_metrics_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing metrics.
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_metrics_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for metrics data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_metrics_protocol: Option<CliArgsOtelExporterOtlpProtocol>,

    /// The timeout value for all outgoing metrics in milliseconds.
    #[arg(long, env)]
    pub otel_exporter_otlp_metrics_timeout: Option<u64>,

    /// Specifies the OTLP transport compression to be used for trace data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_traces_compression: Option<CliArgsOtelExporterOtlpCompression>,

    /// Endpoint URL for trace data only, with an optionally-specified port number. Typically ends with `v1/traces` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_traces_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing traces.
    #[arg(long, env, hide_env_values = true)]
    pub otel_exporter_otlp_traces_headers: Option<String>,

    /// Specifies the OTLP transport protocol to be used for trace data.
    #[arg(long, env, value_enum)]
    pub otel_exporter_otlp_traces_protocol: Option<CliArgsOtelExporterOtlpProtocol>,

    /// The timeout value for all outgoing traces in milliseconds.
    #[arg(long, env)]
    pub otel_exporter_otlp_traces_timeout: Option<u64>,
}

#[derive(ValueEnum, Debug, Clone, Copy)]
pub enum CliArgsOtelExporterOtlpCompression {
    #[value(name = "gzip")]
    Gzip,
    #[value(name = "zstd")]
    Zstd,
}

impl From<CliArgsOtelExporterOtlpCompression> for opentelemetry_otlp::Compression {
    fn from(value: CliArgsOtelExporterOtlpCompression) -> Self {
        match value {
            CliArgsOtelExporterOtlpCompression::Gzip => Self::Gzip,
            CliArgsOtelExporterOtlpCompression::Zstd => Self::Zstd,
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy)]
pub enum CliArgsOtelExporterOtlpProtocol {
    #[value(name = "grpc")]
    Grpc,
    #[value(name = "http/json")]
    HttpJson,
    #[value(name = "http/protobuf")]
    HttpProtobuf,
}

impl From<CliArgsOtelExporterOtlpProtocol> for opentelemetry_otlp::Protocol {
    fn from(value: CliArgsOtelExporterOtlpProtocol) -> Self {
        match value {
            CliArgsOtelExporterOtlpProtocol::Grpc => Self::Grpc,
            CliArgsOtelExporterOtlpProtocol::HttpJson => Self::HttpJson,
            CliArgsOtelExporterOtlpProtocol::HttpProtobuf => Self::HttpBinary,
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliArgsOtelExporter {
    #[value(name = "console")]
    Console,
    #[value(name = "otlp")]
    Otlp,
}

#[must_use]
pub fn parse() -> CliArgs {
    CliArgs::parse()
}

#[expect(
    clippy::module_name_repetitions,
    reason = "named to pair with `CliArgs`"
)]
#[derive(Subcommand, Debug)]
pub enum CliCommands {
    /// Controller
    Controller(ControllerArgs),

    /// Custom Resource Definition
    Crd(CrdArgs),

    /// Internal commands, for the operator's own pods and the Helm chart: they can change in any release
    #[command(hide = true)]
    Internal(InternalArgs),

    /// Onion Key
    OnionKey(OnionKeyArgs),
}

#[derive(Args, Debug)]
pub struct BinaryArgs {
    #[command(subcommand)]
    pub command: BinaryCommands,
}

#[derive(Subcommand, Debug)]
pub enum BinaryCommands {
    /// Copy this executable to a path, replacing any file already there
    Copy(BinaryCopyArgs),
}

#[derive(Args, Debug)]
pub struct ControllerArgs {
    #[command(subcommand)]
    pub command: ControllerCommands,
}

#[derive(Subcommand, Debug)]
pub enum ControllerCommands {
    /// Run the Tor Operator
    Run(ControllerRunArgs),
}

#[derive(Args, Debug)]
pub struct CrdArgs {
    #[command(subcommand)]
    pub command: CrdCommands,
}

#[derive(Subcommand, Debug)]
pub enum CrdCommands {
    /// Generate the Tor Operator CRDs
    Generate(CrdGenerateArgs),
}

#[derive(Args, Debug)]
pub struct HttpArgs {
    #[command(subcommand)]
    pub command: HttpCommands,
}

#[derive(Subcommand, Debug)]
pub enum HttpCommands {
    /// Wait until a URL answers with a 2xx status through a proxy, trying every 5 seconds
    Wait(HttpWaitArgs),
}

#[derive(Args, Debug)]
pub struct InternalArgs {
    #[command(subcommand)]
    pub command: InternalCommands,
}

#[derive(Subcommand, Debug)]
pub enum InternalCommands {
    /// Binary
    Binary(BinaryArgs),

    /// HTTP
    Http(HttpArgs),

    /// Markdown
    Markdown(MarkdownArgs),

    /// Onion Balance
    Onionbalance(OnionbalanceArgs),

    /// Resource
    Resource(ResourceArgs),

    /// Tor
    Tor(TorArgs),
}

#[derive(Args, Debug)]
pub struct MarkdownArgs {
    #[command(subcommand)]
    pub command: MarkdownCommands,
}

#[derive(Subcommand, Debug)]
pub enum MarkdownCommands {
    /// Generate the CLI help docs
    Generate(MarkdownGenerateArgs),
}

#[derive(Args, Debug)]
pub struct OnionbalanceArgs {
    #[command(subcommand)]
    pub command: OnionbalanceCommands,
}

#[derive(Subcommand, Debug)]
pub enum OnionbalanceCommands {
    /// Prepare Onion Balance's files and wait for tor, then replace this process with Onion Balance
    Run(OnionbalanceRunArgs),
}

#[derive(Args, Debug)]
pub struct OnionKeyArgs {
    #[command(subcommand)]
    pub command: OnionKeyCommands,
}

#[derive(Subcommand, Debug)]
pub enum OnionKeyCommands {
    /// Generate a random Tor Onion Key
    Generate(OnionKeyGenerateArgs),
}

#[derive(Args, Debug)]
pub struct ResourceArgs {
    #[command(subcommand)]
    pub command: ResourceCommands,
}

#[derive(Subcommand, Debug)]
pub enum ResourceCommands {
    /// Wait until resources are Ready, checking every 5 seconds
    Wait(ResourceWaitArgs),
}

#[derive(Args, Debug)]
pub struct TorArgs {
    #[command(subcommand)]
    pub command: TorCommands,
}

#[derive(Subcommand, Debug)]
pub enum TorCommands {
    /// Check a condition of a running Tor, exiting 0 if it holds and 1 if not
    Check(TorCheckArgs),

    /// Prepare tor's directories and files, then replace this process with tor
    Run(TorRunArgs),

    /// Wait until a condition of a running Tor holds, checking every second
    Wait(TorCheckArgs),
}

/// The internal command `argv`, a container's command and arguments, runs.
#[cfg(test)]
pub(crate) fn parse_internal<T: Into<std::ffi::OsString> + Clone>(
    argv: impl IntoIterator<Item = T>,
) -> InternalCommands {
    let CliCommands::Internal(internal) = CliArgs::try_parse_from(argv).unwrap().command else {
        panic!("not an internal command");
    };
    internal.command
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    #[test]
    fn cli_args_headers_returns_values_hidden_from_help() {
        // Arrange
        let command = CliArgs::command();

        // Act
        let actual = command
            .get_arguments()
            .filter(|arg| arg.get_id().as_str().ends_with("headers"))
            .map(clap::Arg::is_hide_env_values_set)
            .collect::<Vec<_>>();

        // Assert
        assert_eq!(actual, [true; 4]);
    }
}
