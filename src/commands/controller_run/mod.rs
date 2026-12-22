mod http_server;

use std::time::Duration;

use clap::{Args, ValueEnum, builder::NonEmptyStringValueParser};
use kube::Client;
use opentelemetry::metrics::Meter;

use crate::{
    controllers::{onion_balance, onion_key, onion_service, tor_ingress, tor_proxy},
    kubernetes::{Health, ImageConfig, IpFamily, Scope},
    telemetry::metrics::Metrics,
};

/// For the first list of each kind, which nothing else limits. Kubernetes ends a watch after 290
/// seconds, and one without changes can be silent until then.
const READ_TIMEOUT: Duration = Duration::from_mins(5);

/// When the kubelet pulls the image of a container the operator adds to a pod.
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImagePullPolicy {
    #[value(name = "Always")]
    Always,
    #[value(name = "IfNotPresent")]
    IfNotPresent,
    #[value(name = "Never")]
    Never,
}

impl From<ImagePullPolicy> for String {
    fn from(value: ImagePullPolicy) -> Self {
        match value {
            ImagePullPolicy::Always => "Always",
            ImagePullPolicy::IfNotPresent => "IfNotPresent",
            ImagePullPolicy::Never => "Never",
        }
        .to_string()
    }
}

#[derive(Args, Debug)]
pub struct ControllerRunArgs {
    /// Onion Balance image pull policy
    #[arg(long, env, default_value = "IfNotPresent")]
    onion_balance_image_pull_policy: ImagePullPolicy,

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

    /// The pod network's IP versions. tor listens on each, and without IPv4 reaches the Tor network
    /// over IPv6
    #[arg(long, env, value_delimiter = ',', default_value = "IPv4")]
    pod_network_ip_families: Vec<IpFamily>,

    /// Port of the web server for Kubernetes' probes, on every address of the pod. Without it, the
    /// web server doesn't run
    #[arg(long, env)]
    pub port: Option<u16>,

    /// The only namespaces the operator works in, separated by commas. Default: all of them
    #[arg(long, env, value_delimiter = ',', value_parser = NonEmptyStringValueParser::new())]
    scope_namespaces: Vec<String>,

    /// Tor image pull policy
    #[arg(long, env, default_value = "IfNotPresent")]
    tor_image_pull_policy: ImagePullPolicy,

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
        default_value = "ghcr.io/agabani/tor-operator:tor-0.4.9.18.1"
    )]
    tor_image_uri: String,

    /// Tor Operator image pull policy
    #[arg(long, env, default_value = "IfNotPresent")]
    tor_operator_image_pull_policy: ImagePullPolicy,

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
    fn onion_balance_image(&self) -> ImageConfig {
        ImageConfig {
            pull_policy: self.onion_balance_image_pull_policy.into(),
            uri: image_uri(
                &self.onion_balance_image_uri,
                self.onion_balance_image_repository.as_deref(),
                self.onion_balance_image_tag.as_deref(),
            ),
        }
    }

    /// The pod network's IP versions, each once and IPv4 first, so that the torrc doesn't change
    /// with how they are written.
    fn pod_network_ip_families(&self) -> Vec<IpFamily> {
        [IpFamily::Ipv4, IpFamily::Ipv6]
            .into_iter()
            .filter(|family| self.pod_network_ip_families.contains(family))
            .collect()
    }

    fn tor_image(&self) -> ImageConfig {
        ImageConfig {
            pull_policy: self.tor_image_pull_policy.into(),
            uri: image_uri(
                &self.tor_image_uri,
                self.tor_image_repository.as_deref(),
                self.tor_image_tag.as_deref(),
            ),
        }
    }

    fn tor_operator_image(&self) -> ImageConfig {
        ImageConfig {
            pull_policy: self.tor_operator_image_pull_policy.into(),
            uri: image_uri(
                &self.tor_operator_image_uri,
                self.tor_operator_image_repository.as_deref(),
                self.tor_operator_image_tag.as_deref(),
            ),
        }
    }
}

/// Runs the controllers and the web server until one of them stops.
///
/// # Errors
///
/// Returns an error if the Kubernetes client can't be created, or the web server stops with an error.
pub async fn run(
    args: &ControllerRunArgs,
    meter: Meter,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    tracing::info!(
        name: "tor_operator.started",
        "started version {}",
        env!("CARGO_PKG_VERSION")
    );

    let mut config = kube::Config::infer().await?;
    config.read_timeout = Some(READ_TIMEOUT);
    config.reset_reader_on_write = true;
    let client = Client::try_from(config)?;

    let metrics = Metrics::new(&meter);

    let health = Health::default();
    let scopes = Scope::from_namespaces(&args.scope_namespaces, &health);
    let controllers = scopes
        .iter()
        .map(|scope| Box::pin(run_controllers(args, &client, &metrics, scope)));

    let http_server = async {
        match args.port {
            Some(port) => http_server::run(port, health).await,
            None => std::future::pending().await,
        }
    };

    tokio::select! {
        result = http_server => { result?; },
        _ = futures::future::select_all(controllers) => {},
    }

    Ok(())
}

/// Runs every controller in `scope` until one of them stops.
async fn run_controllers(
    args: &ControllerRunArgs,
    client: &Client,
    metrics: &Metrics,
    scope: &Scope,
) {
    let onion_balance_config = onion_balance::Config {
        onion_balance_image: args.onion_balance_image(),
        pod_network_ip_families: args.pod_network_ip_families(),
        tor_image: args.tor_image(),
        tor_operator_image: args.tor_operator_image(),
    };
    let onion_service_config = onion_service::Config {
        pod_network_ip_families: args.pod_network_ip_families(),
        tor_image: args.tor_image(),
        tor_operator_image: args.tor_operator_image(),
    };
    let tor_proxy_config = tor_proxy::Config {
        pod_network_ip_families: args.pod_network_ip_families(),
        tor_image: args.tor_image(),
        tor_operator_image: args.tor_operator_image(),
    };

    tokio::select! {
        () = onion_balance::run_controller(client.clone(), scope, onion_balance_config, metrics.clone()) => {},
        () = onion_key::run_controller(client.clone(), scope, metrics.clone()) => {},
        () = onion_service::run_controller(client.clone(), scope, onion_service_config, metrics.clone()) => {},
        () = tor_ingress::run_controller(client.clone(), scope, metrics.clone()) => {},
        () = tor_proxy::run_controller(client.clone(), scope, tor_proxy_config, metrics.clone()) => {},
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

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{ControllerRunArgs, ImagePullPolicy, IpFamily, image_uri};

    #[derive(Parser)]
    struct Command {
        #[command(flatten)]
        args: ControllerRunArgs,
    }

    /// Checks that the tag of `uri` is `name` and a build number.
    fn assert_build_of(uri: &str, name: &str) {
        let (_, tag) = uri.rsplit_once(':').unwrap();
        let (actual, build) = tag.rsplit_once('.').unwrap();
        assert_eq!(actual, name);
        assert!(build.parse::<u32>().is_ok(), "{uri}");
    }

    fn dockerfile_arg<'a>(dockerfile: &'a str, name: &str) -> &'a str {
        let prefix = format!("ARG {name}=");
        dockerfile
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap()
    }

    fn controller_run_args(
        tor_operator_image_repository: Option<&str>,
        tor_operator_image_tag: Option<&str>,
    ) -> ControllerRunArgs {
        ControllerRunArgs {
            onion_balance_image_pull_policy: ImagePullPolicy::Always,
            onion_balance_image_repository: None,
            onion_balance_image_tag: None,
            onion_balance_image_uri: "onion-balance:tag".to_string(),
            pod_network_ip_families: vec![IpFamily::Ipv4],
            port: None,
            tor_image_pull_policy: ImagePullPolicy::IfNotPresent,
            tor_image_repository: None,
            tor_image_tag: None,
            tor_image_uri: "tor:tag".to_string(),
            tor_operator_image_pull_policy: ImagePullPolicy::Never,
            tor_operator_image_repository: tor_operator_image_repository.map(str::to_string),
            tor_operator_image_tag: tor_operator_image_tag.map(str::to_string),
            tor_operator_image_uri: "tor-operator:tag".to_string(),
            scope_namespaces: Vec::new(),
        }
    }

    #[test]
    fn controller_run_args_pod_network_ip_families_default_returns_ipv4() {
        // Act
        let actual = Command::try_parse_from(["test"]);

        // Assert
        assert_eq!(
            actual.unwrap().args.pod_network_ip_families,
            [IpFamily::Ipv4]
        );
    }

    #[test]
    fn controller_run_args_pod_network_ip_families_invalid_returns_error() {
        // Act
        let actual = Command::try_parse_from(["test", "--pod-network-ip-families", "IPv5"]);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn controller_run_args_pod_network_ip_families_returns_each() {
        // Act
        let actual = Command::try_parse_from(["test", "--pod-network-ip-families", "IPv6,IPv4"]);

        // Assert
        assert_eq!(
            actual.unwrap().args.pod_network_ip_families,
            [IpFamily::Ipv6, IpFamily::Ipv4]
        );
    }

    #[test]
    fn controller_run_args_scope_namespaces_empty_returns_error() {
        // Act
        let actual = Command::try_parse_from(["test", "--scope-namespaces", ""]);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn controller_run_args_scope_namespaces_returns_each() {
        // Act
        let actual = Command::try_parse_from(["test", "--scope-namespaces", "shop,blog"]);

        // Assert
        assert_eq!(actual.unwrap().args.scope_namespaces, ["shop", "blog"]);
    }

    #[test]
    fn image_pull_policy_empty_returns_error() {
        // Act
        let actual = Command::try_parse_from(["run", "--tor-image-pull-policy", ""]);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn image_pull_policy_into_string_returns_kubernetes_name() {
        // Act
        let actual = [
            ImagePullPolicy::Always,
            ImagePullPolicy::IfNotPresent,
            ImagePullPolicy::Never,
        ]
        .map(String::from);

        // Assert
        assert_eq!(actual, ["Always", "IfNotPresent", "Never"]);
    }

    #[test]
    fn image_pull_policy_invalid_returns_error() {
        // Act
        let actual = Command::try_parse_from(["run", "--tor-image-pull-policy", "if-not-present"]);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn controller_run_args_onion_balance_image_uri_returns_the_version_of_its_dockerfile() {
        // Arrange
        let version = dockerfile_arg(
            include_str!("../../../containers/onion-balance/Dockerfile"),
            "ONIONBALANCE_VERSION",
        );

        // Act
        let actual = Command::parse_from(["run"]).args.onion_balance_image_uri;

        // Assert
        assert_build_of(&actual, &format!("onion-balance-{version}"));
    }

    #[test]
    fn controller_run_args_tor_image_uri_returns_the_version_of_its_dockerfile() {
        // Arrange
        let version = dockerfile_arg(
            include_str!("../../../containers/tor/Dockerfile"),
            "TOR_VERSION",
        );

        // Act
        let actual = Command::parse_from(["run"]).args.tor_image_uri;

        // Assert
        assert_build_of(&actual, &format!("tor-{version}"));
    }

    #[test]
    fn image_pull_policy_kubernetes_name_returns_parsed() {
        // Act
        let actual = Command::try_parse_from(["run", "--tor-image-pull-policy", "Never"])
            .map(|command| command.args.tor_image_pull_policy);

        // Assert
        assert_eq!(actual.ok(), Some(ImagePullPolicy::Never));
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
    fn pod_network_ip_families_repeated_in_any_order_returns_each_once_ipv4_first() {
        // Arrange
        let args = ControllerRunArgs {
            pod_network_ip_families: vec![IpFamily::Ipv6, IpFamily::Ipv4, IpFamily::Ipv6],
            ..controller_run_args(None, None)
        };

        // Act
        let actual = args.pod_network_ip_families();

        // Assert
        assert_eq!(actual, [IpFamily::Ipv4, IpFamily::Ipv6]);
    }

    #[test]
    fn tor_operator_image_repository_and_tag_returns_overridden() {
        // Arrange
        let args = controller_run_args(Some("repository"), Some("version"));

        // Act
        let actual = args.tor_operator_image().uri;

        // Assert
        assert_eq!(actual, "repository:version");
    }

    #[test]
    fn tor_operator_image_unset_returns_uri() {
        // Arrange
        let args = controller_run_args(None, None);

        // Act
        let actual = args.tor_operator_image().uri;

        // Assert
        assert_eq!(actual, "tor-operator:tag");
    }
}
