use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::{
    http_client::{Proxy, Url},
    resource_client::Resource,
};

/*
 * ============================================================================
 * Cli
 * ============================================================================
 */
#[allow(clippy::module_name_repetitions)]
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
    #[arg(long, env)]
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
    #[arg(long, env)]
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
    #[arg(long, env)]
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

    /// Endpoint URL for metric data only, with an optionally-specified port number. Typically ends with `v1/traces` when using OTLP/HTTP.
    #[arg(long, env)]
    pub otel_exporter_otlp_traces_endpoint: Option<String>,

    /// A list of headers to apply to all outgoing traces.
    #[arg(long, env)]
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
            CliArgsOtelExporterOtlpCompression::Gzip => opentelemetry_otlp::Compression::Gzip,
            CliArgsOtelExporterOtlpCompression::Zstd => opentelemetry_otlp::Compression::Zstd,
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
            CliArgsOtelExporterOtlpProtocol::Grpc => opentelemetry_otlp::Protocol::Grpc,
            CliArgsOtelExporterOtlpProtocol::HttpJson => opentelemetry_otlp::Protocol::HttpJson,
            CliArgsOtelExporterOtlpProtocol::HttpProtobuf => {
                opentelemetry_otlp::Protocol::HttpBinary
            }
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

#[allow(clippy::large_enum_variant, clippy::module_name_repetitions)]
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

/*
 * ============================================================================
 * Binary
 * ============================================================================
 */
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
pub struct BinaryCopyArgs {
    /// Path to copy the executable to
    pub path: PathBuf,
}

/*
 * ============================================================================
 * Controller
 * ============================================================================
 */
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
pub struct ControllerRunArgs {
    /// Onion Balance image pull policy
    #[arg(long, env, default_value = "IfNotPresent")]
    pub onion_balance_image_pull_policy: String,

    /// Onion Balance image repository
    #[arg(long, env)]
    onion_balance_image_repository: Option<String>,

    /// Onion Balance image tag
    #[arg(long, env)]
    onion_balance_image_tag: Option<String>,

    /// Onion Balance image uri
    #[arg(
        long,
        env,
        default_value = "ghcr.io/agabani/tor-operator:onion-balance-0.2.4.1"
    )]
    onion_balance_image_uri: String,

    /// Host the web server binds to
    #[arg(long, env, default_value = "127.0.0.1")]
    pub host: String,

    /// Port the web server binds to
    #[arg(long, env, default_value_t = 8080)]
    pub port: u16,

    /// Tor image pull policy
    #[arg(long, env, default_value = "IfNotPresent")]
    pub tor_image_pull_policy: String,

    /// Tor image repository
    #[arg(long, env)]
    tor_image_repository: Option<String>,

    /// Tor image tag
    #[arg(long, env)]
    tor_image_tag: Option<String>,

    /// Tor image uri
    #[arg(
        long,
        env,
        default_value = "ghcr.io/agabani/tor-operator:tor-0.4.9.18.0"
    )]
    tor_image_uri: String,

    /// Tor Operator image pull policy
    #[arg(long, env, default_value = "IfNotPresent")]
    pub tor_operator_image_pull_policy: String,

    /// Tor Operator image repository
    #[arg(long, env)]
    tor_operator_image_repository: Option<String>,

    /// Tor Operator image tag
    #[arg(long, env)]
    tor_operator_image_tag: Option<String>,

    /// Tor Operator image uri
    #[arg(
        long,
        env,
        default_value = concat!("ghcr.io/agabani/tor-operator:", env!("CARGO_PKG_VERSION"))
    )]
    tor_operator_image_uri: String,
}

impl ControllerRunArgs {
    #[must_use]
    pub fn onion_balance_image_uri(&self) -> String {
        image_uri(
            &self.onion_balance_image_uri,
            self.onion_balance_image_repository.as_deref(),
            self.onion_balance_image_tag.as_deref(),
        )
    }

    #[must_use]
    pub fn tor_image_uri(&self) -> String {
        image_uri(
            &self.tor_image_uri,
            self.tor_image_repository.as_deref(),
            self.tor_image_tag.as_deref(),
        )
    }

    #[must_use]
    pub fn tor_operator_image_uri(&self) -> String {
        image_uri(
            &self.tor_operator_image_uri,
            self.tor_operator_image_repository.as_deref(),
            self.tor_operator_image_tag.as_deref(),
        )
    }
}

fn image_uri(uri: &str, repository: Option<&str>, tag: Option<&str>) -> String {
    let (name, digest) = match uri.split_once('@') {
        Some((name, digest)) => (name, Some(digest)),
        None => (uri, None),
    };

    let (name_repository, name_tag) = match name.rsplit_once(':') {
        Some((repository, tag)) if !tag.contains('/') => (repository, Some(tag)),
        _ => (name, None),
    };

    let mut uri = repository.unwrap_or(name_repository).to_string();
    if let Some(tag) = tag.or(name_tag) {
        uri.push(':');
        uri.push_str(tag);
    }
    if let Some(digest) = digest {
        uri.push('@');
        uri.push_str(digest);
    }
    uri
}

/*
 * ============================================================================
 * Custom Resource Document
 * ============================================================================
 */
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
pub struct CrdGenerateArgs {
    /// Format of the CRDs
    #[arg(long, env, value_enum, default_value_t = CrdGenerateArgsFormat::Yaml)]
    pub format: CrdGenerateArgsFormat,

    /// Output the CRDs into a directory
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

#[derive(ValueEnum, Debug, Clone)]
pub enum CrdGenerateArgsFormat {
    Helm,
    Json,
    Yaml,
}

/*
 * ============================================================================
 * Http
 * ============================================================================
 */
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
pub struct HttpWaitArgs {
    /// URL to request, as `http://HOST[:PORT][/PATH]`
    pub url: Url,

    /// Proxy to request it through, as `socks5h://HOST:PORT` or `http://HOST:PORT`
    #[arg(long)]
    pub proxy: Proxy,

    /// Seconds to keep trying before exiting 1 with the last error
    #[arg(long, default_value_t = 270)]
    pub timeout: u64,
}

/*
 * ============================================================================
 * Internal
 * ============================================================================
 */
#[derive(Args, Debug)]
pub struct InternalArgs {
    #[command(subcommand)]
    pub command: InternalCommands,
}

#[allow(clippy::module_name_repetitions)]
#[derive(Subcommand, Debug)]
pub enum InternalCommands {
    /// Binary
    Binary(BinaryArgs),

    /// HTTP
    Http(HttpArgs),

    /// Markdown
    Markdown(MarkdownArgs),

    /// Resource
    Resource(ResourceArgs),

    /// Tor
    Tor(TorArgs),
}

/*
 * ============================================================================
 * Markdown
 * ============================================================================
 */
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
pub struct MarkdownGenerateArgs {
    /// Output the CLI help docs to a file
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

/*
 * ============================================================================
 * Onion Address
 * ============================================================================
 */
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
pub struct OnionKeyGenerateArgs {
    /// Output the Onion Keys into a directory
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

/*
 * ============================================================================
 * Resource
 * ============================================================================
 */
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
pub struct ResourceWaitArgs {
    /// Resources to check, as `KIND/NAME` like `toringress/web`
    #[arg(required = true)]
    pub resources: Vec<Resource>,

    /// Namespace of the resources, instead of the client's default
    #[arg(long)]
    pub namespace: Option<String>,

    /// Seconds to keep trying before exiting 1 with the last error
    #[arg(long, default_value_t = 270)]
    pub timeout: u64,
}

/*
 * ============================================================================
 * Tor
 * ============================================================================
 */
#[derive(Args, Debug)]
pub struct TorArgs {
    #[command(subcommand)]
    pub command: TorCommands,
}

#[derive(Subcommand, Debug)]
pub enum TorCommands {
    /// Check a condition of a running Tor, exiting 0 if it holds and 1 if not
    Check(TorCheckArgs),

    /// Wait until a condition of a running Tor holds, checking every second
    Wait(TorCheckArgs),
}

#[derive(Args, Debug)]
pub struct TorCheckArgs {
    /// Condition to check
    #[arg(value_enum)]
    pub condition: TorCheckArgsCondition,

    /// Tor's control port, as HOST:PORT or unix:PATH
    #[arg(long, env)]
    pub tor_control_port: TorCheckArgsTorControlPort,
}

#[derive(ValueEnum, Debug, Clone)]
pub enum TorCheckArgsCondition {
    /// Tor has bootstrapped to 100%
    Bootstrapped,

    /// Tor has enough directory information to build circuits
    EnoughDirInfo,

    /// Tor answers on its control port
    Responsive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorCheckArgsTorControlPort {
    Tcp(String),
    Unix(PathBuf),
}

impl std::str::FromStr for TorCheckArgsTorControlPort {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(path) = s.strip_prefix("unix:") {
            if path.is_empty() {
                return Err("expected a path after unix:".to_string());
            }
            return Ok(Self::Unix(path.into()));
        }

        if s.is_empty() {
            return Err("expected HOST:PORT or unix:PATH".to_string());
        }

        Ok(Self::Tcp(s.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{ControllerRunArgs, TorCheckArgsTorControlPort, image_uri};

    fn controller_run_args(
        tor_operator_image_repository: Option<&str>,
        tor_operator_image_tag: Option<&str>,
    ) -> ControllerRunArgs {
        ControllerRunArgs {
            onion_balance_image_pull_policy: "onion-balance-pull-policy".to_string(),
            onion_balance_image_repository: None,
            onion_balance_image_tag: None,
            onion_balance_image_uri: "onion-balance:tag".to_string(),
            host: "host".to_string(),
            port: 1,
            tor_image_pull_policy: "tor-pull-policy".to_string(),
            tor_image_repository: None,
            tor_image_tag: None,
            tor_image_uri: "tor:tag".to_string(),
            tor_operator_image_pull_policy: "tor-operator-pull-policy".to_string(),
            tor_operator_image_repository: tor_operator_image_repository.map(str::to_string),
            tor_operator_image_tag: tor_operator_image_tag.map(str::to_string),
            tor_operator_image_uri: "tor-operator:tag".to_string(),
        }
    }

    #[test]
    fn image_uri_digest_and_repository_returns_repository_overridden() {
        // Act
        let actual = image_uri("repository:tag@sha256:digest", Some("mirror"), None);

        // Assert
        assert_eq!(actual, "mirror:tag@sha256:digest");
    }

    #[test]
    fn image_uri_digest_returns_digest_kept() {
        // Act
        let actual = image_uri("repository@sha256:digest", None, None);

        // Assert
        assert_eq!(actual, "repository@sha256:digest");
    }

    #[test]
    fn image_uri_no_tag_and_tag_returns_tag_added() {
        // Act
        let actual = image_uri("repository", None, Some("version"));

        // Assert
        assert_eq!(actual, "repository:version");
    }

    #[test]
    fn image_uri_no_tag_returns_uri() {
        // Act
        let actual = image_uri("repository", None, None);

        // Assert
        assert_eq!(actual, "repository");
    }

    #[test]
    fn image_uri_registry_port_and_repository_returns_repository_overridden() {
        // Act
        let actual = image_uri(
            "registry:1/repository:tag",
            Some("mirror:2/repository"),
            None,
        );

        // Assert
        assert_eq!(actual, "mirror:2/repository:tag");
    }

    #[test]
    fn image_uri_registry_port_and_tag_returns_tag_overridden() {
        // Act
        let actual = image_uri("registry:1/repository:tag", None, Some("version"));

        // Assert
        assert_eq!(actual, "registry:1/repository:version");
    }

    #[test]
    fn image_uri_registry_port_no_tag_returns_uri() {
        // Act
        let actual = image_uri("registry:1/repository", None, None);

        // Assert
        assert_eq!(actual, "registry:1/repository");
    }

    #[test]
    fn image_uri_registry_port_returns_uri() {
        // Act
        let actual = image_uri("registry:1/repository:tag", None, None);

        // Assert
        assert_eq!(actual, "registry:1/repository:tag");
    }

    #[test]
    fn image_uri_repository_and_tag_returns_overridden() {
        // Act
        let actual = image_uri("repository:tag", Some("mirror"), Some("version"));

        // Assert
        assert_eq!(actual, "mirror:version");
    }

    #[test]
    fn image_uri_unset_returns_uri() {
        // Act
        let actual = image_uri("repository:tag", None, None);

        // Assert
        assert_eq!(actual, "repository:tag");
    }

    #[test]
    fn tor_check_args_tor_control_port_empty_returns_error() {
        // Act
        let actual = "".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(Err("expected HOST:PORT or unix:PATH".to_string()), actual);
    }

    #[test]
    fn tor_check_args_tor_control_port_host_port_returns_tcp() {
        // Act
        let actual = "example:1".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(
            Ok(TorCheckArgsTorControlPort::Tcp("example:1".to_string())),
            actual
        );
    }

    #[test]
    fn tor_check_args_tor_control_port_unix_empty_returns_error() {
        // Act
        let actual = "unix:".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(Err("expected a path after unix:".to_string()), actual);
    }

    #[test]
    fn tor_check_args_tor_control_port_unix_path_returns_unix() {
        // Act
        let actual = "unix:/example/control".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(
            Ok(TorCheckArgsTorControlPort::Unix(PathBuf::from(
                "/example/control"
            ))),
            actual
        );
    }

    #[test]
    fn tor_operator_image_uri_repository_and_tag_returns_overridden() {
        // Arrange
        let args = controller_run_args(Some("repository"), Some("version"));

        // Act
        let actual = args.tor_operator_image_uri();

        // Assert
        assert_eq!(actual, "repository:version");
    }

    #[test]
    fn tor_operator_image_uri_unset_returns_uri() {
        // Arrange
        let args = controller_run_args(None, None);

        // Act
        let actual = args.tor_operator_image_uri();

        // Assert
        assert_eq!(actual, "tor-operator:tag");
    }
}
