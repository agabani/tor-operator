use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    controllers::onion_balance::MAX_ONION_SERVICES,
    kubernetes::{
        DeploymentSettings, HorizontalPodAutoscalerSettings, KubernetesResource, MIN_REPLICAS_RULE,
        MetricsSettings, NAME_MAX_LENGTH, Object, RESOURCE_NAME_MAX_LENGTH, ResourceName,
        ResourceNameBuf, SecretSettings, TorrcSettings, resource_name_rule,
    },
};

/// The most characters that a prefix's name adds: a `-` and the number of the last instance.
const INSTANCE_SUFFIX_MAX_LENGTH: u32 = 1 + (MAX_ONION_SERVICES - 1).ilog10() + 1;

/// The longest prefix of names of most kinds.
const NAME_PREFIX_MAX_LENGTH: u32 = NAME_MAX_LENGTH - INSTANCE_SUFFIX_MAX_LENGTH;

/// The longest prefix of names of custom resources, which is also the longest name of a
/// `TorIngress`, the default prefix.
const RESOURCE_NAME_PREFIX_MAX_LENGTH: u32 = RESOURCE_NAME_MAX_LENGTH - INSTANCE_SUFFIX_MAX_LENGTH;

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
    validation = resource_name_rule(RESOURCE_NAME_PREFIX_MAX_LENGTH),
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
#[schemars(extend("x-kubernetes-validations" = [{
    "message": "minReplicas must not be more than maxReplicas",
    "rule": MIN_REPLICAS_RULE
}]))]
pub(crate) struct TorIngressSpecHorizontalPodAutoscaler {
    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    pub name: Option<ResourceNameBuf>,

    /// The most `OnionServices` to scale up to, at most 10, and not less than `minReplicas`.
    #[schemars(range(min = 1, max = MAX_ONION_SERVICES))]
    pub max_replicas: i32,

    #[serde(flatten)]
    pub settings: HorizontalPodAutoscalerSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalance {
    /// Annotations of the `OnionBalance`.
    pub annotations: Option<BTreeMap<String, String>>,

    /// The Deployment that the operator creates for the `OnionBalance`.
    pub deployment: Option<TorIngressSpecOnionBalanceDeployment>,

    /// Labels of the `OnionBalance`.
    pub labels: Option<BTreeMap<String, String>>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    #[schemars(length(max = RESOURCE_NAME_MAX_LENGTH))]
    pub name: Option<ResourceNameBuf>,

    /// The `OnionKey` of the address to publish. Create it yourself.
    pub onion_key: TorIngressSpecOnionBalanceOnionKey,

    /// The Secret that the operator creates for the `OnionBalance`'s configuration.
    pub secret: Option<TorIngressSpecOnionBalanceSecret>,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalanceDeployment {
    /// Its name.
    ///
    /// Default: the name of the `TorIngress`
    pub name: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalanceOnionKey {
    /// The name of the `OnionKey`.
    pub name: ResourceNameBuf,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionBalanceSecret {
    /// Its name.
    ///
    /// Default: the name of the `OnionBalance`, then `-onionbalance`
    pub name: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: SecretSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionService {
    /// Annotations of each `OnionService`.
    pub annotations: Option<BTreeMap<String, String>>,

    /// The Deployment that the operator creates for each `OnionService`.
    pub deployment: Option<TorIngressSpecOnionServiceDeployment>,

    /// Labels of each `OnionService`.
    pub labels: Option<BTreeMap<String, String>>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    #[schemars(length(max = RESOURCE_NAME_PREFIX_MAX_LENGTH))]
    pub name_prefix: Option<ResourceNameBuf>,

    /// The `OnionKey` that the operator generates for each `OnionService`.
    pub onion_key: Option<TorIngressSpecOnionServiceOnionKey>,

    /// The ports of the onion address.
    #[schemars(length(min = 1))]
    pub ports: Vec<TorIngressSpecOnionServicePort>,

    /// The number of `OnionServices`, from 1 to 10.
    ///
    /// Default: 3
    #[schemars(range(min = 1, max = MAX_ONION_SERVICES))]
    #[serde(default = "default_onion_service_replicas")]
    pub replicas: i32,

    /// The Secret that the operator creates for each `OnionService`'s configuration.
    pub secret: Option<TorIngressSpecOnionServiceSecret>,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

fn default_onion_service_replicas() -> i32 {
    3
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceDeployment {
    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    #[schemars(length(max = NAME_PREFIX_MAX_LENGTH))]
    pub name_prefix: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceOnionKey {
    /// Annotations of each `OnionService`'s `OnionKey`.
    pub annotations: Option<BTreeMap<String, String>>,

    /// Labels of each `OnionService`'s `OnionKey`.
    pub labels: Option<BTreeMap<String, String>>,

    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    #[schemars(length(max = RESOURCE_NAME_PREFIX_MAX_LENGTH))]
    pub name_prefix: Option<ResourceNameBuf>,

    /// The Secret that holds the key.
    pub secret: Option<TorIngressSpecOnionServiceOnionKeySecret>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceOnionKeySecret {
    /// Annotations of the Secret of each `OnionService`'s key.
    pub annotations: Option<BTreeMap<String, String>>,

    /// Labels of the Secret of each `OnionService`'s key.
    pub labels: Option<BTreeMap<String, String>>,

    /// The start of each name, before `-` and a number.
    ///
    /// Default: the name of the `TorIngress`
    #[schemars(length(max = NAME_PREFIX_MAX_LENGTH))]
    pub name_prefix: Option<ResourceNameBuf>,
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

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorIngressSpecOnionServiceSecret {
    /// The start of each name, before `-` and a number.
    ///
    /// Default: each name is the name of its `OnionService`, then `-onionservice`
    #[schemars(length(max = NAME_PREFIX_MAX_LENGTH))]
    pub name_prefix: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: SecretSettings,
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
    #[schemars(transform = crate::kubernetes::schema::kubernetes_type)]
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
    pub(crate) fn onion_balance_deployment(&self) -> &DeploymentSettings {
        self.spec
            .onion_balance
            .deployment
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

    pub(crate) fn onion_balance_secret(&self) -> &SecretSettings {
        self.spec
            .onion_balance
            .secret
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn onion_balance_secret_name(&self) -> Option<ResourceNameBuf> {
        self.spec
            .onion_balance
            .secret
            .as_ref()
            .and_then(|f| f.name.clone())
    }

    pub(crate) fn onion_balance_torrc(&self) -> Option<&TorrcSettings> {
        self.spec.onion_balance.torrc.as_ref()
    }

    pub(crate) fn onion_service_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.onion_service.annotations.as_ref()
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

    pub(crate) fn onion_service_secret(&self) -> &SecretSettings {
        self.spec
            .onion_service
            .secret
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn onion_service_secret_name(&self, instance: i32) -> Option<ResourceNameBuf> {
        self.spec
            .onion_service
            .secret
            .as_ref()
            .and_then(|f| f.name_prefix.as_ref())
            .map(|prefix| format!("{prefix}-{instance}").into())
    }

    pub(crate) fn onion_service_torrc(&self) -> Option<&TorrcSettings> {
        self.spec.onion_service.torrc.as_ref()
    }
}

impl KubernetesResource for TorIngress {}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onion_service_spec_replicas_unset_returns_default() {
        // Arrange
        let value = serde_json::json!({ "ports": [] });

        // Act
        let actual: TorIngressSpecOnionService = serde_json::from_value(value).unwrap();

        // Assert
        assert_eq!(actual.replicas, 3);
    }
}
