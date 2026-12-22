use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use kube::core::ObjectMeta;

use super::crd::TorIngress;
use crate::{
    Error, Result,
    controllers::{
        onion_balance::{
            OnionBalance, OnionBalanceSpec, OnionBalanceSpecDeployment, OnionBalanceSpecOnionKey,
            OnionBalanceSpecOnionService, OnionBalanceSpecOnionServiceOnionKey,
            OnionBalanceSpecSecret,
        },
        onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret},
        onion_service::{
            OnionService, OnionServiceSpec, OnionServiceSpecDeployment,
            OnionServiceSpecHiddenServicePort, OnionServiceSpecOnionBalance,
            OnionServiceSpecOnionBalanceOnionKey, OnionServiceSpecOnionKey, OnionServiceSpecSecret,
        },
    },
    kubernetes::{DeploymentSettings, Labels, SecretSettings},
};

pub(super) fn generate_onion_balance(
    object: &TorIngress,
    labels: &Labels,
    onion_service_onion_keys: &[&OnionKey],
) -> Result<OnionBalance> {
    Ok(OnionBalance {
        metadata: ObjectMeta {
            name: Some(object.onion_balance_name().into()),
            annotations: object.onion_balance_annotations().cloned(),
            labels: Some(labels.merged_with(object.onion_balance_labels())),
            ..Default::default()
        },
        spec: OnionBalanceSpec {
            deployment: Some(OnionBalanceSpecDeployment {
                name: Some(object.onion_balance_deployment_name().into()),
                settings: DeploymentSettings {
                    annotations: object.onion_balance_deployment().annotations.clone(),
                    labels: Some(
                        labels.merged_with(object.onion_balance_deployment().labels.as_ref()),
                    ),
                    pod_labels: Some(
                        labels.merged_with(object.onion_balance_deployment().pod_labels.as_ref()),
                    ),
                    security_context: Some(
                        object.onion_balance_deployment().pod_security_context(),
                    ),
                    ..object.onion_balance_deployment().clone()
                },
            }),
            onion_key: OnionBalanceSpecOnionKey {
                name: object.onion_balance_onion_key_name().into(),
            },
            onion_services: onion_service_onion_keys
                .iter()
                .map(|onion_key| {
                    let hostname = onion_key
                        .hostname()
                        .ok_or(Error::MissingObjectKey(".status.hostname"))?
                        .clone();
                    Ok(OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey { hostname },
                    })
                })
                .collect::<Result<_>>()?,
            secret: Some(OnionBalanceSpecSecret {
                name: object.onion_balance_secret_name(),
                settings: SecretSettings {
                    annotations: object.onion_balance_secret().annotations.clone(),
                    labels: Some(labels.merged_with(object.onion_balance_secret().labels.as_ref())),
                },
            }),
            metrics: object.onion_balance_metrics().cloned(),
            torrc: object.onion_balance_torrc().cloned(),
        },
        status: None,
    })
}

pub(super) fn generate_onion_service_onion_key(
    object: &TorIngress,
    labels: &Labels,
    instance: i32,
) -> OnionKey {
    OnionKey {
        metadata: ObjectMeta {
            name: Some(object.onion_service_onion_key_name(instance).into()),
            annotations: object.onion_service_onion_key_annotations().cloned(),
            labels: Some(labels.merged_with(object.onion_service_onion_key_labels())),
            ..Default::default()
        },
        spec: OnionKeySpec {
            auto_generate: true,
            secret: OnionKeySpecSecret {
                annotations: object.onion_service_onion_key_secret_annotations().cloned(),
                labels: Some(labels.merged_with(object.onion_service_onion_key_secret_labels())),
                name: object.onion_service_onion_key_secret_name(instance),
            },
        },
        status: None,
    }
}

pub(super) fn generate_onion_service(
    object: &TorIngress,
    labels: &Labels,
    onion_balance_onion_key: &OnionKey,
    instance: i32,
) -> Result<OnionService> {
    Ok(OnionService {
        metadata: ObjectMeta {
            name: Some(object.onion_service_name(instance).into()),
            annotations: object.onion_service_annotations().cloned(),
            labels: Some(labels.merged_with(object.onion_service_labels())),
            ..Default::default()
        },
        spec: OnionServiceSpec {
            deployment: Some(OnionServiceSpecDeployment {
                name: Some(object.onion_service_deployment_name(instance)),
                settings: DeploymentSettings {
                    annotations: object.onion_service_deployment().annotations.clone(),
                    labels: Some(
                        labels.merged_with(object.onion_service_deployment().labels.as_ref()),
                    ),
                    pod_labels: Some(
                        labels.merged_with(object.onion_service_deployment().pod_labels.as_ref()),
                    ),
                    security_context: Some(
                        object.onion_service_deployment().pod_security_context(),
                    ),
                    ..object.onion_service_deployment().clone()
                },
            }),
            onion_balance: Some(OnionServiceSpecOnionBalance {
                onion_key: OnionServiceSpecOnionBalanceOnionKey {
                    hostname: onion_balance_onion_key
                        .hostname()
                        .ok_or(Error::MissingObjectKey(".status.hostname"))?
                        .clone(),
                },
            }),
            onion_key: OnionServiceSpecOnionKey {
                name: object.onion_service_onion_key_name(instance),
            },
            ports: object
                .spec
                .onion_service
                .ports
                .iter()
                .map(|f| OnionServiceSpecHiddenServicePort {
                    target: f.target.clone(),
                    virtport: f.virtport,
                })
                .collect(),
            secret: Some(OnionServiceSpecSecret {
                name: object.onion_service_secret_name(instance),
                settings: SecretSettings {
                    annotations: object.onion_service_secret().annotations.clone(),
                    labels: Some(labels.merged_with(object.onion_service_secret().labels.as_ref())),
                },
            }),
            metrics: object.onion_service_metrics().cloned(),
            torrc: object.onion_service_torrc().cloned(),
        },
        status: None,
    })
}

pub(super) fn generate_horizontal_pod_autoscaler(
    object: &TorIngress,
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use k8s_openapi::api::autoscaling::v2::CrossVersionObjectReference;

    use super::*;
    use crate::{
        controllers::{
            onion_key::OnionKeyStatus,
            tor_ingress::crd::{
                TorIngressSpec, TorIngressSpecHorizontalPodAutoscaler, TorIngressSpecOnionBalance,
                TorIngressSpecOnionBalanceDeployment, TorIngressSpecOnionBalanceSecret,
                TorIngressSpecOnionService, TorIngressSpecOnionServiceDeployment,
                TorIngressSpecOnionServiceOnionKey, TorIngressSpecOnionServiceOnionKeySecret,
                TorIngressSpecOnionServicePort, TorIngressSpecOnionServiceSecret,
            },
        },
        kubernetes::{HorizontalPodAutoscalerSettings, MetricsSettings, Object, ResourceNameBuf},
        tor::Hostname,
    };

    fn labels(object: &TorIngress) -> Labels {
        object.try_labels().unwrap()
    }

    fn onion_key(hostname: Option<&str>) -> OnionKey {
        OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec::default(),
            status: Some(OnionKeyStatus {
                hostname: hostname.map(|hostname| Hostname::new(hostname.into())),
                ..Default::default()
            }),
        }
    }

    fn tor_ingress() -> TorIngress {
        TorIngress {
            metadata: ObjectMeta {
                name: Some("shop".into()),
                namespace: Some("shop".into()),
                uid: Some("5d8e2f4a-1b7c-4e9d-8a3f-6c5b4a3d2e1f".into()),
                ..Default::default()
            },
            spec: TorIngressSpec {
                onion_service: TorIngressSpecOnionService {
                    ports: vec![TorIngressSpecOnionServicePort {
                        target: "web:8080".into(),
                        virtport: 80,
                    }],
                    replicas: 3,
                    ..Default::default()
                },
                ..Default::default()
            },
            status: None,
        }
    }

    #[test]
    fn generate_horizontal_pod_autoscaler_name_returns_it() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.horizontal_pod_autoscaler = Some(TorIngressSpecHorizontalPodAutoscaler {
            name: Some("scaler".into()),
            ..Default::default()
        });

        // Act
        let actual = generate_horizontal_pod_autoscaler(&object, &labels(&object)).unwrap();

        // Assert
        assert_eq!(actual.metadata.name.as_deref(), Some("scaler"));
    }

    #[test]
    fn generate_horizontal_pod_autoscaler_spec_returns_it_scaling_the_tor_ingress() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.horizontal_pod_autoscaler = Some(TorIngressSpecHorizontalPodAutoscaler {
            max_replicas: 5,
            ..Default::default()
        });

        // Act
        let actual = generate_horizontal_pod_autoscaler(&object, &labels(&object))
            .unwrap()
            .spec
            .unwrap();

        // Assert
        assert_eq!(actual.max_replicas, 5);
        assert_eq!(
            actual.scale_target_ref,
            CrossVersionObjectReference {
                api_version: Some("tor.agabani.co.uk/v1".into()),
                kind: "TorIngress".into(),
                name: "shop".into(),
            }
        );
    }

    #[test]
    fn generate_horizontal_pod_autoscaler_user_metadata_returns_it() {
        // Arrange
        let user = BTreeMap::from([("team".to_string(), "shop".to_string())]);
        let autoscaler = TorIngressSpecHorizontalPodAutoscaler {
            settings: HorizontalPodAutoscalerSettings {
                annotations: Some(user.clone()),
                labels: Some(user.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut object = tor_ingress();
        object.spec.horizontal_pod_autoscaler = Some(autoscaler);

        // Act
        let actual = generate_horizontal_pod_autoscaler(&object, &labels(&object))
            .unwrap()
            .metadata;

        // Assert
        assert_eq!(actual.annotations, Some(user));
        assert_eq!(actual.labels.unwrap()["team"], "shop");
    }

    #[test]
    fn generate_horizontal_pod_autoscaler_without_spec_returns_none() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_horizontal_pod_autoscaler(&object, &labels(&object));

        // Assert
        assert!(actual.is_none());
    }

    #[test]
    fn generate_onion_balance_key_without_hostname_returns_missing_object_key() {
        // Arrange
        let object = tor_ingress();
        let onion_keys = [onion_key(Some("a.onion")), onion_key(None)];

        // Act
        let actual = generate_onion_balance(
            &object,
            &labels(&object),
            &onion_keys.iter().collect::<Vec<_>>(),
        );

        // Assert
        let Err(Error::MissingObjectKey(key)) = actual else {
            panic!("expected MissingObjectKey, got {actual:?}");
        };
        assert_eq!(key, ".status.hostname");
    }

    #[test]
    fn generate_onion_balance_keys_returns_their_hostnames() {
        // Arrange
        let object = tor_ingress();
        let onion_keys = [onion_key(Some("a.onion")), onion_key(Some("b.onion"))];

        // Act
        let actual = generate_onion_balance(
            &object,
            &labels(&object),
            &onion_keys.iter().collect::<Vec<_>>(),
        )
        .unwrap();

        // Assert
        let hostnames: Vec<_> = actual
            .spec
            .onion_services
            .iter()
            .map(|onion_service| onion_service.onion_key.hostname.to_string())
            .collect();
        assert_eq!(hostnames, ["a.onion", "b.onion"]);
    }

    #[test]
    fn generate_onion_balance_metrics_returns_them() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_balance.metrics = Some(MetricsSettings { enabled: true });

        // Act
        let actual = generate_onion_balance(&object, &labels(&object), &[]).unwrap();

        // Assert
        assert_eq!(actual.spec.metrics, object.spec.onion_balance.metrics);
    }

    #[test]
    fn generate_onion_balance_names_returns_them() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_balance = TorIngressSpecOnionBalance {
            deployment: Some(TorIngressSpecOnionBalanceDeployment {
                name: Some("deployment".into()),
                ..Default::default()
            }),
            name: Some("balance".into()),
            secret: Some(TorIngressSpecOnionBalanceSecret {
                name: Some("config".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        // Act
        let actual = generate_onion_balance(&object, &labels(&object), &[]).unwrap();

        // Assert
        assert_eq!(
            (
                actual.metadata.name.as_deref(),
                actual
                    .spec
                    .deployment
                    .and_then(|deployment| deployment.name),
                actual.spec.secret.and_then(|secret| secret.name)
            ),
            (
                Some("balance"),
                Some("deployment".into()),
                Some("config".into())
            )
        );
    }

    #[test]
    fn generate_onion_service_instance_returns_numbered_names() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            1,
        )
        .unwrap();

        // Assert
        assert_eq!(
            (
                actual.metadata.name.as_deref(),
                actual
                    .spec
                    .deployment
                    .unwrap()
                    .name
                    .as_ref()
                    .map(ResourceNameBuf::as_str),
                actual.spec.onion_key.name.as_str(),
            ),
            (Some("shop-1"), Some("shop-1"), "shop-1")
        );
    }

    #[test]
    fn generate_onion_service_metrics_returns_them() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_service.metrics = Some(MetricsSettings { enabled: true });

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            0,
        )
        .unwrap();

        // Assert
        assert_eq!(actual.spec.metrics, object.spec.onion_service.metrics);
    }

    #[test]
    fn generate_onion_service_name_prefixes_returns_them_numbered() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_service.deployment = Some(TorIngressSpecOnionServiceDeployment {
            name_prefix: Some("deployment".into()),
            ..Default::default()
        });
        object.spec.onion_service.name_prefix = Some("service".into());

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            2,
        )
        .unwrap();

        // Assert
        assert_eq!(
            (
                actual.metadata.name.as_deref(),
                actual
                    .spec
                    .deployment
                    .and_then(|deployment| deployment.name)
            ),
            (Some("service-2"), Some("deployment-2".into()))
        );
    }

    #[test]
    fn generate_onion_service_onion_balance_key_returns_its_hostname() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            1,
        )
        .unwrap();

        // Assert
        assert_eq!(
            actual.spec.onion_balance.unwrap().onion_key.hostname,
            Hostname::new("balance.onion".into())
        );
    }

    #[test]
    fn generate_onion_service_onion_balance_key_without_hostname_returns_missing_object_key() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service(&object, &labels(&object), &onion_key(None), 0);

        // Assert
        let Err(Error::MissingObjectKey(key)) = actual else {
            panic!("expected MissingObjectKey, got {actual:?}");
        };
        assert_eq!(key, ".status.hostname");
    }

    #[test]
    fn generate_onion_service_onion_key_instance_returns_auto_generated_numbered_names() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service_onion_key(&object, &labels(&object), 2);

        // Assert
        assert_eq!(actual.metadata.name.as_deref(), Some("shop-2"));
        assert!(actual.spec.auto_generate);
        assert_eq!(actual.spec.secret.name.as_str(), "shop-2");
    }

    #[test]
    fn generate_onion_service_onion_key_name_prefixes_returns_them_numbered() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_service.onion_key = Some(TorIngressSpecOnionServiceOnionKey {
            name_prefix: Some("key".into()),
            secret: Some(TorIngressSpecOnionServiceOnionKeySecret {
                name_prefix: Some("secret".into()),
                ..Default::default()
            }),
            ..Default::default()
        });

        // Act
        let actual = generate_onion_service_onion_key(&object, &labels(&object), 2);

        // Assert
        assert_eq!(actual.metadata.name.as_deref(), Some("key-2"));
        assert_eq!(actual.spec.secret.name.as_str(), "secret-2");
    }

    #[test]
    fn generate_onion_service_pod_labels_returns_them_with_the_tor_ingress_labels() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_service.deployment = Some(TorIngressSpecOnionServiceDeployment {
            settings: DeploymentSettings {
                pod_labels: Some(BTreeMap::from([("team".into(), "shop".into())])),
                ..Default::default()
            },
            ..Default::default()
        });

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            0,
        )
        .unwrap();

        // Assert
        let actual = actual.spec.deployment.unwrap().settings.pod_labels.unwrap();
        assert_eq!(
            actual,
            labels(&object).merged_with(Some(&BTreeMap::from([("team".into(), "shop".into())])))
        );
    }

    #[test]
    fn generate_onion_service_ports_returns_them() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            1,
        )
        .unwrap();

        // Assert
        assert_eq!(
            actual.spec.ports,
            [OnionServiceSpecHiddenServicePort {
                target: "web:8080".into(),
                virtport: 80,
            }]
        );
    }

    #[test]
    fn generate_onion_service_secret_name_prefix_returns_it_numbered() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_service.secret = Some(TorIngressSpecOnionServiceSecret {
            name_prefix: Some("config".into()),
            ..Default::default()
        });

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            2,
        )
        .unwrap();

        // Assert
        assert_eq!(
            actual
                .spec
                .secret
                .and_then(|secret| secret.name)
                .as_ref()
                .map(ResourceNameBuf::as_str),
            Some("config-2")
        );
    }

    #[test]
    fn generate_onion_service_user_labels_returns_them_under_operator_labels() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.onion_service.labels = Some(BTreeMap::from([
            ("app.kubernetes.io/managed-by".into(), "someone-else".into()),
            ("team".into(), "shop".into()),
        ]));

        // Act
        let actual = generate_onion_service(
            &object,
            &labels(&object),
            &onion_key(Some("balance.onion")),
            0,
        )
        .unwrap();

        // Assert
        let actual = actual.metadata.labels.unwrap();
        assert_eq!(actual["app.kubernetes.io/managed-by"], "tor-operator");
        assert_eq!(actual["team"], "shop");
    }
}
