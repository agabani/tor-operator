use std::collections::BTreeMap;

use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{
            ConfigMap, Container, LifecycleHandler, PodSpec, PodTemplateSpec, SleepAction, Volume,
        },
    },
    apimachinery::pkg::apis::meta::v1::LabelSelector,
};
use kube::{Resource, core::ObjectMeta};

use super::{controller::Config, crd::OnionService};
use crate::{
    Error, Result,
    controllers::onion_key::OnionKey,
    kubernetes::{
        Annotations, HIDDEN_SERVICE_FILES, HIDDEN_SERVICE_SETUP, Labels, SelectorLabels,
        config_map_volume, empty_dir_volume, secret_volume, secure_containers, tor_container,
        tor_operator_init_containers, volume_mount,
    },
    tor::{OBConfig, Torrc, TorrcTemplateError},
};

pub(super) fn generate_ob_config(object: &OnionService) -> Option<OBConfig> {
    object
        .onion_balance_onion_key_hostname()
        .map(|hostname| OBConfig::builder().master_onion_address(hostname).build())
}

pub(super) fn generate_torrc(object: &OnionService) -> Result<Torrc, TorrcTemplateError> {
    let mut torrc = Torrc::builder()
        .data_dir("${TOR_TMP_DIR}/home/.tor")
        .control_socket("/run/tor/control/socket")
        .cookie_authentication(true)
        .cookie_auth_file("/run/tor/control/cookie")
        .default_socks_port("0")
        .hidden_service_dir("${TOR_TMP_DIR}/var/lib/tor/hidden_service");
    if object.onion_balanced() {
        torrc = torrc.hidden_service_onion_balance_instance(true);
    }
    torrc = object.ports().iter().fold(torrc, |torrc, port| {
        torrc.hidden_service_port(port.virtport, &port.target)
    });
    torrc.render(object.torrc_template_engine(), object.torrc_template())
}

pub(super) fn generate_config_map(
    object: &OnionService,
    annotations: &Annotations,
    labels: &Labels,
    ob_config: Option<&OBConfig>,
    torrc: &Torrc,
) -> Result<ConfigMap> {
    Ok(ConfigMap {
        metadata: ObjectMeta {
            name: Some(object.config_map_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.config_map().annotations.as_ref())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.config_map().labels.as_ref())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        data: Some({
            let mut data = BTreeMap::from([("torrc".into(), torrc.to_string())]);
            if let Some(ob_config) = ob_config {
                data.insert("ob_config".into(), ob_config.to_string());
            }
            data
        }),
        ..Default::default()
    })
}

/// How long the tor container keeps serving after its pod is told to stop.
pub(super) const TOR_CONTAINER_DRAIN_SECONDS: i64 = 120;

/// How long tor gets to stop after its drain.
pub(super) const TOR_CONTAINER_STOP_SECONDS: i64 = 30;

/// Keeps tor serving after the pod is told to stop, so requests in flight can
/// finish while the `OnionBalance` publishes a descriptor without it.
fn tor_container_drain() -> LifecycleHandler {
    LifecycleHandler {
        sleep: Some(SleepAction {
            seconds: TOR_CONTAINER_DRAIN_SECONDS,
        }),
        ..Default::default()
    }
}

pub(super) fn generate_deployment(
    object: &OnionService,
    config: &Config,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
) -> Result<Deployment> {
    Ok(Deployment {
        metadata: ObjectMeta {
            name: Some(object.deployment_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.deployment().annotations.as_ref())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.deployment().labels.as_ref())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: Some(DeploymentSpec {
            progress_deadline_seconds: object.deployment().progress_deadline_seconds,
            replicas: Some(1),
            selector: LabelSelector {
                match_labels: Some(selector_labels.into()),
                ..Default::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    annotations: Some(
                        annotations
                            .clone()
                            .append_reverse(object.deployment().annotations.as_ref())
                            .into(),
                    ),
                    labels: Some(
                        labels
                            .clone()
                            .append_reverse(object.deployment().labels.as_ref())
                            .into(),
                    ),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    affinity: object.deployment().affinity.clone(),
                    containers: generate_deployment_containers(object, config),
                    image_pull_secrets: object.deployment().image_pull_secrets.clone(),
                    init_containers: Some(tor_operator_init_containers(
                        object.deployment(),
                        &config.tor_operator_image,
                    )),
                    node_selector: object.deployment().node_selector.clone(),
                    security_context: Some(object.deployment().pod_security_context()),
                    termination_grace_period_seconds: object
                        .deployment_termination_grace_period_seconds(),
                    tolerations: object.deployment().tolerations.clone(),
                    topology_spread_constraints: object
                        .deployment()
                        .topology_spread_constraints
                        .clone(),
                    volumes: Some(generate_deployment_volumes(object, onion_key)),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn generate_deployment_containers(object: &OnionService, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment().containers.clone().unwrap_or_default();

    {
        let mut setup = HIDDEN_SERVICE_SETUP.to_vec();
        if object.onion_balanced() {
            setup.push(
                "cp -L /etc/configs/ob_config $TOR_TMP_DIR/var/lib/tor/hidden_service/ob_config",
            );
        }

        let container = tor_container(&mut containers, &config.tor_image, &setup);

        if object.onion_balanced() {
            container
                .lifecycle
                .get_or_insert_with(Default::default)
                .pre_stop
                .get_or_insert_with(tor_container_drain);
        }

        volume_mount(container, "etc-secrets", "/etc/secrets", true);
        volume_mount(container, "etc-configs", "/etc/configs", true);
        volume_mount(container, "opt-tor-operator", "/opt/tor-operator", true);
        volume_mount(container, "run-tor", "/run/tor", false);
    }

    secure_containers(&mut containers);
    containers
}

fn generate_deployment_volumes(object: &OnionService, onion_key: &OnionKey) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();
    secret_volume(
        &mut volumes,
        "etc-secrets",
        onion_key.secret_name().into(),
        &HIDDEN_SERVICE_FILES,
    );
    config_map_volume(
        &mut volumes,
        "etc-configs",
        object.config_map_name().into(),
        if object.onion_balanced() {
            &["torrc", "ob_config"]
        } else {
            &["torrc"]
        },
    );
    empty_dir_volume(&mut volumes, "opt-tor-operator");
    empty_dir_volume(&mut volumes, "run-tor");
    volumes
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::{
        EmptyDirVolumeSource, ExecAction, Lifecycle, Probe, VolumeMount,
    };

    use super::*;
    use crate::{
        controllers::onion_service::{
            OnionServiceSpec, OnionServiceSpecDeployment, OnionServiceSpecHiddenServicePort,
            OnionServiceSpecOnionBalance, OnionServiceSpecOnionBalanceOnionKey,
        },
        kubernetes::{
            DeploymentSettings, ImageConfig, Torrc as KubernetesTorrc, TorrcTemplateEngine,
            tor_container_liveness_probe, tor_container_readiness_probe,
        },
        tor::Hostname,
    };

    #[test]
    fn config_default() {
        let object = &OnionService {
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

        let ob_config = generate_ob_config(object);

        assert!(ob_config.is_none());

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
HiddenServicePort 443 example:443",
            torrc.to_string()
        );
    }

    #[test]
    fn config_template_prepend() {
        let object = |template_engine| OnionService {
            spec: OnionServiceSpec {
                ports: vec![OnionServiceSpecHiddenServicePort {
                    target: "example:80".into(),
                    virtport: 80,
                }],
                torrc: Some(KubernetesTorrc {
                    template: Some("SafeLogging 1\nMetricsPort ${TOR_METRIC_PORT}".into()),
                    template_engine,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let expected = r"SafeLogging 1
MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80";

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::default()))
                .unwrap()
                .to_string()
        );
        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::Prepend))
                .unwrap()
                .to_string()
        );
    }

    #[test]
    fn config_template_socks_port() {
        let object = OnionService {
            spec: OnionServiceSpec {
                ports: vec![OnionServiceSpecHiddenServicePort {
                    target: "example:80".into(),
                    virtport: 80,
                }],
                torrc: Some(KubernetesTorrc {
                    template: Some("SocksPort 127.0.0.1:1".into()),
                    template_engine: TorrcTemplateEngine::Prepend,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(&object).unwrap();

        assert_eq!(
            r"SocksPort 127.0.0.1:1
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80",
            torrc.to_string()
        );
    }

    #[test]
    fn config_template_placeholder() {
        let object = &OnionService {
            spec: OnionServiceSpec {
                ports: vec![OnionServiceSpecHiddenServicePort {
                    target: "example:80".into(),
                    virtport: 80,
                }],
                torrc: Some(KubernetesTorrc {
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

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"SafeLogging 1
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
HiddenServiceExportCircuitID haproxy
",
            torrc.to_string()
        );
    }

    #[test]
    fn config_onion_balance() {
        let object = &OnionService {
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

        let ob_config = generate_ob_config(object).unwrap();

        assert_eq!("MasterOnionAddress hostname.onion", ob_config.to_string());

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServiceOnionbalanceInstance 1
HiddenServicePort 80 example:80
HiddenServicePort 443 example:443",
            torrc.to_string()
        );
    }

    #[test]
    fn config_onion_balance_template_prepend() {
        let object = |template_engine| OnionService {
            spec: OnionServiceSpec {
                onion_balance: Some(OnionServiceSpecOnionBalance {
                    onion_key: OnionServiceSpecOnionBalanceOnionKey {
                        hostname: Hostname::new("hostname.onion".into()),
                    },
                }),
                ports: vec![OnionServiceSpecHiddenServicePort {
                    target: "example:80".into(),
                    virtport: 80,
                }],
                torrc: Some(KubernetesTorrc {
                    template: Some("SafeLogging 1\nMetricsPort ${TOR_METRIC_PORT}".into()),
                    template_engine,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let expected = r"SafeLogging 1
MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServiceOnionbalanceInstance 1
HiddenServicePort 80 example:80";

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::default()))
                .unwrap()
                .to_string()
        );
        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::Prepend))
                .unwrap()
                .to_string()
        );
    }

    #[test]
    fn config_onion_balance_template_placeholder() {
        let object = &OnionService {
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
                torrc: Some(KubernetesTorrc {
                    template: Some(
                        "MetricsPort ${TOR_METRIC_PORT}\n  %{generated}\nHiddenServiceMaxStreams 32"
                            .into(),
                    ),
                    template_engine: TorrcTemplateEngine::Placeholder,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServiceOnionbalanceInstance 1
HiddenServicePort 80 example:80
HiddenServicePort 443 example:443
HiddenServiceMaxStreams 32",
            torrc.to_string()
        );
    }

    fn config() -> Config {
        Config {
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
    fn generate_deployment_containers_customer_readiness_probe_returns_kept() {
        // Arrange
        let probe = Probe {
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
                            readiness_probe: Some(probe.clone()),
                            ..Default::default()
                        }]),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers.iter().find(|f| f.name == "tor").unwrap();

        // Assert
        assert_eq!(
            (
                actual.liveness_probe.clone(),
                actual.readiness_probe.clone()
            ),
            (Some(tor_container_liveness_probe(None)), Some(probe))
        );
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
    fn generate_deployment_containers_default_returns_run_tor_mount() {
        // Arrange
        let object = &OnionService::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers
            .iter()
            .find(|f| f.name == "tor")
            .and_then(|f| f.volume_mounts.as_ref())
            .and_then(|f| f.iter().find(|f| f.name == "run-tor"));

        // Assert
        assert_eq!(
            actual,
            Some(&VolumeMount {
                mount_path: "/run/tor".into(),
                name: "run-tor".into(),
                read_only: Some(false),
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_deployment_containers_default_returns_tor_check_probes() {
        // Arrange
        let object = &OnionService::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers.iter().find(|f| f.name == "tor").unwrap();

        // Assert
        assert_eq!(
            (
                actual.liveness_probe.clone(),
                actual.readiness_probe.clone()
            ),
            (
                Some(tor_container_liveness_probe(None)),
                Some(tor_container_readiness_probe(None))
            )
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
                sleep: Some(SleepAction { seconds: 120 }),
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_deployment_volumes_default_returns_run_tor() {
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
        let volumes = generate_deployment_volumes(object, onion_key);
        let actual = volumes.iter().find(|f| f.name == "run-tor");

        // Assert
        assert_eq!(
            actual,
            Some(&Volume {
                empty_dir: Some(EmptyDirVolumeSource::default()),
                name: "run-tor".into(),
                ..Default::default()
            })
        );
    }
}
