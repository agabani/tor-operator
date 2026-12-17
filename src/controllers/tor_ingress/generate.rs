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
