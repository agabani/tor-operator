use std::collections::HashMap;

use k8s_openapi::api::autoscaling::v2::{
    CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerSpec,
};
use kube::{Resource, core::ObjectMeta};

use super::crd::TorIngress;
use crate::{
    Error, Result,
    controllers::{
        onion_balance::{
            OnionBalance, OnionBalanceSpec, OnionBalanceSpecConfigMap, OnionBalanceSpecDeployment,
            OnionBalanceSpecOnionKey, OnionBalanceSpecOnionService,
            OnionBalanceSpecOnionServiceOnionKey,
        },
        onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret},
        onion_service::{
            OnionService, OnionServiceSpec, OnionServiceSpecConfigMap, OnionServiceSpecDeployment,
            OnionServiceSpecHiddenServicePort, OnionServiceSpecOnionBalance,
            OnionServiceSpecOnionBalanceOnionKey, OnionServiceSpecOnionKey,
        },
    },
    kubernetes::{Annotations, Labels, Resource as KubernetesResource},
};

pub(super) fn generate_onion_balance(
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    onion_service_onion_keys: &HashMap<i32, OnionKey>,
) -> Result<OnionBalance> {
    Ok(OnionBalance {
        metadata: ObjectMeta {
            name: Some(object.onion_balance_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.onion_balance_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.onion_balance_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: OnionBalanceSpec {
            config_map: Some(OnionBalanceSpecConfigMap {
                annotations: Some(
                    annotations
                        .clone()
                        .append_reverse(object.onion_balance_config_map_annotations())
                        .into(),
                ),
                labels: Some(
                    labels
                        .clone()
                        .append_reverse(object.onion_balance_config_map_labels())
                        .into(),
                ),
                name: Some(object.onion_balance_config_map_name().into()),
            }),
            deployment: Some(OnionBalanceSpecDeployment {
                affinity: object.onion_balance_deployment_affinity(),
                annotations: Some(
                    annotations
                        .clone()
                        .append_reverse(object.onion_balance_deployment_annotations())
                        .into(),
                ),
                containers: object.onion_balance_deployment_containers(),
                image_pull_secrets: object.onion_balance_deployment_image_pull_secrets(),
                init_containers: object.onion_balance_deployment_init_containers(),
                labels: Some(
                    labels
                        .clone()
                        .append_reverse(object.onion_balance_deployment_labels())
                        .into(),
                ),
                name: Some(object.onion_balance_deployment_name().into()),
                node_selector: object.onion_balance_deployment_node_selector(),
                progress_deadline_seconds: object
                    .onion_balance_deployment_progress_deadline_seconds(),
                security_context: Some(object.onion_balance_deployment_security_context()),
                tolerations: object.onion_balance_deployment_tolerations(),
                topology_spread_constraints: object
                    .onion_balance_deployment_topology_spread_constraints(),
                volumes: object.onion_balance_deployment_volumes(),
            }),
            onion_key: OnionBalanceSpecOnionKey {
                name: object.onion_balance_onion_key_name().into(),
            },
            onion_services: (0..onion_service_onion_keys.len())
                .map(|instance| -> Result<OnionBalanceSpecOnionService> {
                    Ok(OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: onion_service_onion_keys
                                .get(
                                    &i32::try_from(instance).expect(
                                        "instance index cannot realistically exceed i32::MAX",
                                    ),
                                )
                                .and_then(OnionKey::hostname)
                                .ok_or(Error::MissingObjectKey(".status.hostname"))?
                                .into(),
                        },
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            torrc: object.onion_balance_torrc(),
        },
        status: None,
    })
}

pub(super) fn generate_onion_service_onion_key(
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    instance: i32,
) -> Result<OnionKey> {
    Ok(OnionKey {
        metadata: ObjectMeta {
            name: Some(object.onion_service_onion_key_name(instance).into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.onion_service_onion_key_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.onion_service_onion_key_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: OnionKeySpec {
            auto_generate: true,
            secret: OnionKeySpecSecret {
                annotations: Some(
                    annotations
                        .clone()
                        .append_reverse(object.onion_service_onion_key_secret_annotations())
                        .into(),
                ),
                labels: Some(
                    labels
                        .clone()
                        .append_reverse(object.onion_service_onion_key_secret_labels())
                        .into(),
                ),
                name: object.onion_service_onion_key_secret_name(instance).into(),
            },
        },
        status: None,
    })
}

pub(super) fn generate_onion_service(
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    onion_balance_onion_key: &OnionKey,
    instance: i32,
) -> Result<OnionService> {
    Ok(OnionService {
        metadata: ObjectMeta {
            name: Some(object.onion_service_name(instance).into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.onion_service_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.onion_service_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: OnionServiceSpec {
            config_map: Some(OnionServiceSpecConfigMap {
                annotations: Some(
                    annotations
                        .clone()
                        .append_reverse(object.onion_service_config_map_annotations())
                        .into(),
                ),
                labels: Some(
                    labels
                        .clone()
                        .append_reverse(object.onion_service_config_map_labels())
                        .into(),
                ),
                name: Some(object.onion_service_config_map_name(instance).into()),
            }),
            deployment: Some(OnionServiceSpecDeployment {
                affinity: object.onion_service_deployment_affinity(),
                annotations: Some(
                    annotations
                        .clone()
                        .append_reverse(object.onion_service_deployment_annotations())
                        .into(),
                ),
                containers: object.onion_service_deployment_containers(),
                image_pull_secrets: object.onion_service_deployment_image_pull_secrets(),
                init_containers: object.onion_service_deployment_init_containers(),
                labels: Some(
                    labels
                        .clone()
                        .append_reverse(object.onion_service_deployment_labels())
                        .into(),
                ),
                name: Some(object.onion_service_deployment_name(instance).into()),
                node_selector: object.onion_service_deployment_node_selector(),
                progress_deadline_seconds: object
                    .onion_service_deployment_progress_deadline_seconds(),
                security_context: Some(object.onion_service_deployment_security_context()),
                tolerations: object.onion_service_deployment_tolerations(),
                topology_spread_constraints: object
                    .onion_service_deployment_topology_spread_constraints(),
                volumes: object.onion_service_deployment_volumes(),
            }),
            onion_balance: Some(OnionServiceSpecOnionBalance {
                onion_key: OnionServiceSpecOnionBalanceOnionKey {
                    hostname: onion_balance_onion_key
                        .hostname()
                        .ok_or(Error::MissingObjectKey(".status.hostname"))?
                        .into(),
                },
            }),
            onion_key: OnionServiceSpecOnionKey {
                name: object.onion_service_onion_key_name(instance).into(),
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
            torrc: object.onion_service_torrc(),
        },
        status: None,
    })
}

pub(super) fn generate_horizontal_pod_autoscaler(
    object: &TorIngress,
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
                api_version: Some(TorIngress::api_version(&()).into()),
                kind: TorIngress::kind(&()).into(),
                name: object.try_name()?.into(),
            },
        }),
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{
        controllers::{
            onion_key::OnionKeyStatus,
            tor_ingress::crd::{
                TorIngressHorizontalPodAutoscaler, TorIngressSpec, TorIngressSpecOnionService,
                TorIngressSpecOnionServiceOnionKey, TorIngressSpecOnionServiceOnionKeySecret,
                TorIngressSpecOnionServicePort,
            },
        },
        kubernetes::Object,
    };

    fn labels(object: &TorIngress) -> Labels {
        object.try_labels().unwrap()
    }

    fn onion_key(hostname: Option<&str>) -> OnionKey {
        OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec::default(),
            status: Some(OnionKeyStatus {
                hostname: hostname.map(Into::into),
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
    fn generate_horizontal_pod_autoscaler_spec_returns_it_scaling_the_tor_ingress() {
        // Arrange
        let mut object = tor_ingress();
        object.spec.horizontal_pod_autoscaler = Some(TorIngressHorizontalPodAutoscaler {
            max_replicas: 5,
            min_replicas: Some(2),
            ..Default::default()
        });

        // Act
        let actual =
            generate_horizontal_pod_autoscaler(&object, &Annotations::new(), &labels(&object))
                .unwrap()
                .unwrap()
                .spec
                .unwrap();

        // Assert
        assert_eq!((actual.min_replicas, actual.max_replicas), (Some(2), 5));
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
    fn generate_horizontal_pod_autoscaler_without_spec_returns_none() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual =
            generate_horizontal_pod_autoscaler(&object, &Annotations::new(), &labels(&object))
                .unwrap();

        // Assert
        assert!(actual.is_none());
    }

    #[test]
    fn generate_onion_balance_keys_returns_their_hostnames_in_instance_order() {
        // Arrange
        let object = tor_ingress();
        let onion_keys = HashMap::from([
            (2, onion_key(Some("c.onion"))),
            (0, onion_key(Some("a.onion"))),
            (1, onion_key(Some("b.onion"))),
        ]);

        // Act
        let actual =
            generate_onion_balance(&object, &Annotations::new(), &labels(&object), &onion_keys)
                .unwrap();

        // Assert
        let hostnames: Vec<_> = actual
            .spec
            .onion_services
            .iter()
            .map(|onion_service| onion_service.onion_key.hostname.as_str())
            .collect();
        assert_eq!(hostnames, ["a.onion", "b.onion", "c.onion"]);
    }

    #[test]
    fn generate_onion_balance_key_without_hostname_returns_missing_object_key() {
        // Arrange
        let object = tor_ingress();
        let onion_keys = HashMap::from([(0, onion_key(Some("a.onion"))), (1, onion_key(None))]);

        // Act
        let actual =
            generate_onion_balance(&object, &Annotations::new(), &labels(&object), &onion_keys);

        // Assert
        let Err(Error::MissingObjectKey(key)) = actual else {
            panic!("expected MissingObjectKey, got {actual:?}");
        };
        assert_eq!(key, ".status.hostname");
    }

    #[test]
    fn generate_onion_service_instance_returns_its_names_and_onion_balance_hostname() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service(
            &object,
            &Annotations::new(),
            &labels(&object),
            &onion_key(Some("balance.onion")),
            1,
        )
        .unwrap();

        // Assert
        assert_eq!(actual.metadata.name.as_deref(), Some("shop-1"));
        assert_eq!(actual.spec.onion_key.name, "shop-1");
        assert_eq!(
            actual.spec.config_map.unwrap().name.as_deref(),
            Some("shop-1")
        );
        assert_eq!(
            actual.spec.deployment.unwrap().name.as_deref(),
            Some("shop-1")
        );
        assert_eq!(
            actual.spec.onion_balance.unwrap().onion_key.hostname,
            "balance.onion"
        );
        assert_eq!(
            actual.spec.ports,
            [OnionServiceSpecHiddenServicePort {
                target: "web:8080".into(),
                virtport: 80,
            }]
        );
    }

    #[test]
    fn generate_onion_service_onion_balance_key_without_hostname_returns_missing_object_key() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual = generate_onion_service(
            &object,
            &Annotations::new(),
            &labels(&object),
            &onion_key(None),
            0,
        );

        // Assert
        let Err(Error::MissingObjectKey(key)) = actual else {
            panic!("expected MissingObjectKey, got {actual:?}");
        };
        assert_eq!(key, ".status.hostname");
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
            &Annotations::new(),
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

    #[test]
    fn generate_onion_service_onion_key_instance_returns_auto_generated_numbered_names() {
        // Arrange
        let object = tor_ingress();

        // Act
        let actual =
            generate_onion_service_onion_key(&object, &Annotations::new(), &labels(&object), 2)
                .unwrap();

        // Assert
        assert_eq!(actual.metadata.name.as_deref(), Some("shop-2"));
        assert!(actual.spec.auto_generate);
        assert_eq!(actual.spec.secret.name, "shop-2");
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
        let actual =
            generate_onion_service_onion_key(&object, &Annotations::new(), &labels(&object), 2)
                .unwrap();

        // Assert
        assert_eq!(actual.metadata.name.as_deref(), Some("key-2"));
        assert_eq!(actual.spec.secret.name, "secret-2");
    }

    #[test]
    fn generate_onion_service_onion_key_without_uid_returns_missing_object_key() {
        // Arrange
        let object = tor_ingress();
        let labels = labels(&object);
        let mut object = object;
        object.metadata.uid = None;

        // Act
        let actual = generate_onion_service_onion_key(&object, &Annotations::new(), &labels, 0);

        // Assert
        let Err(Error::MissingObjectKey(key)) = actual else {
            panic!("expected MissingObjectKey, got {actual:?}");
        };
        assert_eq!(key, "uid");
    }
}
