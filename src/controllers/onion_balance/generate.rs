use std::collections::BTreeMap;

use k8s_openapi::{
    ByteString,
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{Container, PodTemplateSpec, Secret, Volume},
    },
    apimachinery::pkg::apis::meta::v1::LabelSelector,
};
use kube::core::ObjectMeta;

use super::{controller::Config, crd::OnionBalance};
use crate::{
    commands::internal::{
        onionbalance_run, tor_check::TorCheckArgsCondition, tor_metrics, tor_run,
    },
    controllers::onion_key::OnionKey,
    kubernetes::{
        ConfigHash, Labels, SelectorLabels, default_image, empty_dir_volume,
        onionbalance_container_liveness_probe,
        pod::layout::{
            CONFIG_YAML_KEY, CONFIGS_MOUNT, CONTROL_SOCKET, COOKIE_AUTH_FILE, METRICS_ADDRESS,
            ONIONBALANCE_CONFIGS_VOLUME, ONIONBALANCE_CONTAINER, ONIONBALANCE_STATUS_SOCKET,
            ONIONBALANCE_TMP_VOLUME, RUN_ONIONBALANCE_MOUNT, RUN_ONIONBALANCE_VOLUME,
            RUN_TOR_MOUNT, RUN_TOR_VOLUME, SECRETS_MOUNT, SECRETS_VOLUME, TMP_DATA_DIR,
            TOR_CONFIGS_VOLUME, TOR_OPERATOR_BINARY, TOR_OPERATOR_MOUNT, TOR_OPERATOR_VOLUME,
            TOR_TMP_SIZE_LIMIT, TOR_TMP_VOLUME, TORRC_KEY, VOLUME_SIZE_LIMIT, tmp_path,
        },
        read_only_root_filesystem, secret_volume, secure_containers, stop_before_start,
        tor_container, tor_env, tor_metrics_container, tor_tmp_dir_mount, vec_get_or_insert,
        volume_mount,
    },
    tor::{
        ConfigYaml, ConfigYamlService, ConfigYamlServiceInstance, SECRET_KEY_FILE, Torrc,
        TorrcTemplateError,
    },
};

pub(super) fn generate_torrc(
    object: &OnionBalance,
    config: &Config,
) -> Result<Torrc, TorrcTemplateError> {
    let mut torrc = Torrc::builder()
        .default_client_use_ipv4(&config.pod_network_ip_families)
        .data_dir(&tmp_path(TMP_DATA_DIR))
        .control_socket(CONTROL_SOCKET)
        .cookie_authentication(true)
        .cookie_auth_file(COOKIE_AUTH_FILE)
        .default_socks_port("0");
    if object.metrics_enabled() {
        torrc = torrc.default_metrics_port(METRICS_ADDRESS);
    }
    torrc.render(object.torrc_template_engine(), object.torrc_template())
}

pub(super) fn generate_config_yaml(object: &OnionBalance) -> ConfigYaml {
    ConfigYaml {
        services: vec![ConfigYamlService {
            instances: object
                .spec
                .onion_services
                .iter()
                .map(|service| ConfigYamlServiceInstance {
                    address: service.onion_key.hostname.to_string(),
                    name: service.onion_key.hostname.to_string(),
                })
                .collect(),
            key: format!("{SECRETS_MOUNT}/{SECRET_KEY_FILE}"),
        }],
        status_socket_location: Some(ONIONBALANCE_STATUS_SOCKET.into()),
    }
}

pub(super) fn generate_deployment(
    object: &OnionBalance,
    config: &Config,
    config_hash: &ConfigHash,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
) -> Deployment {
    Deployment {
        metadata: ObjectMeta {
            name: Some(object.deployment_name().into()),
            annotations: object.deployment().annotations.clone(),
            labels: Some(labels.merged_with(object.deployment().labels.as_ref())),
            ..Default::default()
        },
        spec: Some(DeploymentSpec {
            progress_deadline_seconds: object.deployment().progress_deadline_seconds,
            replicas: Some(1),
            selector: LabelSelector {
                match_labels: Some(selector_labels.into()),
                ..Default::default()
            },
            strategy: Some(stop_before_start()),
            template: PodTemplateSpec {
                metadata: Some(object.deployment().pod_metadata(labels, config_hash)),
                spec: Some(object.deployment().pod_spec(
                    generate_deployment_containers(object, config),
                    &config.tor_operator_image,
                    generate_deployment_volumes(object, onion_key),
                )),
            },
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn generate_deployment_containers(object: &OnionBalance, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment().containers.clone().unwrap_or_default();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == ONIONBALANCE_CONTAINER);
        container.name = ONIONBALANCE_CONTAINER.to_string();
        container.args = Some(onionbalance_run::container_args());
        container.command = Some(vec![TOR_OPERATOR_BINARY.into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        default_image(container, &config.onion_balance_image);
        container.liveness_probe = Some(onionbalance_container_liveness_probe(
            container.liveness_probe.take(),
        ));
        volume_mount(container, SECRETS_VOLUME, SECRETS_MOUNT, true);
        volume_mount(container, ONIONBALANCE_CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, true);
        volume_mount(
            container,
            RUN_ONIONBALANCE_VOLUME,
            RUN_ONIONBALANCE_MOUNT,
            false,
        );
        tor_tmp_dir_mount(container, ONIONBALANCE_TMP_VOLUME);
        read_only_root_filesystem(container);
    }

    {
        let container = tor_container(
            &mut containers,
            &config.tor_image,
            tor_run::container_args(None, None),
            TorCheckArgsCondition::ConnectedOrConnecting,
            TorCheckArgsCondition::CircuitEstablished,
        );
        volume_mount(container, TOR_CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, false);
    }

    if let Some(container) = tor_metrics_container(
        &mut containers,
        &config.tor_operator_image,
        object,
        object.metrics_enabled(),
    ) {
        container
            .args
            .get_or_insert_default()
            .extend(tor_metrics::onionbalance_container_args());
        volume_mount(
            container,
            RUN_ONIONBALANCE_VOLUME,
            RUN_ONIONBALANCE_MOUNT,
            true,
        );
    }

    secure_containers(&mut containers);
    containers
}

pub(super) fn generate_deployment_volumes(
    object: &OnionBalance,
    onion_key: &OnionKey,
) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();
    secret_volume(
        &mut volumes,
        SECRETS_VOLUME,
        onion_key.secret_name().into(),
        &[SECRET_KEY_FILE],
    );
    secret_volume(
        &mut volumes,
        ONIONBALANCE_CONFIGS_VOLUME,
        object.secret_name().into(),
        &[CONFIG_YAML_KEY],
    );
    secret_volume(
        &mut volumes,
        TOR_CONFIGS_VOLUME,
        object.secret_name().into(),
        &[TORRC_KEY],
    );
    empty_dir_volume(&mut volumes, TOR_OPERATOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, RUN_ONIONBALANCE_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, RUN_TOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, ONIONBALANCE_TMP_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, TOR_TMP_VOLUME, TOR_TMP_SIZE_LIMIT);
    volumes
}

pub(super) fn generate_secret(
    object: &OnionBalance,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
) -> Secret {
    Secret {
        metadata: ObjectMeta {
            name: Some(object.secret_name().into()),
            annotations: object.secret().annotations.clone(),
            labels: Some(labels.merged_with(object.secret().labels.as_ref())),
            ..Default::default()
        },
        data: Some(BTreeMap::from([
            (TORRC_KEY.into(), ByteString(torrc.to_string().into())),
            (
                CONFIG_YAML_KEY.into(),
                ByteString(config_yaml.to_string().into()),
            ),
        ])),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        controllers::{
            onion_balance::{
                OnionBalanceSpec, OnionBalanceSpecDeployment, OnionBalanceSpecOnionService,
                OnionBalanceSpecOnionServiceOnionKey,
            },
            onion_key::generated_secret,
        },
        kubernetes::{
            DeploymentSettings, ImageConfig, IpFamily, MetricsSettings, TorrcSettings,
            TorrcTemplateEngine, assert_pod_consistent, assert_pod_hardened,
        },
        tor::Hostname,
    };

    fn config() -> Config {
        Config {
            pod_network_ip_families: vec![IpFamily::Ipv4],
            onion_balance_image: ImageConfig {
                pull_policy: "onion-balance-pull-policy".into(),
                uri: "onion-balance:tag".into(),
            },
            tor_image: ImageConfig {
                pull_policy: "tor-pull-policy".into(),
                uri: "tor:tag".into(),
            },
            tor_operator_image: ImageConfig {
                pull_policy: "tor-operator-pull-policy".into(),
                uri: "tor-operator:tag".into(),
            },
        }
    }

    #[test]
    fn generate_config_yaml_onion_services_returns_an_instance_each() {
        // Arrange
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                onion_services: vec![
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: Hostname::new("hostname1.onion".into()),
                        },
                    },
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: Hostname::new("hostname2.onion".into()),
                        },
                    },
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: Hostname::new("hostname3.onion".into()),
                        },
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_config_yaml(&object).to_string();

        // Assert
        assert_eq!(
            actual,
            r"services:
- instances:
  - address: hostname1.onion
    name: hostname1.onion
  - address: hostname2.onion
    name: hostname2.onion
  - address: hostname3.onion
    name: hostname3.onion
  key: /etc/secrets/hs_ed25519_secret_key
status-socket-location: /run/onionbalance/status
"
        );
    }

    #[test]
    fn generate_deployment_containers_metrics_returns_tor_metrics() {
        // Arrange
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                metrics: Some(MetricsSettings { enabled: true }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment_containers(&object, &config());

        // Assert
        assert_eq!(
            actual.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["onionbalance", "tor", "tor-metrics"]
        );
    }

    #[test]
    fn generate_deployment_containers_onionbalance_returns_run_tor_read_only() {
        // Arrange
        let object = &OnionBalance::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers
            .iter()
            .find(|container| container.name == "onionbalance")
            .and_then(|container| container.volume_mounts.as_ref())
            .and_then(|mounts| mounts.iter().find(|mount| mount.name == "run-tor"))
            .and_then(|mount| mount.read_only);

        // Assert
        assert_eq!(actual, Some(true));
    }

    #[test]
    fn generate_deployment_containers_returns_alive_while_connected_or_connecting() {
        // Arrange
        let object = OnionBalance::default();

        // Act
        let containers = generate_deployment_containers(&object, &config());
        let tor = containers.iter().find(|f| f.name == "tor").unwrap();
        let actual = tor.liveness_probe.as_ref().unwrap().exec.as_ref();

        // Assert
        assert_eq!(
            actual.unwrap().command.as_ref().unwrap().last().unwrap(),
            "connected-or-connecting"
        );
    }

    #[test]
    fn generate_deployment_containers_returns_ready_with_circuit_established() {
        // Arrange
        let object = OnionBalance::default();

        // Act
        let containers = generate_deployment_containers(&object, &config());
        let tor = containers.iter().find(|f| f.name == "tor").unwrap();
        let actual = tor.readiness_probe.as_ref().unwrap().exec.as_ref();

        // Assert
        assert_eq!(
            actual.unwrap().command.as_ref().unwrap().last().unwrap(),
            "circuit-established"
        );
    }

    #[test]
    fn generate_deployment_customer_settings_returns_them_in_the_pod() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &OnionBalance {
            metadata: metadata.clone(),
            spec: OnionBalanceSpec {
                deployment: Some(OnionBalanceSpecDeployment {
                    settings: DeploymentSettings {
                        automount_service_account_token: Some(true),
                        node_selector: Some([("disk".into(), "ssd".into())].into()),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_key = &OnionKey {
            metadata,
            ..Default::default()
        };

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        );

        // Assert
        let pod = actual.spec.unwrap().template.spec.unwrap();
        assert_eq!(
            (pod.automount_service_account_token, pod.node_selector),
            (
                Some(true),
                Some([("disk".to_string(), "ssd".to_string())].into())
            )
        );
    }

    #[test]
    fn generate_deployment_default_returns_consistent_pod() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &OnionBalance {
            metadata: metadata.clone(),
            ..Default::default()
        };
        let onion_key = &OnionKey {
            metadata,
            ..Default::default()
        };
        let config_secret = generate_secret(
            object,
            &Labels::default(),
            &generate_torrc(object, &config()).unwrap(),
            &generate_config_yaml(object),
        );
        let secret = generated_secret(onion_key);

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        );

        // Assert
        assert_pod_consistent(
            actual.spec.and_then(|f| f.template.spec).as_ref().unwrap(),
            &[&config_secret, &secret],
        );
    }

    #[test]
    fn generate_deployment_default_returns_hardened_pod() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &OnionBalance {
            metadata: metadata.clone(),
            ..Default::default()
        };
        let onion_key = &OnionKey {
            metadata,
            ..Default::default()
        };

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        );

        // Assert
        assert_pod_hardened(&actual.spec.unwrap().template.spec.unwrap());
    }

    #[test]
    fn generate_deployment_default_returns_one_pod_at_a_time() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            ..Default::default()
        };
        let object = &OnionBalance {
            metadata: metadata.clone(),
            ..Default::default()
        };
        let onion_key = &OnionKey {
            metadata,
            ..Default::default()
        };

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        );

        // Assert
        assert_eq!(actual.spec.unwrap().strategy, Some(stop_before_start()));
    }

    #[test]
    fn generate_deployment_metrics_returns_consistent_pod() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &OnionBalance {
            metadata: metadata.clone(),
            spec: OnionBalanceSpec {
                metrics: Some(MetricsSettings { enabled: true }),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_key = &OnionKey {
            metadata,
            ..Default::default()
        };
        let config_secret = generate_secret(
            object,
            &Labels::default(),
            &generate_torrc(object, &config()).unwrap(),
            &generate_config_yaml(object),
        );
        let secret = generated_secret(onion_key);

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        );

        // Assert
        assert_pod_consistent(
            actual.spec.and_then(|f| f.template.spec).as_ref().unwrap(),
            &[&config_secret, &secret],
        );
    }

    #[test]
    fn generate_deployment_metrics_returns_tor_metrics_with_only_the_status_socket() {
        // Arrange
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                metrics: Some(MetricsSettings { enabled: true }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment_containers(&object, &config());

        // Assert
        let mounts = |name: &str| {
            let container = actual.iter().find(|f| f.name == name).unwrap();
            let mounts = container.volume_mounts.iter().flatten();
            mounts
                .filter(|f| name == "tor-metrics" || f.name == "run-onionbalance")
                .map(|f| (f.name.as_str(), f.read_only))
                .collect::<Vec<_>>()
        };
        assert_eq!(mounts("onionbalance"), [("run-onionbalance", Some(false))]);
        assert_eq!(mounts("tor-metrics"), [("run-onionbalance", Some(true))]);
    }

    #[test]
    fn generate_torrc_default_returns_no_socks_port() {
        // Arrange
        let object = OnionBalance::default();

        // Act
        let actual = generate_torrc(&object, &config()).unwrap().to_string();

        // Assert
        assert_eq!(
            actual,
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0"
        );
    }

    #[test]
    fn generate_torrc_metrics_returns_metrics_port() {
        // Arrange
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                metrics: Some(MetricsSettings { enabled: true }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_torrc(&object, &config()).unwrap().to_string();

        // Assert
        assert_eq!(
            actual,
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
MetricsPort 127.0.0.1:9035
MetricsPortPolicy accept 127.0.0.1"
        );
    }

    #[test]
    fn generate_torrc_placeholder_template_returns_rendered() {
        // Arrange
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                torrc: Some(TorrcSettings {
                    template: Some(
                        "MetricsPort ${TOR_METRIC_PORT}\n%{generated}\nSafeLogging 1\n".into(),
                    ),
                    template_engine: TorrcTemplateEngine::Placeholder,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_torrc(&object, &config()).unwrap().to_string();

        // Assert
        assert_eq!(
            actual,
            r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
SafeLogging 1
"
        );
    }

    #[test]
    fn generate_torrc_pods_without_ipv4_returns_no_ipv4_connections() {
        // Arrange
        let config = Config {
            pod_network_ip_families: vec![IpFamily::Ipv6],
            ..config()
        };
        let object = OnionBalance::default();

        // Act
        let actual = generate_torrc(&object, &config).unwrap().to_string();

        // Assert
        assert!(actual.lines().any(|line| line == "ClientUseIPv4 0"));
    }
}
