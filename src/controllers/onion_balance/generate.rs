use std::collections::BTreeMap;

use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{
            ConfigMap, ConfigMapVolumeSource, Container, EmptyDirVolumeSource, KeyToPath, PodSpec,
            PodTemplateSpec, SecretVolumeSource, Volume,
        },
    },
    apimachinery::pkg::apis::meta::v1::LabelSelector,
};
use kube::{Resource, core::ObjectMeta};

use super::{controller::Config, crd::OnionBalance};
use crate::{
    Error, Result,
    controllers::onion_key::OnionKey,
    kubernetes::{
        Annotations, Labels, SelectorLabels, container_security_context,
        tor_container_liveness_probe, tor_container_readiness_probe, tor_env, vec_get_or_insert,
    },
    tor::{ConfigYaml, ConfigYamlService, ConfigYamlServiceInstance, Torrc, TorrcTemplateError},
};

pub(super) fn generate_torrc(object: &OnionBalance) -> Result<Torrc, TorrcTemplateError> {
    Torrc::builder()
        .data_dir("${TOR_TMP_DIR}/home/.tor")
        .control_socket("/run/tor/control/socket")
        .cookie_authentication(true)
        .cookie_auth_file("/run/tor/control/cookie")
        .default_socks_port("0")
        .render(object.torrc_template_engine(), object.torrc_template())
}

pub(super) fn generate_config_yaml(object: &OnionBalance) -> ConfigYaml {
    ConfigYaml {
        services: vec![ConfigYamlService {
            instances: object
                .spec
                .onion_services
                .iter()
                .map(|service| ConfigYamlServiceInstance {
                    address: service.onion_key.hostname.clone(),
                    name: service.onion_key.hostname.clone(),
                })
                .collect(),
            key: "${TOR_TMP_DIR}/var/lib/tor/hidden_service/hs_ed25519_secret_key".into(),
        }],
    }
}

pub(super) fn generate_config_map(
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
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
        data: Some(BTreeMap::from([
            ("torrc".into(), torrc.to_string()),
            ("config.yaml".into(), config_yaml.to_string()),
        ])),
        ..Default::default()
    })
}

pub(super) fn generate_deployment(
    object: &OnionBalance,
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

fn generate_deployment_containers(object: &OnionBalance, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment().containers.clone().unwrap_or_default();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "onionbalance");
        container.name = "onionbalance".to_string();
        container.args= Some(vec![
            "-c".into(),
            [
                "mkdir -p -m 700 $TOR_TMP_DIR",
                // hidden_service
                "mkdir -p $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "chmod 700 $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "cp -L /etc/secrets/* $TOR_TMP_DIR/var/lib/tor/hidden_service",
                // config.yaml
                "mkdir -p $TOR_TMP_DIR/usr/local/etc/onionbalance",
                "envsubst < /etc/configs/config.yaml > $TOR_TMP_DIR/usr/local/etc/onionbalance/config.yaml",
                // tor has a consensus
                "/opt/tor-operator/tor-operator internal tor wait enough-dir-info",
                // executable
                "onionbalance -v info -c $TOR_TMP_DIR/usr/local/etc/onionbalance/config.yaml -s /run/tor/control/socket"]
            .join(" && "),
        ]);
        container.command = Some(vec!["/bin/bash".into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        container.image = Some(config.onion_balance_image.uri.clone());
        container.image_pull_policy = Some(config.onion_balance_image.pull_policy.clone());

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-secrets");
            volume_mount.name = "etc-secrets".to_string();
            volume_mount.mount_path = "/etc/secrets".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount =
                vec_get_or_insert(volume_mounts, |f| f.name == "etc-configs-onionbalance");
            volume_mount.name = "etc-configs-onionbalance".to_string();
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
            volume_mount.read_only = Some(true);
        }
    }

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor");
        container.name = "tor".to_string();
        container.args = Some(vec![
            "-c".into(),
            [
                "mkdir -p -m 700 $TOR_TMP_DIR",
                // hidden_service
                "mkdir -p $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "chmod 700 $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "cp -L /etc/secrets/* $TOR_TMP_DIR/var/lib/tor/hidden_service",
                // torrc
                "mkdir -p $TOR_TMP_DIR/usr/local/etc/tor",
                "envsubst < /etc/configs/torrc > $TOR_TMP_DIR/usr/local/etc/tor/torrc",
                // data directory
                "mkdir -p $TOR_TMP_DIR/home/.tor",
                "chmod 700 $TOR_TMP_DIR/home/.tor",
                // control socket
                "mkdir -p /run/tor/control",
                "chmod 700 /run/tor/control",
                // executable
                "tor -f $TOR_TMP_DIR/usr/local/etc/tor/torrc",
            ]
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

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-secrets");
            volume_mount.name = "etc-secrets".to_string();
            volume_mount.mount_path = "/etc/secrets".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-configs-tor");
            volume_mount.name = "etc-configs-tor".to_string();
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

fn generate_deployment_init_containers(object: &OnionBalance, config: &Config) -> Vec<Container> {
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

#[must_use]
pub(super) fn generate_deployment_volumes(
    object: &OnionBalance,
    onion_key: &OnionKey,
) -> Vec<Volume> {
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
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs-onionbalance");
        volume.name = "etc-configs-onionbalance".to_string();
        volume.config_map = Some(ConfigMapVolumeSource {
            default_mode: Some(0o400),
            items: Some(vec![KeyToPath {
                key: "config.yaml".into(),
                mode: Some(0o400),
                path: "config.yaml".into(),
            }]),
            name: object.config_map_name().into(),
            optional: Some(false),
        });
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs-tor");
        volume.name = "etc-configs-tor".to_string();
        volume.config_map = Some(ConfigMapVolumeSource {
            default_mode: Some(0o400),
            items: Some(vec![KeyToPath {
                key: "torrc".into(),
                mode: Some(0o400),
                path: "torrc".into(),
            }]),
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
            Capabilities, ExecAction, Probe, ResourceRequirements, SecurityContext, VolumeMount,
        },
        apimachinery::pkg::api::resource::Quantity,
    };

    use super::*;
    use crate::{
        controllers::onion_balance::{
            ImageConfig, OnionBalanceSpec, OnionBalanceSpecDeployment,
            OnionBalanceSpecOnionService, OnionBalanceSpecOnionServiceOnionKey,
        },
        kubernetes::{DeploymentSettings, Torrc as KubernetesTorrc, TorrcTemplateEngine},
    };

    #[test]
    fn config_default() {
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                onion_services: vec![
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: "hostname1.onion".into(),
                        },
                    },
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: "hostname2.onion".into(),
                        },
                    },
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: "hostname3.onion".into(),
                        },
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };

        let config_yaml = generate_config_yaml(&object);

        assert_eq!(
            r"services:
- instances:
  - address: hostname1.onion
    name: hostname1.onion
  - address: hostname2.onion
    name: hostname2.onion
  - address: hostname3.onion
    name: hostname3.onion
  key: ${TOR_TMP_DIR}/var/lib/tor/hidden_service/hs_ed25519_secret_key
",
            config_yaml.to_string()
        );

        let torrc = generate_torrc(&object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0",
            torrc.to_string()
        );
    }

    #[test]
    fn config_template_prepend() {
        let object = |template_engine| OnionBalance {
            spec: OnionBalanceSpec {
                torrc: Some(KubernetesTorrc {
                    template: Some("MetricsPort ${TOR_METRIC_PORT}".into()),
                    template_engine,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let expected = r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0";

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::default()))
                .unwrap()
                .to_string(),
        );

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::Prepend))
                .unwrap()
                .to_string(),
        );
    }

    #[test]
    fn config_template_placeholder() {
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                torrc: Some(KubernetesTorrc {
                    template: Some(
                        "MetricsPort ${TOR_METRIC_PORT}\n%{generated}\nSafeLogging 1\n".into(),
                    ),
                    template_engine: TorrcTemplateEngine::Placeholder,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(&object).unwrap();

        assert_eq!(
            r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
SafeLogging 1
",
            torrc.to_string()
        );
    }

    fn config() -> Config {
        Config {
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
    fn generate_deployment_containers_customer_readiness_probe_returns_kept() {
        // Arrange
        let probe = Probe {
            exec: Some(ExecAction {
                command: Some(vec!["customer".to_string()]),
            }),
            ..Default::default()
        };
        let object = &OnionBalance {
            spec: OnionBalanceSpec {
                deployment: Some(OnionBalanceSpecDeployment {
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
    fn generate_deployment_containers_default_returns_run_tor_mounts() {
        // Arrange
        let object = &OnionBalance::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let mount = |name: &str| {
            containers
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.volume_mounts.as_ref())
                .and_then(|f| f.iter().find(|f| f.name == "run-tor"))
                .cloned()
        };
        let actual = (mount("onionbalance"), mount("tor"));

        // Assert
        assert_eq!(
            actual,
            (
                Some(VolumeMount {
                    mount_path: "/run/tor".into(),
                    name: "run-tor".into(),
                    read_only: Some(true),
                    ..Default::default()
                }),
                Some(VolumeMount {
                    mount_path: "/run/tor".into(),
                    name: "run-tor".into(),
                    read_only: Some(false),
                    ..Default::default()
                })
            )
        );
    }

    #[test]
    fn generate_deployment_containers_default_returns_tor_check_probes() {
        // Arrange
        let object = &OnionBalance::default();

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
    fn generate_deployment_init_containers_customer_tor_operator_returns_merged() {
        // Arrange
        let resources = ResourceRequirements {
            limits: Some(BTreeMap::from([(
                "memory".to_string(),
                Quantity("1Mi".to_string()),
            )])),
            ..Default::default()
        };
        let object = &OnionBalance {
            spec: OnionBalanceSpec {
                deployment: Some(OnionBalanceSpecDeployment {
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
        let object = &OnionBalance::default();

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
        let object = &OnionBalance {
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
