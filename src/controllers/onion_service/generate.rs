use std::collections::BTreeMap;

use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{
            ConfigMap, ConfigMapVolumeSource, Container, EmptyDirVolumeSource, KeyToPath,
            LifecycleHandler, PodSpec, PodTemplateSpec, SecretVolumeSource, SleepAction, Volume,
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
        Annotations, Labels, SelectorLabels, container_security_context,
        tor_container_liveness_probe, tor_container_readiness_probe, tor_env, vec_get_or_insert,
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

#[allow(clippy::too_many_lines)]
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
                    init_containers: Some(generate_deployment_init_containers(object, config)),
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
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor");
        container.name = "tor".to_string();
        container.args = Some(vec![
            "-c".into(),
            {
                let mut commands = vec!["mkdir -p -m 700 $TOR_TMP_DIR"];

                // hidden_service
                commands.push("mkdir -p $TOR_TMP_DIR/var/lib/tor/hidden_service");
                commands.push("chmod 700 $TOR_TMP_DIR/var/lib/tor/hidden_service");
                commands.push("cp -L /etc/secrets/* $TOR_TMP_DIR/var/lib/tor/hidden_service");

                // ob_config
                if object.onion_balanced() {
                    commands.push("cp -L /etc/configs/ob_config $TOR_TMP_DIR/var/lib/tor/hidden_service/ob_config");
                }

                // torrc
                commands.push("mkdir -p $TOR_TMP_DIR/usr/local/etc/tor");
                commands.push("envsubst < /etc/configs/torrc > $TOR_TMP_DIR/usr/local/etc/tor/torrc");

                // data directory
                commands.push("mkdir -p $TOR_TMP_DIR/home/.tor");
                commands.push("chmod 700 $TOR_TMP_DIR/home/.tor");

                // control socket
                commands.push("mkdir -p /run/tor/control");
                commands.push("chmod 700 /run/tor/control");

                // executable
                commands.push("tor -f $TOR_TMP_DIR/usr/local/etc/tor/torrc");
                commands
            }
            .join(" && "),
        ]);
        container.command = Some(vec!["/bin/bash".into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        container.image = Some(config.tor_image.uri.clone());
        container.image_pull_policy = Some(config.tor_image.pull_policy.clone());
        container.liveness_probe = Some(tor_container_liveness_probe(
            container.liveness_probe.take(),
        ));
        container.readiness_probe = Some(tor_container_readiness_probe(
            container.readiness_probe.take(),
        ));

        if object.onion_balanced() {
            container
                .lifecycle
                .get_or_insert_with(Default::default)
                .pre_stop
                .get_or_insert_with(tor_container_drain);
        }

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-secrets");
            volume_mount.name = "etc-secrets".to_string();
            volume_mount.mount_path = "/etc/secrets".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-configs");
            volume_mount.name = "etc-configs".to_string();
            volume_mount.mount_path = "/etc/configs".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "opt-tor-operator");
            volume_mount.name = "opt-tor-operator".to_string();
            volume_mount.mount_path = "/opt/tor-operator".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "run-tor");
            volume_mount.name = "run-tor".to_string();
            volume_mount.mount_path = "/run/tor".into();
            volume_mount.read_only = Some(false);
        }
    }

    for container in &mut containers {
        container.security_context = Some(container_security_context(
            container.security_context.take(),
        ));
    }

    containers
}

fn generate_deployment_init_containers(object: &OnionService, config: &Config) -> Vec<Container> {
    let mut containers = object
        .deployment()
        .init_containers
        .clone()
        .unwrap_or_default();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor-operator");
        container.name = "tor-operator".to_string();
        container.args = Some(vec![
            "internal".into(),
            "binary".into(),
            "copy".into(),
            "/opt/tor-operator/tor-operator".into(),
        ]);
        container.command = Some(vec!["tor-operator".into()]);
        container.image = Some(config.tor_operator_image.uri.clone());
        container.image_pull_policy = Some(config.tor_operator_image.pull_policy.clone());

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "opt-tor-operator");
            volume_mount.name = "opt-tor-operator".to_string();
            volume_mount.mount_path = "/opt/tor-operator".into();
            volume_mount.read_only = Some(false);
        }
    }

    for container in &mut containers {
        container.security_context = Some(container_security_context(
            container.security_context.take(),
        ));
    }

    containers
}

fn generate_deployment_volumes(object: &OnionService, onion_key: &OnionKey) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-secrets");
        volume.name = "etc-secrets".to_string();
        volume.secret = Some(SecretVolumeSource {
            default_mode: Some(0o400),
            items: Some(vec![
                KeyToPath {
                    key: "hostname".into(),
                    mode: Some(0o400),
                    path: "hostname".into(),
                },
                KeyToPath {
                    key: "hs_ed25519_public_key".into(),
                    mode: Some(0o400),
                    path: "hs_ed25519_public_key".into(),
                },
                KeyToPath {
                    key: "hs_ed25519_secret_key".into(),
                    mode: Some(0o400),
                    path: "hs_ed25519_secret_key".into(),
                },
            ]),
            optional: Some(false),
            secret_name: Some(onion_key.secret_name().into()),
        });
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs");
        volume.name = "etc-configs".to_string();
        volume.config_map = Some(ConfigMapVolumeSource {
            default_mode: Some(0o400),
            items: Some({
                let mut items = vec![KeyToPath {
                    key: "torrc".into(),
                    mode: Some(0o400),
                    path: "torrc".into(),
                }];
                if object.onion_balanced() {
                    items.push(KeyToPath {
                        key: "ob_config".into(),
                        mode: Some(0o400),
                        path: "ob_config".into(),
                    });
                }
                items
            }),
            name: object.config_map_name().into(),
            optional: Some(false),
        });
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "opt-tor-operator");
        volume.name = "opt-tor-operator".to_string();
        volume.empty_dir = Some(EmptyDirVolumeSource::default());
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "run-tor");
        volume.name = "run-tor".to_string();
        volume.empty_dir = Some(EmptyDirVolumeSource::default());
    }

    volumes
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::core::v1::{
            Capabilities, ExecAction, Lifecycle, Probe, ResourceRequirements, SecurityContext,
            VolumeMount,
        },
        apimachinery::pkg::api::resource::Quantity,
    };

    use super::*;
    use crate::{
        controllers::onion_service::{
            ImageConfig, OnionServiceSpec, OnionServiceSpecDeployment,
            OnionServiceSpecHiddenServicePort, OnionServiceSpecOnionBalance,
            OnionServiceSpecOnionBalanceOnionKey,
        },
        kubernetes::{DeploymentSettings, Torrc as KubernetesTorrc, TorrcTemplateEngine},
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

    fn tor_operator_init_container(resources: Option<ResourceRequirements>) -> Container {
        Container {
            args: Some(vec![
                "internal".into(),
                "binary".into(),
                "copy".into(),
                "/opt/tor-operator/tor-operator".into(),
            ]),
            command: Some(vec!["tor-operator".into()]),
            image: Some("tor-operator:tag".into()),
            image_pull_policy: Some("tor-operator-pull-policy".into()),
            name: "tor-operator".into(),
            resources,
            security_context: Some(SecurityContext {
                allow_privilege_escalation: Some(false),
                capabilities: Some(Capabilities {
                    drop: Some(vec!["ALL".into()]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            volume_mounts: Some(vec![VolumeMount {
                mount_path: "/opt/tor-operator".into(),
                name: "opt-tor-operator".into(),
                read_only: Some(false),
                ..Default::default()
            }]),
            ..Default::default()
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
    fn generate_deployment_init_containers_customer_tor_operator_returns_merged() {
        // Arrange
        let resources = ResourceRequirements {
            limits: Some(BTreeMap::from([(
                "memory".to_string(),
                Quantity("1Mi".to_string()),
            )])),
            ..Default::default()
        };
        let object = &OnionService {
            spec: OnionServiceSpec {
                deployment: Some(OnionServiceSpecDeployment {
                    settings: DeploymentSettings {
                        init_containers: Some(vec![Container {
                            image: Some("customer:tag".into()),
                            name: "tor-operator".into(),
                            resources: Some(resources.clone()),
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
        let actual = generate_deployment_init_containers(object, &config());

        // Assert
        assert_eq!(actual, vec![tor_operator_init_container(Some(resources))]);
    }

    #[test]
    fn generate_deployment_init_containers_default_returns_tor_operator() {
        // Arrange
        let object = &OnionService::default();

        // Act
        let actual = generate_deployment_init_containers(object, &config());

        // Assert
        assert_eq!(actual, vec![tor_operator_init_container(None)]);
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
