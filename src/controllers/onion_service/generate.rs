use std::collections::BTreeMap;

use k8s_openapi::{
    ByteString,
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{Container, PodSpec, PodTemplateSpec, Secret, Volume},
    },
    apimachinery::pkg::apis::meta::v1::LabelSelector,
};
use kube::core::ObjectMeta;

use super::{controller::Config, crd::OnionService};
use crate::{
    commands::internal::tor_check::TorCheckArgsCondition,
    commands::internal::tor_run,
    controllers::onion_key::OnionKey,
    kubernetes::{
        ConfigHash, Labels, SelectorLabels, drain, drain_grace_period_seconds, empty_dir_volume,
        hidden_service_mount, memory_volume,
        pod::layout::{
            CONFIGS_MOUNT, CONFIGS_VOLUME, CONTROL_SOCKET, COOKIE_AUTH_FILE,
            HIDDEN_SERVICE_SIZE_LIMIT, HIDDEN_SERVICE_VOLUME, METRICS_ADDRESS, OB_CONFIG_KEY,
            RUN_TOR_MOUNT, RUN_TOR_VOLUME, SECRETS_MOUNT, SECRETS_VOLUME, TMP_DATA_DIR,
            TMP_HIDDEN_SERVICE_DIR, TOR_OPERATOR_MOUNT, TOR_OPERATOR_VOLUME, TOR_TMP_SIZE_LIMIT,
            TOR_TMP_VOLUME, TORRC_KEY, VOLUME_SIZE_LIMIT, tmp_path,
        },
        secret_volume, secure_containers, stop_before_start, tor_container, tor_metrics_container,
        volume_mount,
    },
    tor::{HIDDEN_SERVICE_FILES, OBConfig, Torrc, TorrcTemplateError},
};

pub(super) fn generate_ob_config(object: &OnionService) -> Option<OBConfig> {
    object.onion_balance_onion_key_hostname().map(OBConfig::new)
}

pub(super) fn generate_torrc(
    object: &OnionService,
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
    torrc = torrc.hidden_service_dir(&tmp_path(TMP_HIDDEN_SERVICE_DIR));
    if object.onion_balanced() {
        torrc = torrc.hidden_service_onion_balance_instance(true);
    }
    torrc = object.ports().iter().fold(torrc, |torrc, port| {
        torrc.hidden_service_port(port.virtport, &port.target)
    });
    torrc.render(object.torrc_template_engine(), object.torrc_template())
}

/// How long the tor container keeps serving after its pod is told to stop, while the `OnionBalance`
/// publishes a descriptor without it.
const TOR_CONTAINER_DRAIN_SECONDS: i64 = 300;

pub(super) fn generate_deployment(
    object: &OnionService,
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
                spec: Some(PodSpec {
                    termination_grace_period_seconds: object
                        .deployment()
                        .termination_grace_period_seconds
                        .or_else(|| {
                            object
                                .onion_balanced()
                                .then(|| drain_grace_period_seconds(TOR_CONTAINER_DRAIN_SECONDS))
                        }),
                    ..object.deployment().pod_spec(
                        generate_deployment_containers(object, config),
                        &config.tor_operator_image,
                        generate_deployment_volumes(object, onion_key),
                    )
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn generate_deployment_containers(object: &OnionService, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment().containers.clone().unwrap_or_default();
    let drain_seconds = object
        .onion_balanced()
        .then_some(TOR_CONTAINER_DRAIN_SECONDS);

    {
        let ob_config = object
            .onion_balanced()
            .then(|| format!("{CONFIGS_MOUNT}/{OB_CONFIG_KEY}"));
        let args = tor_run::container_args(Some(SECRETS_MOUNT), ob_config.as_deref());
        let container = tor_container(
            &mut containers,
            &config.tor_image,
            args,
            TorCheckArgsCondition::ConnectedOrConnecting,
            TorCheckArgsCondition::CircuitEstablished,
        );

        if let Some(seconds) = drain_seconds {
            drain(container, seconds);
        }

        volume_mount(container, SECRETS_VOLUME, SECRETS_MOUNT, true);
        volume_mount(container, CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, false);
        hidden_service_mount(container, HIDDEN_SERVICE_VOLUME);
    }

    // Tor's metrics last while it drains.
    if let Some(container) = tor_metrics_container(
        &mut containers,
        &config.tor_operator_image,
        object,
        object.metrics_enabled(),
    ) && let Some(seconds) = drain_seconds
    {
        drain(container, seconds);
    }

    secure_containers(&mut containers);
    containers
}

fn generate_deployment_volumes(object: &OnionService, onion_key: &OnionKey) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();
    secret_volume(
        &mut volumes,
        SECRETS_VOLUME,
        onion_key.secret_name().into(),
        &HIDDEN_SERVICE_FILES,
    );
    secret_volume(
        &mut volumes,
        CONFIGS_VOLUME,
        object.secret_name().into(),
        if object.onion_balanced() {
            &[TORRC_KEY, OB_CONFIG_KEY]
        } else {
            &[TORRC_KEY]
        },
    );
    memory_volume(
        &mut volumes,
        HIDDEN_SERVICE_VOLUME,
        HIDDEN_SERVICE_SIZE_LIMIT,
    );
    empty_dir_volume(&mut volumes, TOR_OPERATOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, RUN_TOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, TOR_TMP_VOLUME, TOR_TMP_SIZE_LIMIT);
    volumes
}

pub(super) fn generate_secret(
    object: &OnionService,
    labels: &Labels,
    ob_config: Option<&OBConfig>,
    torrc: &Torrc,
) -> Secret {
    Secret {
        metadata: ObjectMeta {
            name: Some(object.secret_name().into()),
            annotations: object.secret().annotations.clone(),
            labels: Some(labels.merged_with(object.secret().labels.as_ref())),
            ..Default::default()
        },
        data: Some({
            let mut data =
                BTreeMap::from([(TORRC_KEY.into(), ByteString(torrc.to_string().into()))]);
            if let Some(ob_config) = ob_config {
                data.insert(
                    OB_CONFIG_KEY.into(),
                    ByteString(ob_config.to_string().into()),
                );
            }
            data
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::{
        EnvVar, ExecAction, Lifecycle, LifecycleHandler, SleepAction,
    };

    use super::*;
    use crate::{
        controllers::{
            onion_key::generated_secret,
            onion_service::{
                OnionServiceSpec, OnionServiceSpecDeployment, OnionServiceSpecHiddenServicePort,
                OnionServiceSpecOnionBalance, OnionServiceSpecOnionBalanceOnionKey,
            },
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

    fn hidden_service(deployment: Deployment) -> (Option<String>, Option<String>) {
        let pod = deployment.spec.unwrap().template.spec.unwrap();
        let medium = pod
            .volumes
            .unwrap()
            .into_iter()
            .find(|volume| volume.name == HIDDEN_SERVICE_VOLUME)
            .and_then(|volume| volume.empty_dir?.medium);
        let mount_path = pod
            .containers
            .into_iter()
            .find(|container| container.name == "tor")
            .and_then(|container| container.volume_mounts)
            .unwrap()
            .into_iter()
            .find(|mount| mount.name == HIDDEN_SERVICE_VOLUME)
            .map(|mount| mount.mount_path);
        (medium, mount_path)
    }

    fn onion_service() -> OnionService {
        OnionService {
            metadata: ObjectMeta {
                name: Some("a".into()),
                namespace: Some("n".into()),
                uid: Some("u".into()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn generate_deployment_annotations_returns_them_on_the_deployment_only() {
        // Arrange
        let mut object = onion_service();
        object.spec.deployment = Some(OnionServiceSpecDeployment {
            settings: DeploymentSettings {
                annotations: Some([("team".into(), "shop".into())].into()),
                ..Default::default()
            },
            ..Default::default()
        });
        let config_hash = ConfigHash::new(None, None);

        // Act
        let actual = generate_deployment(
            &object,
            &config(),
            &config_hash,
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            &OnionKey::default(),
        );

        // Assert
        assert_eq!(
            (
                actual.metadata.annotations,
                actual.spec.unwrap().template.metadata.unwrap().annotations
            ),
            (
                Some([("team".into(), "shop".into())].into()),
                Some(config_hash.annotations(None))
            )
        );
    }

    #[test]
    fn generate_deployment_containers_customer_pre_stop_returns_kept() {
        // Arrange
        let pre_stop = LifecycleHandler {
            exec: Some(ExecAction {
                command: Some(vec!["customer".to_string()]),
            }),
            ..Default::default()
        };
        let object = &OnionService {
            spec: OnionServiceSpec {
                deployment: Some(OnionServiceSpecDeployment {
                    settings: DeploymentSettings {
                        containers: Some(vec![Container {
                            name: "tor".into(),
                            lifecycle: Some(Lifecycle {
                                pre_stop: Some(pre_stop.clone()),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }]),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("hostname.onion".into()),
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers
            .iter()
            .find(|f| f.name == "tor")
            .and_then(|f| f.lifecycle.as_ref())
            .and_then(|f| f.pre_stop.as_ref());

        // Assert
        assert_eq!(actual, Some(&pre_stop));
    }

    #[test]
    fn generate_deployment_containers_default_returns_no_lifecycle() {
        // Arrange
        let object = &OnionService::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers.iter().find(|f| f.name == "tor").unwrap();

        // Assert
        assert_eq!(actual.lifecycle, None);
    }

    #[test]
    fn generate_deployment_containers_metrics_returns_tor_metrics() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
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
            ["tor", "tor-metrics"]
        );
    }

    #[test]
    fn generate_deployment_containers_onion_balanced_metrics_returns_tor_metrics_drained_with_tor()
    {
        // Arrange
        let object = &OnionService {
            spec: OnionServiceSpec {
                metrics: Some(MetricsSettings { enabled: true }),
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("hostname.onion".into()),
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers
            .iter()
            .find(|f| f.name == "tor-metrics")
            .and_then(|f| f.lifecycle.as_ref())
            .and_then(|f| f.pre_stop.as_ref());

        // Assert
        assert_eq!(
            actual,
            Some(&LifecycleHandler {
                sleep: Some(SleepAction { seconds: 300 }),
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_deployment_containers_onion_balanced_returns_drain() {
        // Arrange
        let object = &OnionService {
            spec: OnionServiceSpec {
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("hostname.onion".into()),
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers
            .iter()
            .find(|f| f.name == "tor")
            .and_then(|f| f.lifecycle.as_ref())
            .and_then(|f| f.pre_stop.as_ref());

        // Assert
        assert_eq!(
            actual,
            Some(&LifecycleHandler {
                sleep: Some(SleepAction { seconds: 300 }),
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_deployment_containers_returns_alive_while_connected_or_connecting() {
        // Arrange
        let object = OnionService::default();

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
        let object = OnionService::default();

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
        let object = &OnionService {
            metadata: metadata.clone(),
            spec: OnionServiceSpec {
                deployment: Some(OnionServiceSpecDeployment {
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
    fn generate_deployment_customer_tor_tmp_dir_returns_hidden_service_in_memory_in_it() {
        // Arrange
        let mut object = onion_service();
        object.spec.deployment = Some(OnionServiceSpecDeployment {
            settings: DeploymentSettings {
                containers: Some(vec![Container {
                    env: Some(vec![EnvVar {
                        name: "TOR_TMP_DIR".into(),
                        value: Some("/scratch".into()),
                        value_from: None,
                    }]),
                    name: "tor".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            },
            ..Default::default()
        });

        // Act
        let actual = generate_deployment(
            &object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            &OnionKey::default(),
        );

        // Assert
        assert_eq!(
            hidden_service(actual),
            (Some("Memory".into()), Some("/scratch/var/lib/tor".into()))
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
        let object = &OnionService {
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
            generate_ob_config(object).as_ref(),
            &generate_torrc(object, &config()).unwrap(),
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
        let object = &OnionService {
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
    fn generate_deployment_default_returns_hidden_service_in_memory() {
        // Act
        let actual = generate_deployment(
            &onion_service(),
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            &OnionKey::default(),
        );

        // Assert
        assert_eq!(
            hidden_service(actual),
            (Some("Memory".into()), Some("/tmp/tor/var/lib/tor".into()))
        );
    }

    #[test]
    fn generate_deployment_default_returns_one_pod_at_a_time() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            ..Default::default()
        };
        let object = &OnionService {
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
    fn generate_deployment_onion_balanced_returns_consistent_pod() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &OnionService {
            metadata: metadata.clone(),
            spec: OnionServiceSpec {
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("balance.onion".into()),
                    },
                }),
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
            generate_ob_config(object).as_ref(),
            &generate_torrc(object, &config()).unwrap(),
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
    fn generate_deployment_onion_balanced_returns_time_to_drain_and_stop() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &OnionService {
            metadata: metadata.clone(),
            spec: OnionServiceSpec {
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("balance.onion".into()),
                    },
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
        assert_eq!(pod.termination_grace_period_seconds, Some(330));
    }

    #[test]
    fn generate_ob_config_default_returns_none() {
        // Arrange
        let object = OnionService::default();

        // Act
        let actual = generate_ob_config(&object);

        // Assert
        assert!(actual.is_none());
    }

    #[test]
    fn generate_ob_config_onion_balanced_returns_master_onion_address() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("hostname.onion".into()),
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_ob_config(&object).unwrap().to_string();

        // Assert
        assert_eq!(actual, "MasterOnionAddress hostname.onion");
    }

    #[test]
    fn generate_torrc_metrics_returns_metrics_port() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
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
MetricsPortPolicy accept 127.0.0.1
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service"
        );
    }

    #[test]
    fn generate_torrc_onion_balanced_returns_instance_option() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("hostname.onion".into()),
                    },
                }),
                ports: vec![
                    OnionServiceSpecHiddenServicePort {
                        target: "example:80".into(),
                        virtport: 80,
                    },
                    OnionServiceSpecHiddenServicePort {
                        target: "example:443".into(),
                        virtport: 443,
                    },
                ],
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
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServiceOnionbalanceInstance 1
HiddenServicePort 80 example:80
HiddenServicePort 443 example:443"
        );
    }

    #[test]
    fn generate_torrc_placeholder_template_returns_rendered() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
                ports: vec![OnionServiceSpecHiddenServicePort {
                    target: "example:80".into(),
                    virtport: 80,
                }],
                torrc: Some(TorrcSettings {
                    template: Some(
                        "SafeLogging 1\n%{generated}\nHiddenServiceExportCircuitID haproxy\n"
                            .into(),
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
            r"SafeLogging 1
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
HiddenServiceExportCircuitID haproxy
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
        let object = OnionService::default();

        // Act
        let actual = generate_torrc(&object, &config).unwrap().to_string();

        // Assert
        assert!(actual.lines().any(|line| line == "ClientUseIPv4 0"));
    }

    #[test]
    fn generate_torrc_ports_returns_hidden_service_ports() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
                ports: vec![
                    OnionServiceSpecHiddenServicePort {
                        target: "example:80".into(),
                        virtport: 80,
                    },
                    OnionServiceSpecHiddenServicePort {
                        target: "example:443".into(),
                        virtport: 443,
                    },
                ],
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
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
HiddenServicePort 443 example:443"
        );
    }

    #[test]
    fn generate_torrc_template_socks_port_returns_default_omitted() {
        // Arrange
        let object = OnionService {
            spec: OnionServiceSpec {
                ports: vec![OnionServiceSpecHiddenServicePort {
                    target: "example:80".into(),
                    virtport: 80,
                }],
                torrc: Some(TorrcSettings {
                    template: Some("SocksPort 127.0.0.1:1".into()),
                    template_engine: TorrcTemplateEngine::Prepend,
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
            r"SocksPort 127.0.0.1:1
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80"
        );
    }
}
