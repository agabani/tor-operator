use std::collections::BTreeMap;

use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        autoscaling::v2::{
            CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerSpec,
        },
        core::v1::{
            ConfigMap, Container, PodSpec, PodTemplateSpec, Service, ServicePort, ServiceSpec,
            Volume,
        },
    },
    apimachinery::pkg::{apis::meta::v1::LabelSelector, util::intstr::IntOrString},
};
use kube::{Resource, core::ObjectMeta};

use super::{controller::Config, crd::TorProxy};
use crate::{
    Error, Result,
    commands::internal::tor_run,
    kubernetes::{
        Annotations, Labels, Resource as KubernetesResource, SelectorLabels, config_map_volume,
        empty_dir_volume,
        pod_layout::{
            CONFIGS_MOUNT, CONFIGS_VOLUME, CONTROL_SOCKET, COOKIE_AUTH_FILE, RUN_TOR_MOUNT,
            RUN_TOR_VOLUME, TMP_DATA_DIR, TOR_OPERATOR_MOUNT, TOR_OPERATOR_VOLUME,
            TOR_TMP_SIZE_LIMIT, TOR_TMP_VOLUME, TORRC_KEY, VOLUME_SIZE_LIMIT, tmp_path,
        },
        secure_containers, tor_container, tor_operator_init_containers, vec_get_or_insert,
        volume_mount,
    },
    tor::{Torrc, TorrcTemplateError},
};

/// The `tor` container's HTTP CONNECT tunnel port, which a Service's `HTTPTunnel` ports target.
const HTTP_TUNNEL_PORT: i32 = 1080;

/// The name a Service's `HTTPTunnel` ports target [`HTTP_TUNNEL_PORT`] by.
const HTTP_TUNNEL_PORT_NAME: &str = "http-tunnel";

/// The `tor` container's SOCKS port, which a Service's `SOCKS` ports target.
const SOCKS_PORT: i32 = 9050;

/// The name a Service's `SOCKS` ports target [`SOCKS_PORT`] by.
const SOCKS_PORT_NAME: &str = "socks";

pub(super) fn generate_torrc(object: &TorProxy) -> Result<Torrc, TorrcTemplateError> {
    let mut torrc = Torrc::builder()
        .data_dir(&tmp_path(TMP_DATA_DIR))
        .control_socket(CONTROL_SOCKET)
        .cookie_authentication(true)
        .cookie_auth_file(COOKIE_AUTH_FILE);
    if object.service_ports_http_tunnel().next().is_some() {
        torrc = torrc.http_tunnel_port(&format!("0.0.0.0:{HTTP_TUNNEL_PORT}"));
    }
    torrc = if object.service_ports_socks().next().is_none() {
        torrc.default_socks_port("0")
    } else {
        torrc.socks_port(&format!("0.0.0.0:{SOCKS_PORT}"))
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
        data: Some(BTreeMap::from([(TORRC_KEY.into(), torrc.to_string())])),
        ..Default::default()
    })
}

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
        let container = tor_container(
            &mut containers,
            &config.tor_image,
            tor_run::container_args(None, None),
        );

        let ports = container.ports.get_or_insert_with(Default::default);

        {
            let port = vec_get_or_insert(ports, |f| match &f.name {
                Some(name) => name == HTTP_TUNNEL_PORT_NAME,
                None => false,
            });
            port.name = Some(HTTP_TUNNEL_PORT_NAME.to_string());
            port.container_port = HTTP_TUNNEL_PORT;
            port.protocol = Some("TCP".to_string());
        }

        {
            let port = vec_get_or_insert(ports, |f| match &f.name {
                Some(name) => name == SOCKS_PORT_NAME,
                None => false,
            });
            port.name = Some(SOCKS_PORT_NAME.to_string());
            port.container_port = SOCKS_PORT;
            port.protocol = Some("TCP".to_string());
        }

        volume_mount(container, CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, false);
    }

    secure_containers(&mut containers);
    containers
}

fn generate_deployment_volumes(object: &TorProxy) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();
    config_map_volume(
        &mut volumes,
        CONFIGS_VOLUME,
        object.config_map_name().into(),
        &[TORRC_KEY],
    );
    empty_dir_volume(&mut volumes, TOR_OPERATOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, RUN_TOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, TOR_TMP_VOLUME, TOR_TMP_SIZE_LIMIT);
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
            ports: Some(
                object
                    .service_ports_http_tunnel()
                    .map(|service_port| ServicePort {
                        name: Some(service_port.name.clone()),
                        port: service_port.port,
                        protocol: Some("TCP".to_string()),
                        target_port: Some(IntOrString::String(HTTP_TUNNEL_PORT_NAME.to_string())),
                        ..Default::default()
                    })
                    .chain(
                        object
                            .service_ports_socks()
                            .map(|service_port| ServicePort {
                                name: Some(service_port.name.clone()),
                                port: service_port.port,
                                protocol: Some("TCP".to_string()),
                                target_port: Some(IntOrString::String(SOCKS_PORT_NAME.to_string())),
                                ..Default::default()
                            }),
                    )
                    .collect(),
            ),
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
        api::core::v1::{EmptyDirVolumeSource, ExecAction, Probe, VolumeMount},
        apimachinery::pkg::api::resource::Quantity,
    };

    use super::*;
    use crate::{
        controllers::tor_proxy::{
            TorProxyHorizontalPodAutoscaler, TorProxySpec, TorProxySpecDeployment,
            TorProxySpecService, TorProxySpecServicePort, TorProxySpecServicePortProtocol,
        },
        kubernetes::{
            DeploymentSettings, ImageConfig, Torrc as KubernetesTorrc, TorrcTemplateEngine,
            assert_pod_consistent, assert_pod_hardened, tor_container_liveness_probe,
            tor_container_readiness_probe,
        },
    };

    #[test]
    fn config_default() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService::default(),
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
                        protocol: TorProxySpecServicePortProtocol::HttpTunnel,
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
                        protocol: TorProxySpecServicePortProtocol::Socks,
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
                            protocol: TorProxySpecServicePortProtocol::HttpTunnel,
                        },
                        TorProxySpecServicePort {
                            name: "socks".to_string(),
                            port: 9050,
                            protocol: TorProxySpecServicePortProtocol::Socks,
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
                        protocol: TorProxySpecServicePortProtocol::Socks,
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
                        protocol: TorProxySpecServicePortProtocol::Socks,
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
    fn generate_deployment_default_returns_hardened_pod() {
        // Arrange
        let object = &TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                namespace: Some("n".into()),
                uid: Some("u".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &Annotations::default(),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        )
        .unwrap();

        // Assert
        assert_pod_hardened(&actual.spec.unwrap().template.spec.unwrap());
    }

    #[test]
    fn generate_deployment_ports_returns_consistent_pod() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &TorProxy {
            metadata,
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![
                        TorProxySpecServicePort {
                            name: "http-tunnel".into(),
                            port: 8080,
                            protocol: TorProxySpecServicePortProtocol::HttpTunnel,
                        },
                        TorProxySpecServicePort {
                            name: "socks".into(),
                            port: 1050,
                            protocol: TorProxySpecServicePortProtocol::Socks,
                        },
                    ],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };
        let config_map = generate_config_map(
            object,
            &Annotations::default(),
            &Labels::default(),
            &generate_torrc(object).unwrap(),
        )
        .unwrap();

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &Annotations::default(),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        )
        .unwrap();

        // Assert
        assert_pod_consistent(
            actual.spec.and_then(|f| f.template.spec).as_ref().unwrap(),
            &[&config_map],
            &[],
        );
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
                empty_dir: Some(EmptyDirVolumeSource {
                    size_limit: Some(Quantity("64Mi".to_string())),
                    ..Default::default()
                }),
                name: "run-tor".into(),
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_horizontal_pod_autoscaler_spec_returns_it_scaling_the_tor_proxy() {
        // Arrange
        let object = TorProxy {
            metadata: ObjectMeta {
                name: Some("proxy".into()),
                namespace: Some("shop".into()),
                uid: Some("u".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                horizontal_pod_autoscaler: Some(TorProxyHorizontalPodAutoscaler {
                    max_replicas: 5,
                    min_replicas: Some(2),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_horizontal_pod_autoscaler(
            &object,
            &Annotations::default(),
            &Labels::default(),
        )
        .unwrap()
        .unwrap();

        // Assert
        assert_eq!(
            actual.spec,
            Some(HorizontalPodAutoscalerSpec {
                max_replicas: 5,
                min_replicas: Some(2),
                scale_target_ref: CrossVersionObjectReference {
                    api_version: Some("tor.agabani.co.uk/v1".into()),
                    kind: "TorProxy".into(),
                    name: "proxy".into(),
                },
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_service_ports_returns_tor_listeners() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            namespace: Some("n".into()),
            uid: Some("u".into()),
            ..Default::default()
        };
        let object = &TorProxy {
            metadata,
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![
                        TorProxySpecServicePort {
                            name: "http-tunnel".into(),
                            port: 8080,
                            protocol: TorProxySpecServicePortProtocol::HttpTunnel,
                        },
                        TorProxySpecServicePort {
                            name: "socks".into(),
                            port: 1050,
                            protocol: TorProxySpecServicePortProtocol::Socks,
                        },
                    ],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };
        let deployment = generate_deployment(
            object,
            &config(),
            &Annotations::default(),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        )
        .unwrap();
        let tor = deployment
            .spec
            .and_then(|f| f.template.spec)
            .and_then(|f| f.containers.into_iter().find(|f| f.name == "tor"))
            .unwrap();
        let torrc = generate_torrc(object).unwrap().to_string();

        // Act
        let actual = generate_service(
            object,
            &Annotations::default(),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        )
        .unwrap()
        .spec
        .and_then(|f| f.ports)
        .unwrap()
        .into_iter()
        .map(|service_port| {
            let Some(IntOrString::String(target_port)) = service_port.target_port else {
                panic!(
                    "{} targets a port number, not a named port",
                    service_port.port
                );
            };
            let container_port = tor
                .ports
                .iter()
                .flatten()
                .find(|f| f.name.as_ref() == Some(&target_port))
                .map_or_else(
                    || panic!("tor has no port named {target_port}"),
                    |f| f.container_port,
                );
            torrc
                .lines()
                .find(|line| line.ends_with(&format!(":{container_port}")))
                .unwrap_or_else(|| panic!("torrc doesn't listen on {container_port}"))
                .to_string()
        })
        .collect::<Vec<_>>();

        // Assert
        assert_eq!(
            actual,
            vec!["HTTPTunnelPort 0.0.0.0:1080", "SocksPort 0.0.0.0:9050"]
        );
    }
}
