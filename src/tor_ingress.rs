use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};

use futures::StreamExt;
use k8s_openapi::{
    api::{
        autoscaling::v2::{
            CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerBehavior,
            HorizontalPodAutoscalerSpec, MetricSpec,
        },
        core::v1::{
            Affinity, Container, LocalObjectReference, PodSecurityContext, ResourceRequirements,
            Toleration, TopologySpreadConstraint, Volume,
        },
    },
    apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
    apimachinery::pkg::apis::meta::v1::Condition,
    jiff::Timestamp,
};
use kube::{
    Client, CustomResource, CustomResourceExt, Resource, ResourceExt,
    core::ObjectMeta,
    runtime::{Controller, controller::Action, events::Recorder, watcher::Config as WatcherConfig},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    kubernetes::{
        self, Annotations, Api, ConditionsExt, ErrorBackoff, Failure, Labels, Object, Problem,
        Readiness, ReadyEvent, Reason, Resource as KubernetesResource, ResourceName,
        Torrc as KubernetesTorrc, conditions, error_policy, owned_watcher_config,
        pod_security_context, publish_event, readiness,
    },
    metrics::Metrics,
    onion_balance::{
        OnionBalance, OnionBalanceSpec, OnionBalanceSpecConfigMap, OnionBalanceSpecDeployment,
        OnionBalanceSpecOnionKey, OnionBalanceSpecOnionService,
        OnionBalanceSpecOnionServiceOnionKey, onion_balance_outcome,
    },
    onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret, onion_key_outcome},
    onion_service::{
        OnionService, OnionServiceSpec, OnionServiceSpecConfigMap, OnionServiceSpecDeployment,
        OnionServiceSpecHiddenServicePort, OnionServiceSpecOnionBalance,
        OnionServiceSpecOnionBalanceOnionKey, OnionServiceSpecOnionKey, onion_services_outcome,
    },
};

/*
 * ============================================================================
 * Custom Resource Definition
 * ============================================================================
 */
/// # `TorIngress`
///
/// A `TorIngress` is collection of `OnionServices` load balanced by a `OnionBalance`.
///
/// The user must provide the `OnionKey` for the `OnionBalance`.
///
/// The Tor Operator will auto generate random `OnionKeys` for the `OnionServices`.
#[allow(clippy::module_name_repetitions)]
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    group = "tor.agabani.co.uk",
    kind = "TorIngress",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the tor ingress", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"Replicas", "type":"number", "description":"Number of OnionServices that exist", "jsonPath":".status.replicas"}"#,
    printcolumn = r#"{"name":"Available", "type":"number", "description":"Number of OnionServices that are Ready", "jsonPath":".status.availableReplicas"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the TorIngress is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the TorIngress is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    scale = r#"{"specReplicasPath":".spec.onionService.replicas", "statusReplicasPath":".status.replicas", "labelSelectorPath":".status.labelSelector"}"#,
    status = "TorIngressStatus",
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpec {
    /// `HorizontalPodAutoscaler` settings.
    pub horizontal_pod_autoscaler: Option<TorIngressHorizontalPodAutoscaler>,

    /// `OnionBalance` settings.
    pub onion_balance: TorIngressSpecOnionBalance,

    /// `OnionService` settings.
    pub onion_service: TorIngressSpecOnionService,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressHorizontalPodAutoscaler {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// behavior configures the scaling behavior of the target in both Up and Down directions (scaleUp and scaleDown fields respectively). If not set, the default `HPAScalingRules` for scale up and scale down are used.
    pub behavior: Option<HorizontalPodAutoscalerBehavior>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the `HorizontalPodAutoscaler`.
    ///
    /// Default: name of the `TorIngress`
    pub name: Option<String>,

    /// maxReplicas is the upper limit for the number of replicas to which the autoscaler can scale up. It cannot be less that minReplicas.
    pub max_replicas: i32,

    /// metrics contains the specifications for which to use to calculate the desired replica count (the maximum replica count across all metrics will be used).  The desired replica count is calculated multiplying the ratio between the target value and the current value by the current number of pods.  Ergo, metrics used must decrease as the pod count is increased, and vice-versa.  See the individual metric source types for more information about how each type of metric must respond. If not set, the default metric will be set to 80% average CPU utilization.
    pub metrics: Option<Vec<MetricSpec>>,

    /// minReplicas is the lower limit for the number of replicas to which the autoscaler can scale down.  It defaults to 1 pod.  minReplicas is allowed to be 0 if the alpha feature gate `HPAScaleToZero` is enabled and at least one Object or External metric is configured.  Scaling is active as long as at least one metric value is available.
    pub min_replicas: Option<i32>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalance {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Config Map settings.
    pub config_map: Option<TorIngressSpecOnionBalanceConfigMap>,

    /// Deployment settings.
    pub deployment: Option<TorIngressSpecOnionBalanceDeployment>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the `OnionBalance`.
    ///
    /// Default: name of the `TorIngress`
    pub name: Option<String>,

    /// `OnionKey` settings.
    pub onion_key: TorIngressSpecOnionBalanceOnionKey,

    /// Tor torrc settings.
    pub torrc: Option<KubernetesTorrc>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalanceConfigMap {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the Config Map.
    ///
    /// Default: name of the `TorIngress`
    pub name: Option<String>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalanceDeployment {
    /// If specified, the pod's scheduling constraints
    pub affinity: Option<Affinity>,

    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Containers of the Deployment.
    pub containers: Option<Vec<Container>>,

    /// `ImagePullSecrets` is an optional list of references to secrets in the same namespace to use for pulling any of the images used by this `PodSpec`. If specified, these secrets will be passed to individual puller implementations for them to use. More info: <https://kubernetes.io/docs/concepts/containers/images#specifying-imagepullsecrets-on-a-pod>
    pub image_pull_secrets: Option<Vec<LocalObjectReference>>,

    /// List of initialization containers belonging to the pod. Init containers are executed in order prior to containers being started. If any init container fails, the pod is considered to have failed and is handled according to its restartPolicy. The name for an init container or normal container must be unique among all containers. Init containers may not have Lifecycle actions, Readiness probes, Liveness probes, or Startup probes. The resourceRequirements of an init container are taken into account during scheduling by finding the highest request/limit for each resource type, and then using the max of of that value or the sum of the normal containers. Limits are applied to init containers in a similar fashion. Init containers cannot currently be added or removed. Cannot be updated. More info: <https://kubernetes.io/docs/concepts/workloads/pods/init-containers/>
    pub init_containers: Option<Vec<Container>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the Deployment.
    ///
    /// Default: name of the `TorIngress`
    pub name: Option<String>,

    /// `NodeSelector` is a selector which must be true for the pod to fit on a node. Selector which must match a node's labels for the pod to be scheduled on that node. More info: <https://kubernetes.io/docs/concepts/configuration/assign-pod-node/>
    pub node_selector: Option<std::collections::BTreeMap<String, String>>,

    /// The maximum time in seconds for a deployment to make progress before it is considered to be failed. The deployment controller will continue to process failed deployments and a condition with a `ProgressDeadlineExceeded` reason will be surfaced in the deployment status. Note that progress will not be estimated during the time a deployment is paused. Defaults to 600s.
    pub progress_deadline_seconds: Option<i32>,

    /// `SecurityContext` holds pod-level security attributes and common container settings. Optional: Defaults to empty.  See type description for default values of each field.
    pub security_context: Option<PodSecurityContext>,

    /// If specified, the pod's tolerations.
    pub tolerations: Option<Vec<Toleration>>,

    /// `TopologySpreadConstraints` describes how a group of pods ought to spread across topology domains. Scheduler will schedule pods in a way which abides by the constraints. All topologySpreadConstraints are `ANDed`.
    pub topology_spread_constraints: Option<Vec<TopologySpreadConstraint>>,

    /// List of volumes that can be mounted by containers belonging to the pod. More info: <https://kubernetes.io/docs/concepts/storage/volumes>
    pub volumes: Option<Vec<Volume>>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalanceDeploymentContainers {
    /// Onion Balance container.
    pub onion_balance: Option<TorIngressSpecOnionBalanceDeploymentContainersOnionBalance>,

    /// Tor container.
    pub tor: Option<TorIngressSpecOnionBalanceDeploymentContainersTor>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalanceDeploymentContainersOnionBalance {
    /// Resources of the container.
    pub resources: Option<ResourceRequirements>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalanceDeploymentContainersTor {
    /// Resources of the container.
    pub resources: Option<ResourceRequirements>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionBalanceOnionKey {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the `OnionKey`.
    pub name: String,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionService {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Config Map settings.
    pub config_map: Option<TorIngressSpecOnionServiceConfigMap>,

    /// Deployment settings.
    pub deployment: Option<TorIngressSpecOnionServiceDeployment>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name prefix of the `OnionService`.
    ///
    /// Default: name of the `TorIngress`
    pub name_prefix: Option<String>,

    /// `OnionKey` settings.
    pub onion_key: Option<TorIngressSpecOnionServiceOnionKey>,

    /// Onion Service Hidden Service ports.
    pub ports: Vec<TorIngressSpecOnionServicePort>,

    /// Number of replicas.
    #[serde(default = "default_onion_service_replicas")]
    pub replicas: i32,

    /// Tor torrc settings.
    pub torrc: Option<KubernetesTorrc>,
}

fn default_onion_service_replicas() -> i32 {
    3
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServiceConfigMap {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name prefix of the Config Map.
    ///
    /// Default: name of the `TorIngress`
    pub name_prefix: Option<String>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServiceDeployment {
    /// If specified, the pod's scheduling constraints
    pub affinity: Option<Affinity>,

    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Containers of the Deployment.
    pub containers: Option<Vec<Container>>,

    /// `ImagePullSecrets` is an optional list of references to secrets in the same namespace to use for pulling any of the images used by this `PodSpec`. If specified, these secrets will be passed to individual puller implementations for them to use. More info: <https://kubernetes.io/docs/concepts/containers/images#specifying-imagepullsecrets-on-a-pod>
    pub image_pull_secrets: Option<Vec<LocalObjectReference>>,

    /// List of initialization containers belonging to the pod. Init containers are executed in order prior to containers being started. If any init container fails, the pod is considered to have failed and is handled according to its restartPolicy. The name for an init container or normal container must be unique among all containers. Init containers may not have Lifecycle actions, Readiness probes, Liveness probes, or Startup probes. The resourceRequirements of an init container are taken into account during scheduling by finding the highest request/limit for each resource type, and then using the max of of that value or the sum of the normal containers. Limits are applied to init containers in a similar fashion. Init containers cannot currently be added or removed. Cannot be updated. More info: <https://kubernetes.io/docs/concepts/workloads/pods/init-containers/>
    pub init_containers: Option<Vec<Container>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name prefix of the Deployment.
    ///
    /// Default: name of the `TorIngress`
    pub name_prefix: Option<String>,

    /// `NodeSelector` is a selector which must be true for the pod to fit on a node. Selector which must match a node's labels for the pod to be scheduled on that node. More info: <https://kubernetes.io/docs/concepts/configuration/assign-pod-node/>
    pub node_selector: Option<std::collections::BTreeMap<String, String>>,

    /// The maximum time in seconds for a deployment to make progress before it is considered to be failed. The deployment controller will continue to process failed deployments and a condition with a `ProgressDeadlineExceeded` reason will be surfaced in the deployment status. Note that progress will not be estimated during the time a deployment is paused. Defaults to 600s.
    pub progress_deadline_seconds: Option<i32>,

    /// `SecurityContext` holds pod-level security attributes and common container settings. Optional: Defaults to empty.  See type description for default values of each field.
    pub security_context: Option<PodSecurityContext>,

    /// If specified, the pod's tolerations.
    pub tolerations: Option<Vec<Toleration>>,

    /// `TopologySpreadConstraints` describes how a group of pods ought to spread across topology domains. Scheduler will schedule pods in a way which abides by the constraints. All topologySpreadConstraints are `ANDed`.
    pub topology_spread_constraints: Option<Vec<TopologySpreadConstraint>>,

    /// List of volumes that can be mounted by containers belonging to the pod. More info: <https://kubernetes.io/docs/concepts/storage/volumes>
    pub volumes: Option<Vec<Volume>>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServiceDeploymentContainers {
    /// Tor container.
    pub tor: Option<TorIngressSpecOnionServiceDeploymentContainersTor>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServiceDeploymentContainersTor {
    /// Resources of the container.
    pub resources: Option<ResourceRequirements>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServiceOnionKey {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name prefix of the `OnionKey`.
    ///
    /// Default: name of the `TorIngress`
    pub name_prefix: Option<String>,

    /// Secret settings.
    pub secret: Option<TorIngressSpecOnionServiceOnionKeySecret>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServiceOnionKeySecret {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name prefix of the Secret.
    ///
    /// Default: name of the `TorIngress`
    pub name_prefix: Option<String>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressSpecOnionServicePort {
    /// The target any incoming traffic will be redirect to.
    pub target: String,

    /// The virtual port that the Onion Service will be using.
    pub virtport: i32,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorIngressStatus {
    /// Number of `OnionServices` that are `Ready`.
    #[serde(default)]
    pub available_replicas: i32,

    /// Conditions describing the state of the `TorIngress`.
    ///
    /// `Ready` is always present. `Reconciling` and `Stalled` are present only
    /// when `True`.
    ///
    /// - `Ready=True`: ready.
    /// - `Ready=Unknown`, `Reconciling=True`: progressing; expected to finish
    ///   by itself. Reasons: `OnionKeyPending`, `OnionBalancePending`,
    ///   `OnionServicesPending`, `WaitingForReplicas`.
    /// - `Ready=False`, `Reconciling=True`: blocked; retrying, may clear without
    ///   a change. Reasons: `OnionKeyNotFound`, `OnionKeyNotReady`,
    ///   `OnionBalanceNotReady`, `OnionServicesNotReady`, `ReconcileError`.
    /// - `Ready=False`, `Stalled=True`: stalled; needs a change. Reasons:
    ///   `OnionKeyStalled`, `OnionBalanceStalled`, `OnionServicesStalled`,
    ///   `ApplyRejected`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,

    /// The onion hostname being served.
    ///
    /// Set once the `OnionBalance` `OnionKey` is ready, and kept while it is not.
    pub hostname: Option<String>,

    /// Label selector the Horizontal Pod Autoscaler will use to collect metrics.
    #[serde(default)]
    pub label_selector: String,

    /// The `metadata.generation` this status was computed from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// Number of `OnionServices` that exist.
    pub replicas: i32,
}

impl TorIngress {
    #[must_use]
    fn default_name(&self) -> ResourceName {
        self.try_name()
            .expect(".metadata.name is always set on a live resource")
    }

    #[must_use]
    pub fn horizontal_pod_autoscaler_annotations(&self) -> Option<Annotations> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn horizontal_pod_autoscaler_labels(&self) -> Option<Labels> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn horizontal_pod_autoscaler_name(&self) -> ResourceName {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_balance_annotations(&self) -> Option<Annotations> {
        self.spec.onion_balance.annotations.clone().map(Into::into)
    }

    #[must_use]
    pub fn onion_balance_config_map_annotations(&self) -> Option<Annotations> {
        self.spec
            .onion_balance
            .config_map
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_balance_config_map_labels(&self) -> Option<Labels> {
        self.spec
            .onion_balance
            .config_map
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_balance_config_map_name(&self) -> ResourceName {
        self.spec
            .onion_balance
            .config_map
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_balance_deployment_affinity(&self) -> Option<Affinity> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.affinity.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_annotations(&self) -> Option<Annotations> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_balance_deployment_containers(&self) -> Option<Vec<Container>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.containers.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_image_pull_secrets(&self) -> Option<Vec<LocalObjectReference>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.image_pull_secrets.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_init_containers(&self) -> Option<Vec<Container>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.init_containers.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_labels(&self) -> Option<Labels> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_balance_deployment_name(&self) -> ResourceName {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_balance_deployment_node_selector(&self) -> Option<BTreeMap<String, String>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.node_selector.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_progress_deadline_seconds(&self) -> Option<i32> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.progress_deadline_seconds)
    }

    #[must_use]
    pub fn onion_balance_deployment_security_context(&self) -> PodSecurityContext {
        pod_security_context(
            self.spec
                .onion_balance
                .deployment
                .as_ref()
                .and_then(|f| f.security_context.as_ref())
                .cloned()
                .unwrap_or_default(),
        )
    }

    #[must_use]
    pub fn onion_balance_deployment_tolerations(&self) -> Option<Vec<Toleration>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.tolerations.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_topology_spread_constraints(
        &self,
    ) -> Option<Vec<TopologySpreadConstraint>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.topology_spread_constraints.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_deployment_volumes(&self) -> Option<Vec<Volume>> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.volumes.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_balance_labels(&self) -> Option<Labels> {
        self.spec.onion_balance.labels.clone().map(Into::into)
    }

    #[must_use]
    pub fn onion_balance_name(&self) -> ResourceName {
        self.spec
            .onion_balance
            .name
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_balance_onion_key_name(&self) -> ResourceName {
        ResourceName::from(&self.spec.onion_balance.onion_key.name)
    }

    #[must_use]
    pub fn onion_balance_torrc(&self) -> Option<KubernetesTorrc> {
        self.spec.onion_balance.torrc.clone()
    }

    #[must_use]
    pub fn onion_service_annotations(&self) -> Option<Annotations> {
        self.spec.onion_service.annotations.clone().map(Into::into)
    }

    #[must_use]
    pub fn onion_service_config_map_annotations(&self) -> Option<Annotations> {
        self.spec
            .onion_service
            .config_map
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_config_map_labels(&self) -> Option<Labels> {
        self.spec
            .onion_service
            .config_map
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_config_map_name(&self, instance: i32) -> ResourceName {
        format!("{}-{instance}", self.onion_service_config_map_name_prefix()).into()
    }

    #[must_use]
    pub fn onion_service_config_map_name_prefix(&self) -> ResourceName {
        self.spec
            .onion_service
            .config_map
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_service_deployment_affinity(&self) -> Option<Affinity> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.affinity.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_annotations(&self) -> Option<Annotations> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_deployment_containers(&self) -> Option<Vec<Container>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.containers.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_image_pull_secrets(&self) -> Option<Vec<LocalObjectReference>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.image_pull_secrets.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_init_containers(&self) -> Option<Vec<Container>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.init_containers.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_labels(&self) -> Option<Labels> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_deployment_name(&self, instance: i32) -> ResourceName {
        format!("{}-{instance}", self.onion_service_deployment_name_prefix()).into()
    }

    #[must_use]
    pub fn onion_service_deployment_name_prefix(&self) -> ResourceName {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_service_deployment_node_selector(&self) -> Option<BTreeMap<String, String>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.node_selector.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_progress_deadline_seconds(&self) -> Option<i32> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.progress_deadline_seconds)
    }

    #[must_use]
    pub fn onion_service_deployment_security_context(&self) -> PodSecurityContext {
        pod_security_context(
            self.spec
                .onion_service
                .deployment
                .as_ref()
                .and_then(|f| f.security_context.as_ref())
                .cloned()
                .unwrap_or_default(),
        )
    }

    #[must_use]
    pub fn onion_service_deployment_tolerations(&self) -> Option<Vec<Toleration>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.tolerations.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_topology_spread_constraints(
        &self,
    ) -> Option<Vec<TopologySpreadConstraint>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.topology_spread_constraints.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_deployment_volumes(&self) -> Option<Vec<Volume>> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.volumes.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn onion_service_labels(&self) -> Option<Labels> {
        self.spec.onion_service.labels.clone().map(Into::into)
    }

    #[must_use]
    pub fn onion_service_name(&self, instance: i32) -> ResourceName {
        format!("{}-{instance}", self.onion_service_name_prefix()).into()
    }

    #[must_use]
    pub fn onion_service_name_prefix(&self) -> ResourceName {
        self.spec
            .onion_service
            .name_prefix
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_name(&self, instance: i32) -> ResourceName {
        format!("{}-{instance}", self.onion_service_onion_key_name_prefix()).into()
    }

    #[must_use]
    pub fn onion_service_onion_key_name_prefix(&self) -> ResourceName {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_secret_name_prefix(&self) -> ResourceName {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.secret.as_ref())
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_annotations(&self) -> Option<Annotations> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_labels(&self) -> Option<Labels> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_secret_annotations(&self) -> Option<Annotations> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.secret.as_ref())
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_secret_labels(&self) -> Option<Labels> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.secret.as_ref())
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn onion_service_onion_key_secret_name(&self, instance: i32) -> ResourceName {
        format!(
            "{}-{instance}",
            self.onion_service_onion_key_secret_name_prefix()
        )
        .into()
    }

    #[must_use]
    pub fn onion_service_replicas(&self) -> i32 {
        self.spec.onion_service.replicas
    }

    #[must_use]
    pub fn onion_service_torrc(&self) -> Option<KubernetesTorrc> {
        self.spec.onion_service.torrc.clone()
    }

    #[must_use]
    pub fn status_conditions(&self) -> &[Condition] {
        self.status
            .as_ref()
            .map_or(&[], |status| &status.conditions)
    }
}

impl KubernetesResource for TorIngress {
    type Spec = TorIngressSpec;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl Object for TorIngress {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str = "tor-ingress";

    type Status = TorIngressStatus;

    fn conditions(&self) -> &[Condition] {
        self.status
            .as_ref()
            .map_or(&[], |status| &status.conditions)
    }

    fn status(&self) -> Option<&Self::Status> {
        self.status.as_ref()
    }
}

#[must_use]
pub fn generate_custom_resource_definition() -> CustomResourceDefinition {
    TorIngress::crd()
}

/*
 * ============================================================================
 * Config
 * ============================================================================
 */
pub struct Config {}

/*
 * ============================================================================
 * Outcome
 * ============================================================================
 */
/// How many `OnionKeys` an outcome message names before "and N more".
const NAMED_ONION_KEYS: usize = 3;

/// What the `OnionKeys` generated for the `OnionServices` mean for the
/// `TorIngress`: nothing when every one is ready, otherwise the problem.
///
/// The rows are evaluated in order and the first match wins: any stalled,
/// any not ready, any pending.
fn onion_service_onion_keys_outcome(onion_keys: &[OnionKey]) -> Result<(), Problem> {
    let mut not_ready = vec![];
    let mut pending = vec![];
    let mut stalled = vec![];

    for onion_key in onion_keys {
        let status = onion_key.status.as_ref();

        match readiness(
            onion_key.meta().generation,
            status.and_then(|status| status.observed_generation),
            status.map_or(&[], |status| &status.conditions),
        ) {
            Readiness::NotObserved | Readiness::Progressing(_) => {
                pending.push(onion_key.name_any());
            }
            Readiness::NotReady(message) => not_ready.push((onion_key.name_any(), message)),
            Readiness::Ready => {}
            Readiness::Stalled(message) => stalled.push((onion_key.name_any(), message)),
        }
    }

    if !stalled.is_empty() || !not_ready.is_empty() {
        let mut sentences: Vec<_> = stalled
            .iter()
            .map(|(name, message)| format!("OnionKey \"{name}\" is stalled: {message}"))
            .chain(
                not_ready
                    .iter()
                    .map(|(name, message)| format!("OnionKey \"{name}\" is not ready: {message}")),
            )
            .take(NAMED_ONION_KEYS)
            .collect();
        let unnamed = (stalled.len() + not_ready.len()).saturating_sub(NAMED_ONION_KEYS);
        if unnamed > 0 {
            sentences.push(format!("and {unnamed} more."));
        }

        let reason = if stalled.is_empty() {
            Reason::OnionServicesNotReady
        } else {
            Reason::OnionServicesStalled
        };

        return Err(Problem::new(reason, sentences.join(" ")));
    }

    if !pending.is_empty() {
        let kind = if pending.len() == 1 {
            "OnionKey"
        } else {
            "OnionKeys"
        };
        let mut names = pending
            .iter()
            .take(NAMED_ONION_KEYS)
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let unnamed = pending.len().saturating_sub(NAMED_ONION_KEYS);
        if unnamed > 0 {
            names = format!("{names} and {unnamed} more");
        }

        return Err(Problem::new(
            Reason::OnionServicesPending,
            format!("Waiting for {kind} {names} to be generated."),
        ));
    }

    Ok(())
}

/*
 * ============================================================================
 * Controller
 * ============================================================================
 */
pub async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    metrics.kubernetes_api_usage_count::<TorIngress>("watch");
    metrics.kubernetes_api_usage_count::<HorizontalPodAutoscaler>("watch");
    metrics.kubernetes_api_usage_count::<OnionBalance>("watch");
    metrics.kubernetes_api_usage_count::<OnionKey>("watch");
    metrics.kubernetes_api_usage_count::<OnionService>("watch");
    let controller = Controller::new(
        kube::Api::<TorIngress>::all(client.clone()),
        WatcherConfig::default(),
    );
    metrics.observe_conditions(controller.store());

    controller
        .owns(
            kube::Api::<HorizontalPodAutoscaler>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<OnionBalance>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<OnionKey>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<OnionService>::all(client.clone()),
            owned_watcher_config(),
        )
        .shutdown_on_signal()
        .run(
            reconciler,
            error_policy,
            Arc::new(Context {
                client: client.clone(),
                _config: config,
                error_backoff: ErrorBackoff::default(),
                metrics,
                recorder: Recorder::new(client, "tor-operator".into()),
            }),
        )
        .for_each(|_| async {})
        .await;
}

/*
 * ============================================================================
 * Context
 * ============================================================================
 */
struct Context {
    client: Client,
    _config: Config,
    error_backoff: ErrorBackoff,
    metrics: Metrics,
    recorder: Recorder,
}

impl kubernetes::Context for Context {
    fn error_backoff(&self) -> &ErrorBackoff {
        &self.error_backoff
    }

    fn metrics(&self) -> &Metrics {
        &self.metrics
    }
}

/*
 * ============================================================================
 * State
 * ============================================================================
 */
struct State {
    applied: Result<Applied, Failure>,
}

#[expect(
    clippy::struct_field_names,
    reason = "each field is named after the kind it holds"
)]
struct Applied {
    onion_balance: Option<OnionBalance>,
    onion_balance_onion_key: Result<OnionKey, Problem>,
    onion_service_onion_keys: Result<HashMap<i32, OnionKey>, Problem>,
    onion_services: Vec<OnionService>,
}

impl Applied {
    fn available_onion_services(&self) -> usize {
        self.onion_services
            .iter()
            .filter(|onion_service| {
                let status = onion_service.status.as_ref();

                readiness(
                    onion_service.meta().generation,
                    status.and_then(|status| status.observed_generation),
                    status.map_or(&[], |status| &status.conditions),
                ) == Readiness::Ready
            })
            .count()
    }
}

impl State {
    fn action(&self) -> Action {
        if self.applied.as_ref().is_ok_and(|applied| {
            applied.onion_balance_onion_key.is_ok() && applied.onion_service_onion_keys.is_ok()
        }) {
            Action::requeue(Duration::from_hours(1))
        } else {
            Action::requeue(Duration::from_secs(5))
        }
    }

    fn conditions(&self, object: &TorIngress, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;

        let applied = match &self.applied {
            Ok(applied) => applied,
            Err(failure) => {
                return conditions(std::slice::from_ref(&failure.problem), "", generation, now);
            }
        };

        let mut problems = vec![];

        if let Err(problem) = &applied.onion_balance_onion_key {
            problems.push(problem.clone());
        }

        if let Err(problem) = &applied.onion_service_onion_keys {
            problems.push(problem.clone());
        }

        if !problems.is_empty() {
            let current = match applied.available_onion_services() {
                0 => String::new(),
                1 => "1 OnionService is still serving the previous configuration.".into(),
                serving => {
                    format!("{serving} OnionServices are still serving the previous configuration.")
                }
            };
            return conditions(&problems, &current, generation, now);
        }

        if let Err(problem) =
            onion_balance_outcome(&object.onion_balance_name(), applied.onion_balance.clone())
        {
            problems.push(problem);
        }

        match onion_services_outcome(&applied.onion_services) {
            Ok(message) => conditions(&problems, &message, generation, now),
            Err(problem) => {
                problems.push(problem);
                conditions(&problems, "", generation, now)
            }
        }
    }
}

/*
 * ============================================================================
 * Reconciler
 * ============================================================================
 */
#[expect(
    clippy::too_many_lines,
    reason = "applies every child in sequence; kept flat on purpose"
)]
#[tracing::instrument(skip_all)]
async fn reconciler(object: Arc<TorIngress>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(TorIngress::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let annotations = Annotations::new();
    let labels = object.try_labels()?;

    let applied: Result<_, Failure> = async {
        // OnionBalance OnionKey
        let onion_balance_onion_key = reconcile_onion_balance_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            ),
            &object,
        )
        .await?;

        // OnionService OnionKeys
        let (onion_service_onion_keys, deprecated_onion_service_onion_keys) =
            reconcile_onion_service_onion_keys(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
            )
            .await?;

        let (onion_balance, onion_services) = if let Ok(onion_balance_onion_key) =
            &onion_balance_onion_key
            && let Ok(onion_service_onion_keys) = &onion_service_onion_keys
        {
            // OnionService OnionKeys: deletion
            reconcile_deprecated_onion_service_onion_keys(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                deprecated_onion_service_onion_keys,
            )
            .await?;

            // OnionServices
            let onion_services = reconcile_onion_services(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                onion_balance_onion_key,
            )
            .await?;

            // OnionBalance
            let onion_balance = reconcile_onion_balance(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                onion_service_onion_keys,
            )
            .await?;

            // HorizontalPodAutoscaler
            reconcile_horizontal_pod_autoscaler(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
            )
            .await?;

            (onion_balance, onion_services)
        } else {
            let onion_services = Api::<OnionService>::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            )
            .list(object.as_ref())
            .await
            .inspect_err(|error| tracing::warn!(%error, "failed to list the onion services"))
            .map_or(Vec::new(), |onion_services| onion_services.items);

            (None, onion_services)
        };

        Ok(Applied {
            onion_balance,
            onion_balance_onion_key,
            onion_service_onion_keys,
            onion_services,
        })
    }
    .await;

    let applied = match applied {
        Ok(applied) => Ok(applied),
        Err(failure) => {
            if failure.is_transient() && !ctx.error_backoff.should_report(object.as_ref()) {
                return Err(failure.error);
            }

            Err(failure)
        }
    };

    // TorIngress
    let state = State { applied };

    let reported = state.applied.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_tor_ingress(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            ),
            &ctx.recorder,
            &object,
            &state,
        )
        .await?;
    }

    if let Err(failure) = state.applied {
        return Err(failure.error);
    }

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_onion_balance_onion_key(
    api: &Api<OnionKey>,
    object: &TorIngress,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(&object.onion_balance_onion_key_name())
        .await
        .map_err(|error| Failure::new("OnionKey", &object.onion_balance_onion_key_name(), error))?;

    Ok(onion_key_outcome(
        &object.onion_balance_onion_key_name(),
        onion_key,
    ))
}

async fn reconcile_onion_service_onion_keys(
    api: &Api<OnionKey>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<(Result<HashMap<i32, OnionKey>, Problem>, Vec<OnionKey>), Failure> {
    let failed = |error| Failure::for_all("OnionKeys", error);
    let onion_keys = (0..object.onion_service_replicas())
        .map(|instance| {
            generate_onion_service_onion_key(object, annotations, labels, instance)
                .map(|key| (instance, key))
        })
        .collect::<Result<HashMap<_, _>>>()
        .map_err(failed)?;
    let (onion_keys, deprecated) = api.update(object, onion_keys).await.map_err(failed)?;

    let ordered: Vec<_> = onion_keys
        .iter()
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .cloned()
        .collect();

    Ok((
        onion_service_onion_keys_outcome(&ordered).map(|()| onion_keys),
        deprecated,
    ))
}

async fn reconcile_deprecated_onion_service_onion_keys(
    api: &Api<OnionKey>,
    object: &TorIngress,
    deprecated: Vec<OnionKey>,
) -> Result<(), Failure> {
    api.delete_many(object, deprecated)
        .await
        .map_err(|error| Failure::for_all("OnionKeys", error))
}

async fn reconcile_onion_services(
    api: &Api<OnionService>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    onion_balance_onion_key: &OnionKey,
) -> Result<Vec<OnionService>, Failure> {
    let failed = |error| Failure::for_all("OnionServices", error);
    let onion_services = (0..object.onion_service_replicas())
        .map(|instance| {
            generate_onion_service(
                object,
                annotations,
                labels,
                onion_balance_onion_key,
                instance,
            )
            .map(|svc| (instance, svc))
        })
        .collect::<Result<HashMap<_, _>>>()
        .map_err(failed)?;
    let onion_services = api.sync(object, onion_services).await.map_err(failed)?;
    Ok(onion_services
        .into_iter()
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect())
}

async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    onion_service_onion_keys: &HashMap<i32, OnionKey>,
) -> Result<Option<OnionBalance>, Failure> {
    let failed = |error| Failure::new("OnionBalance", &object.onion_balance_name(), error);
    let onion_balance =
        generate_onion_balance(object, annotations, labels, onion_service_onion_keys)
            .map_err(failed)?;
    let mut onion_balances = api
        .sync(object, [((), onion_balance)].into())
        .await
        .map_err(failed)?;
    Ok(onion_balances.remove(&()))
}

async fn reconcile_horizontal_pod_autoscaler(
    api: &Api<HorizontalPodAutoscaler>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<(), Failure> {
    let failed = |error| {
        Failure::new(
            "HorizontalPodAutoscaler",
            &object.horizontal_pod_autoscaler_name(),
            error,
        )
    };
    let resources: HashMap<(), _> = if let Some(horizontal_pod_autoscaler) =
        generate_horizontal_pod_autoscaler(object, annotations, labels).map_err(failed)?
    {
        let mut map = HashMap::with_capacity(1);
        map.insert((), horizontal_pod_autoscaler);
        map
    } else {
        HashMap::new()
    };

    api.sync(object, resources).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_tor_ingress(
    api: &Api<TorIngress>,
    recorder: &Recorder,
    object: &TorIngress,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let (available_replicas, replicas) = match &state.applied {
        Ok(applied) => (
            i32::try_from(applied.available_onion_services())
                .expect("onion service count cannot realistically exceed i32::MAX"),
            i32::try_from(applied.onion_services.len())
                .expect("onion service count cannot realistically exceed i32::MAX"),
        ),
        Err(_) => object.status.as_ref().map_or((0, 0), |status| {
            (status.available_replicas, status.replicas)
        }),
    };

    let status = TorIngressStatus {
        available_replicas,
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: if let Ok(Applied {
            onion_balance_onion_key: Ok(onion_key),
            ..
        }) = &state.applied
        {
            onion_key.hostname().as_ref().map(ToString::to_string)
        } else {
            object
                .status
                .as_ref()
                .and_then(|status| status.hostname.clone())
        },
        label_selector: object.try_label_selector::<OnionService>()?,
        observed_generation: object.meta().generation,
        replicas,
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}

fn generate_onion_balance(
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

fn generate_onion_service_onion_key(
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

fn generate_onion_service(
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

fn generate_horizontal_pod_autoscaler(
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
    use k8s_openapi::{
        apimachinery::pkg::apis::meta::v1::{Condition, Time},
        jiff::Timestamp,
    };

    use super::*;
    use crate::{
        onion_balance::OnionBalanceStatus, onion_key::OnionKeyStatus,
        onion_service::OnionServiceStatus,
    };

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            applied: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.",
                ),
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_key_not_found_and_onion_keys_pending_returns_ready_false_with_both_problems()
     {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Err(Problem::new(
                    Reason::OnionKeyNotFound,
                    "OnionKey \"shop-key\" was not found.",
                )),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionServicesPending,
                    "Waiting for OnionKey \"shop-0\" to be generated.",
                )),
                onion_services: vec![],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionKey \"shop-key\" was not found. Also: Waiting for OnionKey \"shop-0\" to be generated.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyNotFound".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionKey \"shop-key\" was not found. Also: Waiting for OnionKey \"shop-0\" to be generated.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyNotFound".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_balance_pending_with_ready_onion_services_returns_ready_unknown_with_both()
    {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(HashMap::new()),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionBalance \"shop\" is being created. 1 OnionService: 1 Ready."
                        .into(),
                    observed_generation: Some(3),
                    reason: "OnionBalancePending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionBalance \"shop\" is being created. 1 OnionService: 1 Ready."
                        .into(),
                    observed_generation: Some(3),
                    reason: "OnionBalancePending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_keys_pending_with_one_ready_onion_service_returns_the_still_serving_sentence_in_the_singular()
     {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionServicesPending,
                    "Waiting for OnionKey \"shop-2\" to be generated.",
                )),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 1 OnionService is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 1 OnionService is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_keys_pending_with_ready_onion_services_returns_the_still_serving_sentence()
    {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionServicesPending,
                    "Waiting for OnionKey \"shop-2\" to be generated.",
                )),
                onion_services: vec![
                    OnionService {
                        metadata: ObjectMeta {
                            generation: Some(1),
                            name: Some("shop-0".into()),
                            ..Default::default()
                        },
                        spec: OnionServiceSpec::default(),
                        status: Some(OnionServiceStatus {
                            conditions: vec![Condition {
                                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                                message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                                observed_generation: Some(1),
                                reason: "Ready".into(),
                                status: "True".into(),
                                type_: "Ready".into(),
                            }],
                            observed_generation: Some(1),
                            ..Default::default()
                        }),
                    },
                    OnionService {
                        metadata: ObjectMeta {
                            generation: Some(1),
                            name: Some("shop-1".into()),
                            ..Default::default()
                        },
                        spec: OnionServiceSpec::default(),
                        status: Some(OnionServiceStatus {
                            conditions: vec![Condition {
                                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                                message: "Deployment \"shop-1\" has 1/1 available replicas.".into(),
                                observed_generation: Some(1),
                                reason: "Ready".into(),
                                status: "True".into(),
                                type_: "Ready".into(),
                            }],
                            observed_generation: Some(1),
                            ..Default::default()
                        }),
                    },
                ],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 2 OnionServices are still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 2 OnionServices are still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_ready_onion_balance_and_onion_services_returns_ready_true() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: Some(OnionBalance {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop".into()),
                        ..Default::default()
                    },
                    spec: OnionBalanceSpec::default(),
                    status: Some(OnionBalanceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }),
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(HashMap::new()),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "1 OnionService: 1 Ready.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            },]
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_all_ready_returns_ok() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-1\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(actual, Ok(()));
    }

    #[test]
    fn onion_service_onion_keys_outcome_any_stalled_returns_onion_services_stalled() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Failed to reconcile Secret \"shop-1\": secrets \"shop-1\" is forbidden.".into(),
                        observed_generation: Some(1),
                        reason: "ApplyRejected".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    },
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Failed to reconcile Secret \"shop-1\": secrets \"shop-1\" is forbidden.".into(),
                        observed_generation: Some(1),
                        reason: "ApplyRejected".into(),
                        status: "True".into(),
                        type_: "Stalled".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesStalled,
                "OnionKey \"shop-1\" is stalled: Failed to reconcile Secret \"shop-1\": secrets \"shop-1\" is forbidden. OnionKey \"shop-0\" is not ready: Secret \"shop-0\" was not found."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_any_not_ready_returns_onion_services_not_ready() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-1\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesNotReady,
                "OnionKey \"shop-1\" is not ready: Secret \"shop-1\" was not found."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_more_failing_than_named_returns_and_n_more() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-1\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-2\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-3".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-3\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesNotReady,
                "OnionKey \"shop-0\" is not ready: Secret \"shop-0\" was not found. OnionKey \"shop-1\" is not ready: Secret \"shop-1\" was not found. OnionKey \"shop-2\" is not ready: Secret \"shop-2\" was not found. and 1 more."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_one_pending_returns_onion_services_pending_in_the_singular()
    {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesPending,
                "Waiting for OnionKey \"shop-1\" to be generated."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_more_pending_than_named_returns_and_n_more() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-3".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesPending,
                "Waiting for OnionKeys \"shop-0\", \"shop-1\", \"shop-2\" and 1 more to be generated."
            ))
        );
    }
}
