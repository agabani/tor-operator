use std::{collections::BTreeMap, net::SocketAddr};

use k8s_openapi::{
    ByteString,
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        autoscaling::v2::HorizontalPodAutoscaler,
        core::v1::{
            Container, PodSpec, PodTemplateSpec, Secret, Service, ServicePort, ServiceSpec, Volume,
        },
    },
    apimachinery::pkg::{apis::meta::v1::LabelSelector, util::intstr::IntOrString},
};
use kube::core::ObjectMeta;

use super::{controller::Config, crd::TorProxy};
use crate::{
    Result,
    commands::internal::tor_check::TorCheckArgsCondition,
    commands::internal::tor_run,
    kubernetes::{
        ConfigHash, Labels, SelectorLabels, drain, drain_grace_period_seconds, empty_dir_volume,
        pod::layout::{
            CONFIGS_MOUNT, CONFIGS_VOLUME, CONTROL_SOCKET, COOKIE_AUTH_FILE, METRICS_ADDRESS,
            RUN_TOR_MOUNT, RUN_TOR_VOLUME, TMP_DATA_DIR, TOR_OPERATOR_MOUNT, TOR_OPERATOR_VOLUME,
            TOR_TMP_SIZE_LIMIT, TOR_TMP_VOLUME, TORRC_KEY, VOLUME_SIZE_LIMIT, tmp_path,
        },
        secret_volume, secure_containers, tor_container, tor_metrics_container, vec_get_or_insert,
        volume_mount,
    },
    tor::{Torrc, TorrcTemplateError},
};

/// How long the `tor` container keeps serving after its pod is told to stop.
const DRAIN_SECONDS: i64 = 30;

/// The `tor` container's HTTP CONNECT tunnel port, which a Service's `HTTPTunnel` ports target.
const HTTP_TUNNEL_PORT: u16 = 1080;

/// The name a Service's `HTTPTunnel` ports target [`HTTP_TUNNEL_PORT`] by.
const HTTP_TUNNEL_PORT_NAME: &str = "http-tunnel";

/// The `tor` container's SOCKS port, which a Service's `SOCKS` ports target.
const SOCKS_PORT: u16 = 9050;

/// The name a Service's `SOCKS` ports target [`SOCKS_PORT`] by.
const SOCKS_PORT_NAME: &str = "socks";

/// tor's configuration, which opens the Service's ports on every IP version of the pods. The
/// Service decides which of them clients reach.
pub(super) fn generate_torrc(
    object: &TorProxy,
    config: &Config,
) -> Result<Torrc, TorrcTemplateError> {
    let mut torrc = Torrc::builder()
        .default_client_use_ipv4(&config.pod_network_ip_families)
        .data_dir(&tmp_path(TMP_DATA_DIR))
        .control_socket(CONTROL_SOCKET)
        .cookie_authentication(true)
        .cookie_auth_file(COOKIE_AUTH_FILE)
        .default_dormant_timeout_disabled();
    for ip in config
        .pod_network_ip_families
        .iter()
        .map(|family| family.unspecified())
    {
        if object.service_ports_http_tunnel().next().is_some() {
            torrc = torrc.http_tunnel_port(SocketAddr::new(ip, HTTP_TUNNEL_PORT));
        }
        if object.service_ports_socks().next().is_some() {
            torrc = torrc.socks_port(SocketAddr::new(ip, SOCKS_PORT));
        }
    }
    if object.service_ports_socks().next().is_none() {
        torrc = torrc.default_socks_port("0");
    }
    if object.metrics_enabled() {
        torrc = torrc.default_metrics_port(METRICS_ADDRESS);
    }
    torrc.render(object.torrc_template_engine(), object.torrc_template())
}

pub(super) fn generate_deployment(
    object: &TorProxy,
    config: &Config,
    config_hash: &ConfigHash,
    labels: &Labels,
    selector_labels: &SelectorLabels,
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
            replicas: Some(object.deployment_replicas()),
            selector: LabelSelector {
                match_labels: Some(selector_labels.into()),
                ..Default::default()
            },
            template: PodTemplateSpec {
                metadata: Some(object.deployment().pod_metadata(labels, config_hash)),
                spec: Some(PodSpec {
                    termination_grace_period_seconds: Some(
                        object
                            .deployment()
                            .termination_grace_period_seconds
                            .unwrap_or_else(|| drain_grace_period_seconds(DRAIN_SECONDS)),
                    ),
                    ..object.deployment().pod_spec(
                        generate_deployment_containers(object, config),
                        &config.tor_operator_image,
                        generate_deployment_volumes(object),
                    )
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn generate_deployment_containers(object: &TorProxy, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment().containers.clone().unwrap_or_default();

    {
        let container = tor_container(
            &mut containers,
            &config.tor_image,
            tor_run::container_args(None, None),
            TorCheckArgsCondition::ControlPortResponsive,
            TorCheckArgsCondition::BootstrappedOrIdle,
        );

        let ports = container.ports.get_or_insert_with(Default::default);

        {
            let port =
                vec_get_or_insert(ports, |f| f.name.as_deref() == Some(HTTP_TUNNEL_PORT_NAME));
            port.name = Some(HTTP_TUNNEL_PORT_NAME.to_string());
            port.container_port = HTTP_TUNNEL_PORT.into();
            port.protocol = Some("TCP".to_string());
        }

        {
            let port = vec_get_or_insert(ports, |f| f.name.as_deref() == Some(SOCKS_PORT_NAME));
            port.name = Some(SOCKS_PORT_NAME.to_string());
            port.container_port = SOCKS_PORT.into();
            port.protocol = Some("TCP".to_string());
        }

        drain(container, DRAIN_SECONDS);

        volume_mount(container, CONFIGS_VOLUME, CONFIGS_MOUNT, true);
        volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, true);
        volume_mount(container, RUN_TOR_VOLUME, RUN_TOR_MOUNT, false);
    }

    // Tor's metrics last while it drains.
    if let Some(container) = tor_metrics_container(
        &mut containers,
        &config.tor_operator_image,
        object,
        object.metrics_enabled(),
    ) {
        drain(container, DRAIN_SECONDS);
    }

    secure_containers(&mut containers);
    containers
}

fn generate_deployment_volumes(object: &TorProxy) -> Vec<Volume> {
    let mut volumes = object.deployment().volumes.clone().unwrap_or_default();
    secret_volume(
        &mut volumes,
        CONFIGS_VOLUME,
        object.secret_name().into(),
        &[TORRC_KEY],
    );
    empty_dir_volume(&mut volumes, TOR_OPERATOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, RUN_TOR_VOLUME, VOLUME_SIZE_LIMIT);
    empty_dir_volume(&mut volumes, TOR_TMP_VOLUME, TOR_TMP_SIZE_LIMIT);
    volumes
}

pub(super) fn generate_horizontal_pod_autoscaler(
    object: &TorProxy,
    labels: &Labels,
) -> Option<HorizontalPodAutoscaler> {
    let autoscaler = object.spec.horizontal_pod_autoscaler.as_ref()?;
    let settings = &autoscaler.settings;

    Some(HorizontalPodAutoscaler {
        metadata: ObjectMeta {
            name: Some(object.horizontal_pod_autoscaler_name().into()),
            annotations: settings.annotations.clone(),
            labels: Some(labels.merged_with(settings.labels.as_ref())),
            ..Default::default()
        },
        spec: Some(settings.spec(object, autoscaler.max_replicas)),
        ..Default::default()
    })
}

pub(super) fn generate_secret(object: &TorProxy, labels: &Labels, torrc: &Torrc) -> Secret {
    Secret {
        metadata: ObjectMeta {
            name: Some(object.secret_name().into()),
            annotations: object.secret().annotations.clone(),
            labels: Some(labels.merged_with(object.secret().labels.as_ref())),
            ..Default::default()
        },
        data: Some(BTreeMap::from([(
            TORRC_KEY.into(),
            ByteString(torrc.to_string().into()),
        )])),
        ..Default::default()
    }
}

pub(super) fn generate_service(
    object: &TorProxy,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Service {
    Service {
        metadata: ObjectMeta {
            name: Some(object.service_name().into()),
            annotations: object.service_annotations().cloned(),
            labels: Some(labels.merged_with(object.service_labels())),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            ip_families: object
                .spec
                .service
                .ip_families
                .as_ref()
                .map(|families| families.iter().copied().map(Into::into).collect()),
            ip_family_policy: object.spec.service.ip_family_policy.map(Into::into),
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
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::{
        autoscaling::v2::{CrossVersionObjectReference, HorizontalPodAutoscalerSpec},
        core::v1::SleepAction,
    };

    use super::*;
    use crate::{
        controllers::tor_proxy::{
            TorProxySpec, TorProxySpecDeployment, TorProxySpecHorizontalPodAutoscaler,
            TorProxySpecService, TorProxySpecServicePort, TorProxySpecServicePortProtocol,
        },
        kubernetes::{
            DeploymentSettings, HorizontalPodAutoscalerSettings, ImageConfig, IpFamily,
            IpFamilyPolicy, MetricsSettings, TorrcSettings, TorrcTemplateEngine,
            assert_pod_consistent, assert_pod_hardened,
        },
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

    #[test]
    fn generate_deployment_containers_metrics_returns_tor_metrics() {
        // Arrange
        let object = TorProxy {
            spec: TorProxySpec {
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
    fn generate_deployment_containers_metrics_returns_tor_metrics_drained_with_tor() {
        // Arrange
        let object = TorProxy {
            spec: TorProxySpec {
                metrics: Some(MetricsSettings { enabled: true }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment_containers(&object, &config());

        // Assert
        let pre_stop = actual[1].lifecycle.as_ref().unwrap().pre_stop.as_ref();
        assert_eq!(pre_stop.unwrap().sleep, Some(SleepAction { seconds: 30 }));
    }

    #[test]
    fn generate_deployment_containers_returns_alive_while_control_port_responsive() {
        // Arrange
        let object = TorProxy::default();

        // Act
        let containers = generate_deployment_containers(&object, &config());
        let tor = containers.iter().find(|f| f.name == "tor").unwrap();
        let actual = tor.liveness_probe.as_ref().unwrap().exec.as_ref();

        // Assert
        assert_eq!(
            actual.unwrap().command.as_ref().unwrap().last().unwrap(),
            "control-port-responsive"
        );
    }

    #[test]
    fn generate_deployment_containers_returns_drain() {
        // Arrange
        let object = TorProxy::default();

        // Act
        let actual = generate_deployment_containers(&object, &config());

        // Assert
        let pre_stop = actual[0].lifecycle.as_ref().unwrap().pre_stop.as_ref();
        assert_eq!(pre_stop.unwrap().sleep, Some(SleepAction { seconds: 30 }));
    }

    #[test]
    fn generate_deployment_containers_returns_ready_while_bootstrapped_or_idle() {
        // Arrange
        let object = TorProxy::default();

        // Act
        let actual = generate_deployment_containers(&object, &config());

        // Assert
        let command = actual[0].readiness_probe.as_ref().unwrap().exec.as_ref();
        assert_eq!(
            command.unwrap().command.as_ref().unwrap().last().unwrap(),
            "bootstrapped-or-idle"
        );
    }

    #[test]
    fn generate_deployment_customer_settings_returns_them_in_the_pod() {
        // Arrange
        let object = &TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                namespace: Some("n".into()),
                uid: Some("u".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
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

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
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
    fn generate_deployment_customer_termination_grace_period_returns_it() {
        // Arrange
        let object = &TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                namespace: Some("n".into()),
                uid: Some("u".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
                    settings: DeploymentSettings {
                        termination_grace_period_seconds: Some(5),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

        // Assert
        let pod = actual.spec.unwrap().template.spec.unwrap();
        assert_eq!(pod.termination_grace_period_seconds, Some(5));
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
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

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
        let config_secret = generate_secret(
            object,
            &Labels::default(),
            &generate_torrc(object, &config()).unwrap(),
        );

        // Act
        let actual = generate_deployment(
            object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

        // Assert
        assert_pod_consistent(
            actual.spec.and_then(|f| f.template.spec).as_ref().unwrap(),
            &[&config_secret],
        );
    }

    #[test]
    fn generate_deployment_replicas_returns_them() {
        // Arrange
        let object = TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                namespace: Some("n".into()),
                uid: Some("u".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
                    replicas: 5,
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment(
            &object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

        // Assert
        assert_eq!(actual.spec.unwrap().replicas, Some(5));
    }

    #[test]
    fn generate_deployment_returns_time_to_drain_and_stop() {
        // Arrange
        let object = TorProxy {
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
            &object,
            &config(),
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

        // Assert
        let pod = actual.spec.unwrap().template.spec.unwrap();
        assert_eq!(pod.termination_grace_period_seconds, Some(60));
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
                horizontal_pod_autoscaler: Some(TorProxySpecHorizontalPodAutoscaler {
                    max_replicas: 5,
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_horizontal_pod_autoscaler(&object, &Labels::default()).unwrap();

        // Assert
        assert_eq!(
            actual.spec,
            Some(HorizontalPodAutoscalerSpec {
                max_replicas: 5,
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
    fn generate_horizontal_pod_autoscaler_user_metadata_returns_it() {
        // Arrange
        let user = BTreeMap::from([("team".to_string(), "shop".to_string())]);
        let autoscaler = TorProxySpecHorizontalPodAutoscaler {
            settings: HorizontalPodAutoscalerSettings {
                annotations: Some(user.clone()),
                labels: Some(user.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                name: Some("proxy".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                horizontal_pod_autoscaler: Some(autoscaler),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_horizontal_pod_autoscaler(&object, &Labels::default())
            .unwrap()
            .metadata;

        // Assert
        assert_eq!(actual.annotations, Some(user));
        assert_eq!(actual.labels.unwrap()["team"], "shop");
    }

    #[test]
    fn generate_service_ip_families_returns_them() {
        // Arrange
        let object = TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ip_families: Some(vec![IpFamily::Ipv6, IpFamily::Ipv4]),
                    ip_family_policy: Some(IpFamilyPolicy::RequireDual),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_service(
            &object,
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

        // Assert
        let spec = actual.spec.unwrap();
        assert_eq!(
            (spec.ip_families, spec.ip_family_policy),
            (
                Some(vec!["IPv6".into(), "IPv4".into()]),
                Some("RequireDualStack".into())
            )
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
            &ConfigHash::new(None, None),
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );
        let tor = deployment
            .spec
            .and_then(|f| f.template.spec)
            .and_then(|f| f.containers.into_iter().find(|f| f.name == "tor"))
            .unwrap();
        let torrc = generate_torrc(object, &config()).unwrap().to_string();

        // Act
        let actual = generate_service(
            object,
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        )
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

    #[test]
    fn generate_service_returns_cluster_ip() {
        // Act
        let actual = generate_service(
            &TorProxy {
                metadata: ObjectMeta {
                    name: Some("a".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            &Labels::default(),
            &SelectorLabels::from(BTreeMap::new()),
        );

        // Assert
        assert_eq!(actual.spec.unwrap().type_.as_deref(), Some("ClusterIP"));
    }

    #[test]
    fn generate_torrc_http_tunnel_port_returns_http_tunnel_only() {
        // Arrange
        let object = TorProxy {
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

        // Act
        let actual = generate_torrc(&object, &config()).unwrap().to_string();

        // Assert
        assert_eq!(
            actual,
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
DormantTimeoutEnabled 0
HTTPTunnelPort 0.0.0.0:1080
SocksPort 0"
        );
    }

    #[test]
    fn generate_torrc_metrics_returns_metrics_port() {
        // Arrange
        let object = TorProxy {
            spec: TorProxySpec {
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
DormantTimeoutEnabled 0
SocksPort 0
MetricsPort 127.0.0.1:9035
MetricsPortPolicy accept 127.0.0.1"
        );
    }

    #[test]
    fn generate_torrc_placeholder_template_returns_rendered() {
        // Arrange
        let object = TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: TorProxySpecServicePortProtocol::Socks,
                    }],
                    ..Default::default()
                },
                torrc: Some(TorrcSettings {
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
DormantTimeoutEnabled 0
SocksPort 0.0.0.0:9050
SocksPolicy accept *
"
        );
    }

    #[test]
    fn generate_torrc_pod_network_ip_families_returns_listeners_of_each() {
        // Arrange
        let config = Config {
            pod_network_ip_families: vec![IpFamily::Ipv4, IpFamily::Ipv6],
            ..config()
        };
        let object = TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".into(),
                        port: 9050,
                        protocol: TorProxySpecServicePortProtocol::Socks,
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_torrc(&object, &config).unwrap().to_string();

        // Assert
        assert_eq!(
            actual
                .lines()
                .filter(|line| line.starts_with("SocksPort"))
                .collect::<Vec<_>>(),
            ["SocksPort 0.0.0.0:9050", "SocksPort [::]:9050"]
        );
    }

    #[test]
    fn generate_torrc_pods_without_ipv4_returns_no_ipv4_connections() {
        // Arrange
        let config = Config {
            pod_network_ip_families: vec![IpFamily::Ipv6],
            ..config()
        };
        let object = TorProxy::default();

        // Act
        let actual = generate_torrc(&object, &config).unwrap().to_string();

        // Assert
        assert!(actual.lines().any(|line| line == "ClientUseIPv4 0"));
    }

    #[test]
    fn generate_torrc_socks_port_returns_socks_only() {
        // Arrange
        let object = TorProxy {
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

        // Act
        let actual = generate_torrc(&object, &config()).unwrap().to_string();

        // Assert
        assert_eq!(
            actual,
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
DormantTimeoutEnabled 0
SocksPort 0.0.0.0:9050"
        );
    }
}
