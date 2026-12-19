use std::collections::BTreeMap;

use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        autoscaling::v2::{
            CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerSpec,
        },
        core::v1::{
            ConfigMap, ConfigMapVolumeSource, Container, EmptyDirVolumeSource, KeyToPath, PodSpec,
            PodTemplateSpec, Service, ServicePort, ServiceSpec, Volume,
        },
    },
    apimachinery::pkg::{apis::meta::v1::LabelSelector, util::intstr::IntOrString},
};
use kube::{Resource, core::ObjectMeta};

use super::{controller::Config, crd::TorProxy};
use crate::{
    Error, Result,
    kubernetes::{
        Annotations, Labels, Resource as KubernetesResource, SelectorLabels,
        container_security_context, tor_container_liveness_probe, tor_container_readiness_probe,
        tor_env, vec_get_or_insert,
    },
    tor::{Torrc, TorrcTemplateError},
};

pub(super) fn generate_torrc(object: &TorProxy) -> Result<Torrc, TorrcTemplateError> {
    let mut torrc = Torrc::builder()
        .data_dir("${TOR_TMP_DIR}/home/.tor")
        .control_socket("/run/tor/control/socket")
        .cookie_authentication(true)
        .cookie_auth_file("/run/tor/control/cookie");
    if !object.service_ports_http_tunnel().is_empty() {
        torrc = torrc.http_tunnel_port("0.0.0.0:1080");
    }
    torrc = if object.service_ports_socks().is_empty() {
        torrc.default_socks_port("0")
    } else {
        torrc.socks_port("0.0.0.0:9050")
    };
    torrc.render(object.torrc_template_engine(), object.torrc_template())
}

pub(super) fn generate_config_map(
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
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
        data: Some(BTreeMap::from([("torrc".into(), torrc.to_string())])),
        ..Default::default()
    })
}

#[allow(clippy::too_many_lines)]
pub(super) fn generate_deployment(
    object: &TorProxy,
    config: &Config,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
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
            replicas: Some(object.deployment_replicas()),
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
                    volumes: Some(generate_deployment_volumes(object)),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn generate_deployment_containers(object: &TorProxy, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment().containers.clone().unwrap_or_default();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor");
        container.name = "tor".to_string();
        container.args = Some(vec![
            "-c".into(),
            [
                "mkdir -p -m 700 $TOR_TMP_DIR",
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

        let ports = container.ports.get_or_insert_with(Default::default);

        {
            let port = vec_get_or_insert(ports, |f| match &f.name {
                Some(name) => name == "http-tunnel",
                None => false,
            });
            port.name = Some("http-tunnel".to_string());
            port.container_port = 1080;
            port.protocol = Some("TCP".to_string());
        }

        {
            let port = vec_get_or_insert(ports, |f| match &f.name {
                Some(name) => name == "socks",
                None => false,
            });
            port.name = Some("socks".to_string());
            port.container_port = 9050;
            port.protocol = Some("TCP".to_string());
        }

        container.readiness_probe = Some(tor_container_readiness_probe(
            container.readiness_probe.take(),
        ));

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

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

fn generate_deployment_init_containers(object: &TorProxy, config: &Config) -> Vec<Container> {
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

fn generate_deployment_volumes(object: &TorProxy) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs");
        volume.name = "etc-configs".to_string();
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

pub(super) fn generate_horizontal_pod_autoscaler(
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<Option<HorizontalPodAutoscaler>> {
    let Some(horizontal_pod_autoscaler) = object.spec.horizontal_pod_autoscaler.as_ref() else {
        return Ok(None);
    };
    Ok(Some(HorizontalPodAutoscaler {
        metadata: ObjectMeta {
            name: Some(object.horizontal_pod_autoscaler_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.horizontal_pod_autoscaler_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.horizontal_pod_autoscaler_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: Some(HorizontalPodAutoscalerSpec {
            behavior: horizontal_pod_autoscaler.behavior.clone(),
            max_replicas: horizontal_pod_autoscaler.max_replicas,
            metrics: horizontal_pod_autoscaler.metrics.clone(),
            min_replicas: horizontal_pod_autoscaler.min_replicas,
            scale_target_ref: CrossVersionObjectReference {
                api_version: Some(TorProxy::api_version(&()).into()),
                kind: TorProxy::kind(&()).into(),
                name: object.try_name()?.into(),
            },
        }),
        ..Default::default()
    }))
}

pub(super) fn generate_service(
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<Service> {
    Ok(Service {
        metadata: ObjectMeta {
            name: Some(object.service_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.service_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.service_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            ports: Some({
                let mut vec = Vec::new();
                vec.append(
                    &mut object
                        .service_ports_http_tunnel()
                        .into_iter()
                        .map(|service_port| ServicePort {
                            name: Some(service_port.name.clone()),
                            port: service_port.port,
                            protocol: Some("TCP".to_string()),
                            target_port: Some(IntOrString::String("http-tunnel".to_string())),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>(),
                );
                vec.append(
                    &mut object
                        .service_ports_socks()
                        .into_iter()
                        .map(|service_port| ServicePort {
                            name: Some(service_port.name.clone()),
                            port: service_port.port,
                            protocol: Some("TCP".to_string()),
                            target_port: Some(IntOrString::String("socks".to_string())),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>(),
                );
                vec
            }),
            selector: Some(selector_labels.into()),
            type_: Some("ClusterIP".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    })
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
        controllers::tor_proxy::{
            ImageConfig, TorProxySpec, TorProxySpecDeployment, TorProxySpecService,
            TorProxySpecServicePort,
        },
        kubernetes::{DeploymentSettings, Torrc as KubernetesTorrc, TorrcTemplateEngine},
    };

    #[test]
    fn config_default() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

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
    fn config_http_tunnel() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "http-tunnel".to_string(),
                        port: 1080,
                        protocol: "HTTP_TUNNEL".to_string(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
HTTPTunnelPort 0.0.0.0:1080
SocksPort 0",
            torrc.to_string()
        );
    }

    #[test]
    fn config_socks() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: "SOCKS".to_string(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0.0.0.0:9050",
            torrc.to_string()
        );
    }

    #[test]
    fn config_http_tunnel_socks() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![
                        TorProxySpecServicePort {
                            name: "http-tunnel".to_string(),
                            port: 1080,
                            protocol: "HTTP_TUNNEL".to_string(),
                        },
                        TorProxySpecServicePort {
                            name: "socks".to_string(),
                            port: 9050,
                            protocol: "SOCKS".to_string(),
                        },
                    ],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
HTTPTunnelPort 0.0.0.0:1080
SocksPort 0.0.0.0:9050",
            torrc.to_string()
        );
    }

    #[test]
    fn config_template_prepend() {
        let object = |template_engine| TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: "SOCKS".to_string(),
                    }],
                    ..Default::default()
                },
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
SocksPort 0.0.0.0:9050";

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
    fn config_template_placeholder() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: "SOCKS".to_string(),
                    }],
                    ..Default::default()
                },
                torrc: Some(KubernetesTorrc {
                    template: Some(
                        "MetricsPort ${TOR_METRIC_PORT}\n%{generated}\nSocksPolicy accept *\n"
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
SocksPort 0.0.0.0:9050
SocksPolicy accept *
",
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
    fn generate_deployment_containers_customer_readiness_probe_returns_kept() {
        // Arrange
        let probe = Probe {
            exec: Some(ExecAction {
                command: Some(vec!["customer".to_string()]),
            }),
            ..Default::default()
        };
        let object = &TorProxy {
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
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
    fn generate_deployment_containers_default_returns_run_tor_mount() {
        // Arrange
        let object = &TorProxy::default();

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
        let object = &TorProxy::default();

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
        let object = &TorProxy {
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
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
        let object = &TorProxy::default();

        // Act
        let actual = generate_deployment_init_containers(object, &config());

        // Assert
        assert_eq!(actual, vec![tor_operator_init_container(None)]);
    }

    #[test]
    fn generate_deployment_volumes_default_returns_run_tor() {
        // Arrange
        let object = &TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let volumes = generate_deployment_volumes(object);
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
