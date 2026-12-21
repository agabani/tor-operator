use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    kubernetes::{
        KubernetesResource, Object, RESOURCE_NAME_MAX_LENGTH, ResourceName, ResourceNameBuf,
        Subset, resource_name_rule,
    },
    tor::{Hostname, KeyId},
};

/// The desired state of the `OnionKey`.
#[derive(
    CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq,
)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    doc = "Holds the key of an onion address, in a Secret. More info: https://agabani.github.io/tor-operator/docs/custom_resource_definitions/onionkey.html",
    group = "tor.agabani.co.uk",
    kind = "OnionKey",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the OnionKey", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"Auto Generated", "type":"boolean", "description":"Whether the operator generates the key", "jsonPath":".spec.autoGenerate"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the OnionKey is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the OnionKey is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    status = "OnionKeyStatus",
    validation = resource_name_rule(RESOURCE_NAME_MAX_LENGTH),
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("x-kubernetes-validations" = [{
    "message": "secret.annotations and secret.labels are for a Secret that the operator generates, with autoGenerate",
    "rule": "self.autoGenerate || (!has(self.secret.annotations) && !has(self.secret.labels))"
}]))]
pub(crate) struct OnionKeySpec {
    /// Whether the operator generates the key, for a test address.
    ///
    /// A missing or malformed secret key is then replaced by a new one, which changes the address for good.
    ///
    /// Default: `false`, where the Secret holds your own key
    #[serde(default)]
    pub auto_generate: bool,

    /// The Secret that holds the key.
    pub secret: OnionKeySpecSecret,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionKeySpecSecret {
    /// Annotations of the Secret, when the operator generates it.
    pub annotations: Option<BTreeMap<String, String>>,

    /// Labels of the Secret, when the operator generates it.
    pub labels: Option<BTreeMap<String, String>>,

    /// The name of the Secret, with the entries `hostname`, `hs_ed25519_public_key` and `hs_ed25519_secret_key`.
    pub name: ResourceNameBuf,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionKeyStatus {
    /// Only for rolling back to 1.1, which needs it.
    pub auto_generated: bool,

    /// The state of the `OnionKey`: `Ready`, with `Reconciling` or `Stalled` while it is not ready.
    ///
    /// The reasons, and what to do about each: <https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html>
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(transform = crate::kubernetes::schema::kubernetes_type)]
    pub conditions: Vec<Condition>,

    /// The key's onion address.
    ///
    /// Present only while `Ready` is `True`.
    pub hostname: Option<Hostname>,

    /// Identifies the key without revealing it or its onion address, and changes with the key.
    ///
    /// Present only while `Ready` is `True`.
    pub key_id: Option<KeyId>,

    /// The `metadata.generation` that this status describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
}

impl OnionKey {
    pub(crate) fn auto_generate(&self) -> bool {
        self.spec.auto_generate
    }

    pub(crate) fn hostname(&self) -> Option<&Hostname> {
        self.status
            .as_ref()
            .and_then(|status| status.hostname.as_ref())
    }

    pub(crate) fn key_id(&self) -> Option<&KeyId> {
        self.status
            .as_ref()
            .and_then(|status| status.key_id.as_ref())
    }

    pub(crate) fn secret_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.secret.annotations.as_ref()
    }

    pub(crate) fn secret_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.secret.labels.as_ref()
    }

    pub(crate) fn secret_name(&self) -> ResourceName<'_> {
        ResourceName::from(&self.spec.secret.name)
    }
}

impl KubernetesResource for OnionKey {
    type Spec = OnionKeySpec;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl Object for OnionKey {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str = "onion-key";

    type Status = OnionKeyStatus;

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

impl Subset for OnionKeySpec {
    fn is_subset(&self, superset: &Self) -> bool {
        self == superset
    }
}
