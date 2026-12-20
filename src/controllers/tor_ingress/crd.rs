use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    controllers::onion_balance::MAX_ONION_SERVICES,
    kubernetes::{
        ConfigMapSettings, DeploymentSettings, HorizontalPodAutoscalerSettings, KubernetesResource,
        MetricsSettings, Object, ResourceName, ResourceNameBuf, TorrcSettings,
    },
};

/// The desired state of the `TorIngress`.
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    doc = "Publishes a service at an onion address, from several `OnionServices` behind an `OnionBalance`. More info: https://agabani.github.io/tor-operator/docs/custom_resource_definitions/toringress.html",
    group = "tor.agabani.co.uk",
    kind = "TorIngress",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the TorIngress", "jsonPath":".status.hostname"}"#,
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
pub(crate) struct TorIngressSpec {
    /// A `HorizontalPodAutoscaler` that scales the `OnionServices`.
    pub horizontal_pod_autoscaler: Option<TorIngressSpecHorizontalPodAutoscaler>,

    /// The `OnionBalance`, which publishes the address.
    pub onion_balance: TorIngressSpecOnionBalance,

    /// The `OnionServices`, which send the traffic to your service.
    pub onion_service: TorIngressSpecOnionService,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecHorizontalPodAutoscaler {
    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    pub name: Option<String>,

    /// The most `OnionServices` to scale up to, at most 10, and not less than `minReplicas`.
    #[schemars(range(min = 1, max = MAX_ONION_SERVICES))]
    pub max_replicas: i32,

    #[serde(flatten)]
    pub settings: HorizontalPodAutoscalerSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalance {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// The `ConfigMap` that the operator creates for the `OnionBalance`.
    pub config_map: Option<TorIngressSpecOnionBalanceConfigMap>,

    /// The Deployment that the operator creates for the `OnionBalance`.
    pub deployment: Option<TorIngressSpecOnionBalanceDeployment>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    pub name: Option<String>,

    /// The `OnionKey` of the address to publish. Create it yourself.
    pub onion_key: TorIngressSpecOnionBalanceOnionKey,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalanceConfigMap {
    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    pub name: Option<String>,

    #[serde(flatten)]
    pub settings: ConfigMapSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalanceDeployment {
    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    pub name: Option<String>,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalanceOnionKey {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// The name of the `OnionKey`.
    pub name: String,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionService {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// The `ConfigMap` that the operator creates for each `OnionService`.
    pub config_map: Option<TorIngressSpecOnionServiceConfigMap>,

    /// The Deployment that the operator creates for each `OnionService`.
    pub deployment: Option<TorIngressSpecOnionServiceDeployment>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    pub name_prefix: Option<String>,

    /// The `OnionKey` that the operator generates for each `OnionService`.
    pub onion_key: Option<TorIngressSpecOnionServiceOnionKey>,

    /// The ports of the onion address.
    #[schemars(length(min = 1))]
    pub ports: Vec<TorIngressSpecOnionServicePort>,

    /// The number of `OnionServices`, at most 10.
    #[schemars(range(min = 0, max = MAX_ONION_SERVICES))]
    #[serde(default = "default_onion_service_replicas")]
    pub replicas: i32,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

fn default_onion_service_replicas() -> i32 {
    3
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceConfigMap {
    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    pub name_prefix: Option<String>,

    #[serde(flatten)]
    pub settings: ConfigMapSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceDeployment {
    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    pub name_prefix: Option<String>,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceOnionKey {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    pub name_prefix: Option<String>,

    /// The Secret that holds the key.
    pub secret: Option<TorIngressSpecOnionServiceOnionKeySecret>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceOnionKeySecret {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    pub name_prefix: Option<String>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServicePort {
    /// Where to send the traffic, as `host:port`.
    ///
    /// Example: `example:80`
    #[schemars(length(min = 1))]
    pub target: String,

    /// The port on the onion address.
    ///
    /// Example: `80`
    #[schemars(range(min = 1, max = 65535))]
    pub virtport: i32,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressStatus {
    /// The number of `OnionServices` that are `Ready`.
    #[serde(default)]
    pub available_replicas: i32,

    /// The state of the `TorIngress`: `Ready`, with `Reconciling` or `Stalled` while it is not ready.
    ///
    /// The reasons, and what to do about each: <https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html>
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,

    /// The onion address being served.
    ///
    /// Set once the `OnionBalance`'s `OnionKey` is ready, and kept while it is not.
    pub hostname: Option<String>,

    /// The label selector that a `HorizontalPodAutoscaler` finds the pods by.
    #[serde(default)]
    pub label_selector: String,

    /// The `metadata.generation` that this status describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// The number of `OnionServices` that exist.
    pub replicas: i32,
}

impl TorIngress {
    pub(crate) fn onion_balance_config_map(&self) -> &ConfigMapSettings {
        self.spec
            .onion_balance
            .config_map
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn onion_balance_deployment(&self) -> &DeploymentSettings {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn onion_service_config_map(&self) -> &ConfigMapSettings {
        self.spec
            .onion_service
            .config_map
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn onion_service_deployment(&self) -> &DeploymentSettings {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn horizontal_pod_autoscaler_name(&self) -> ResourceName<'_> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_balance_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.onion_balance.annotations.as_ref()
    }

    pub(crate) fn onion_balance_config_map_name(&self) -> ResourceName<'_> {
        self.spec
            .onion_balance
            .config_map
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_balance_deployment_name(&self) -> ResourceName<'_> {
        self.spec
            .onion_balance
            .deployment
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_balance_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.onion_balance.labels.as_ref()
    }

    pub(crate) fn onion_balance_name(&self) -> ResourceName<'_> {
        self.spec
            .onion_balance
            .name
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_balance_onion_key_name(&self) -> ResourceName<'_> {
        ResourceName::from(&self.spec.onion_balance.onion_key.name)
    }

    pub(crate) fn onion_balance_metrics(&self) -> Option<&MetricsSettings> {
        self.spec.onion_balance.metrics.as_ref()
    }

    pub(crate) fn onion_balance_torrc(&self) -> Option<&TorrcSettings> {
        self.spec.onion_balance.torrc.as_ref()
    }

    pub(crate) fn onion_service_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.onion_service.annotations.as_ref()
    }

    pub(crate) fn onion_service_config_map_name(&self, instance: i32) -> ResourceNameBuf {
        format!("{}-{instance}", self.onion_service_config_map_name_prefix()).into()
    }

    pub(crate) fn onion_service_config_map_name_prefix(&self) -> ResourceName<'_> {
        self.spec
            .onion_service
            .config_map
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_service_deployment_name(&self, instance: i32) -> ResourceNameBuf {
        format!("{}-{instance}", self.onion_service_deployment_name_prefix()).into()
    }

    pub(crate) fn onion_service_deployment_name_prefix(&self) -> ResourceName<'_> {
        self.spec
            .onion_service
            .deployment
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_service_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.onion_service.labels.as_ref()
    }

    pub(crate) fn onion_service_name(&self, instance: i32) -> ResourceNameBuf {
        format!("{}-{instance}", self.onion_service_name_prefix()).into()
    }

    pub(crate) fn onion_service_name_prefix(&self) -> ResourceName<'_> {
        self.spec
            .onion_service
            .name_prefix
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_service_onion_key_name(&self, instance: i32) -> ResourceNameBuf {
        format!("{}-{instance}", self.onion_service_onion_key_name_prefix()).into()
    }

    pub(crate) fn onion_service_onion_key_name_prefix(&self) -> ResourceName<'_> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_service_onion_key_secret_name_prefix(&self) -> ResourceName<'_> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.secret.as_ref())
            .and_then(|f| f.name_prefix.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_service_onion_key_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
    }

    pub(crate) fn onion_service_onion_key_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.labels.as_ref())
    }

    pub(crate) fn onion_service_onion_key_secret_annotations(
        &self,
    ) -> Option<&BTreeMap<String, String>> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.secret.as_ref())
            .and_then(|f| f.annotations.as_ref())
    }

    pub(crate) fn onion_service_onion_key_secret_labels(
        &self,
    ) -> Option<&BTreeMap<String, String>> {
        self.spec
            .onion_service
            .onion_key
            .as_ref()
            .and_then(|f| f.secret.as_ref())
            .and_then(|f| f.labels.as_ref())
    }

    pub(crate) fn onion_service_onion_key_secret_name(&self, instance: i32) -> ResourceNameBuf {
        format!(
            "{}-{instance}",
            self.onion_service_onion_key_secret_name_prefix()
        )
        .into()
    }

    pub(crate) fn onion_service_replicas(&self) -> i32 {
        self.spec.onion_service.replicas
    }

    pub(crate) fn onion_service_metrics(&self) -> Option<&MetricsSettings> {
        self.spec.onion_service.metrics.as_ref()
    }

    pub(crate) fn onion_service_torrc(&self) -> Option<&TorrcSettings> {
        self.spec.onion_service.torrc.as_ref()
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

    fn observed_generation(&self) -> Option<i64> {
        self.status
            .as_ref()
            .and_then(|status| status.observed_generation)
    }

    fn status(&self) -> Option<&Self::Status> {
        self.status.as_ref()
    }
}
