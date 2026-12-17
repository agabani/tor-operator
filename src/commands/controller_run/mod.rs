mod http_server;

use clap::Args;
use opentelemetry_sdk::metrics::SdkMeterProvider;

use crate::{
    controllers::{onion_balance, onion_key, onion_service, tor_ingress, tor_proxy},
    telemetry::metrics::Metrics,
};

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

/// Runs the controllers and the web server until one of them stops.
///
/// # Errors
///
/// Returns an error if the host and port don't form an address, the Kubernetes client can't be
/// created, or the web server stops with an error.
pub async fn run(
    args: &ControllerRunArgs,
    meter_provider: &SdkMeterProvider,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let addr = format!("{}:{}", args.host, args.port).parse()?;

    let client = kube::Client::try_default().await?;

    let onion_balance_config = onion_balance::Config {
        onion_balance_image: onion_balance::ImageConfig {
            pull_policy: args.onion_balance_image_pull_policy.clone(),
            uri: args.onion_balance_image_uri(),
        },
        tor_image: onion_balance::ImageConfig {
            pull_policy: args.tor_image_pull_policy.clone(),
            uri: args.tor_image_uri(),
        },
        tor_operator_image: onion_balance::ImageConfig {
            pull_policy: args.tor_operator_image_pull_policy.clone(),
            uri: args.tor_operator_image_uri(),
        },
    };

    let onion_key_config = onion_key::Config {};

    let onion_service_config = onion_service::Config {
        tor_image: onion_service::ImageConfig {
            pull_policy: args.tor_image_pull_policy.clone(),
            uri: args.tor_image_uri(),
        },
        tor_operator_image: onion_service::ImageConfig {
            pull_policy: args.tor_operator_image_pull_policy.clone(),
            uri: args.tor_operator_image_uri(),
        },
    };

    let tor_ingress_config = tor_ingress::Config {};

    let tor_proxy_config = tor_proxy::Config {
        tor_image: tor_proxy::ImageConfig {
            pull_policy: args.tor_image_pull_policy.clone(),
            uri: args.tor_image_uri(),
        },
        tor_operator_image: tor_proxy::ImageConfig {
            pull_policy: args.tor_operator_image_pull_policy.clone(),
            uri: args.tor_operator_image_uri(),
        },
    };

    let metrics = Metrics::new(meter_provider);

    tokio::select! {
        result = http_server::run(addr) => { result?; },
        () = onion_balance::run_controller(client.clone(), onion_balance_config, metrics.clone()) => {},
        () = onion_key::run_controller(client.clone(), onion_key_config, metrics.clone()) => {},
        () = onion_service::run_controller(client.clone(),onion_service_config, metrics.clone()) => {},
        () = tor_ingress::run_controller(client.clone(), tor_ingress_config, metrics.clone()) => {},
        () = tor_proxy::run_controller(client.clone(), tor_proxy_config, metrics.clone()) => {},
    }

    Ok(())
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
    use super::{ControllerRunArgs, image_uri};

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
