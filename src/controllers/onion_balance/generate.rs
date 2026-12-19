use std::collections::BTreeMap;

use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{ConfigMap, Container, PodSpec, PodTemplateSpec, Volume},
    },
    apimachinery::pkg::apis::meta::v1::LabelSelector,
};
use kube::{Resource, core::ObjectMeta};

use super::{controller::Config, crd::OnionBalance};
use crate::{
    Error, Result,
    commands::internal::{onionbalance_run, tor_run},
    controllers::onion_key::OnionKey,
    kubernetes::{
        Annotations, Labels, SelectorLabels, config_map_volume, empty_dir_volume,
        pod_layout::{
            CONFIG_YAML_KEY, CONFIGS_MOUNT, CONTROL_SOCKET, COOKIE_AUTH_FILE,
            ONIONBALANCE_CONFIGS_VOLUME, ONIONBALANCE_CONTAINER, ONIONBALANCE_TMP_VOLUME,
            RUN_TOR_MOUNT, RUN_TOR_VOLUME, SECRETS_MOUNT, SECRETS_VOLUME, TMP_DATA_DIR,
            TMP_HIDDEN_SERVICE_DIR, TOR_CONFIGS_VOLUME, TOR_OPERATOR_BINARY, TOR_OPERATOR_MOUNT,
            TOR_OPERATOR_VOLUME, TOR_TMP_SIZE_LIMIT, TOR_TMP_VOLUME, TORRC_KEY, VOLUME_SIZE_LIMIT,
            tmp_path,
        },
        read_only_root_filesystem, secret_volume, secure_containers, tor_container, tor_env,
        tor_operator_init_containers, tor_tmp_dir_mount, vec_get_or_insert, volume_mount,
    },
    tor::{
        ConfigYaml, ConfigYamlService, ConfigYamlServiceInstance, HIDDEN_SERVICE_FILES,
        SECRET_KEY_FILE, Torrc, TorrcTemplateError,
    },
};

pub(super) fn generate_torrc(object: &OnionBalance) -> Result<Torrc, TorrcTemplateError> {
    Torrc::builder()
        .data_dir(&tmp_path(TMP_DATA_DIR))
        .control_socket(CONTROL_SOCKET)
        .cookie_authentication(true)
        .cookie_auth_file(COOKIE_AUTH_FILE)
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
            key: tmp_path(&format!("{TMP_HIDDEN_SERVICE_DIR}/{SECRET_KEY_FILE}")),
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
            (TORRC_KEY.into(), torrc.to_string()),
            (CONFIG_YAML_KEY.into(), config_yaml.to_string()),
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
                    automount_service_account_token: Some(
                        object.deployment().automount_service_account_token(),
                    ),
                    containers: generate_deployment_containers(object, config),
                    image_pull_secrets: object.deployment().image_pull_secrets.clone(),
                    init_containers: Some(tor_operator_init_containers(
                        object.deployment(),
                        &config.tor_operator_image,
                    )),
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
        let container = vec_get_or_insert(&mut containers, |f| f.name == ONIONBALANCE_CONTAINER);
        container.name = ONIONBALANCE_CONTAINER.to_string();
        container.args = Some(onionbalance_run::container_args());
        container.command = Some(vec![TOR_OPERATOR_BINARY.into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        container.image = Some(config.onion_balance_image.uri.clone());
        container.image_pull_policy = Some(config.onion_balance_image.pull_policy.clone());
        volume_mount(container, SECRETS_VOLUME, SECRETS_MOUNT, true);
        volume_mount(container, ONIONBALANCE_CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, true);
        tor_tmp_dir_mount(container, ONIONBALANCE_TMP_VOLUME);
        read_only_root_filesystem(container);
    }

    {
        let container = tor_container(
            &mut containers,
            &config.tor_image,
            tor_run::container_args(Some(SECRETS_MOUNT), None),
        );
        volume_mount(container, SECRETS_VOLUME, SECRETS_MOUNT, true);
        volume_mount(container, TOR_CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, false);
    }

    secure_containers(&mut containers);
    containers
}

#[must_use]
pub(super) fn generate_deployment_volumes(
    object: &OnionBalance,
    onion_key: &OnionKey,
) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();
    secret_volume(
        &mut volumes,
        SECRETS_VOLUME,
        onion_key.secret_name().into(),
        &HIDDEN_SERVICE_FILES,
    );
    config_map_volume(
        &mut volumes,
        ONIONBALANCE_CONFIGS_VOLUME,
        object.config_map_name().into(),
        &[CONFIG_YAML_KEY],
    );
    config_map_volume(
        &mut volumes,
        TOR_CONFIGS_VOLUME,
        object.config_map_name().into(),
        &[TORRC_KEY],
    );
    empty_dir_volume(&mut volumes, TOR_OPERATOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, RUN_TOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, ONIONBALANCE_TMP_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, TOR_TMP_VOLUME, TOR_TMP_SIZE_LIMIT);
    volumes
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::core::v1::{EmptyDirVolumeSource, ExecAction, Probe, VolumeMount},
        apimachinery::pkg::api::resource::Quantity,
    };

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
            DeploymentSettings, ImageConfig, Torrc as KubernetesTorrc, TorrcTemplateEngine,
            assert_pod_consistent, assert_pod_hardened, tor_container_liveness_probe,
            tor_container_readiness_probe,
        },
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
        let config_map = generate_config_map(
            object,
            &Annotations::default(),
            &Labels::default(),
            &generate_torrc(object).unwrap(),
            &generate_config_yaml(object),
        )
        .unwrap();
        let secret = generated_secret(onion_key);

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &Annotations::default(),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        )
        .unwrap();

        // Assert
        assert_pod_consistent(
            actual.spec.and_then(|f| f.template.spec).as_ref().unwrap(),
            &[&config_map],
            &[&secret],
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
            &Annotations::default(),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
            onion_key,
        )
        .unwrap();

        // Assert
        assert_pod_hardened(&actual.spec.unwrap().template.spec.unwrap());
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
                empty_dir: Some(EmptyDirVolumeSource {
                    size_limit: Some(Quantity("64Mi".to_string())),
                    ..Default::default()
                }),
                name: "run-tor".into(),
                ..Default::default()
            })
        );
    }
}
