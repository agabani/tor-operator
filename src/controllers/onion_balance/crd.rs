use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    kubernetes::{
        DeploymentSettings, KubernetesResource, MetricsSettings, Object, RESOURCE_NAME_MAX_LENGTH,
        ResourceName, ResourceNameBuf, SecretSettings, Subset, TorrcSettings, TorrcTemplateEngine,
        resource_name_rule,
    },
    tor::Hostname,
};

/// The most `OnionServices` an `OnionBalance` can balance: it publishes 2 introduction points for
/// each, and tor clients reject an address with more than 20.
pub(crate) const MAX_ONION_SERVICES: u8 = 10;

/// The desired state of the `OnionBalance`.
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    doc = "Publishes several `OnionServices` under one onion address. A `TorIngress` creates one for you. More info: https://agabani.github.io/tor-operator/docs/custom_resource_definitions/onionbalance.html",
    group = "tor.agabani.co.uk",
    kind = "OnionBalance",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the OnionBalance", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the OnionBalance is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the OnionBalance is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    status = "OnionBalanceStatus",
    validation = resource_name_rule(RESOURCE_NAME_MAX_LENGTH),
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceSpec {
    /// The Deployment that the operator creates.
    pub deployment: Option<OnionBalanceSpecDeployment>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// The `OnionKey` of the address to publish.
    pub onion_key: OnionBalanceSpecOnionKey,

    /// The `OnionServices` to balance, from 1 to 10.
    #[schemars(length(min = 1, max = MAX_ONION_SERVICES))]
    pub onion_services: Vec<OnionBalanceSpecOnionService>,

    /// The Secret that the operator creates for tor's and Onion Balance's configuration.
    pub secret: Option<OnionBalanceSpecSecret>,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceSpecDeployment {
    /// Its name.
    ///
    /// Default: the name of the `OnionBalance`
    pub name: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceSpecOnionKey {
    /// The name of the `OnionKey`.
    pub name: ResourceNameBuf,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceSpecOnionService {
    /// The `OnionService`'s key.
    pub onion_key: OnionBalanceSpecOnionServiceOnionKey,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceSpecOnionServiceOnionKey {
    /// The `OnionService`'s onion address.
    pub hostname: Hostname,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceSpecSecret {
    /// Its name.
    ///
    /// Default: the name of the `OnionBalance`, then `-onionbalance`
    pub name: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: SecretSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionBalanceStatus {
    /// The state of the `OnionBalance`: `Ready`, with `Reconciling` or `Stalled` while it is not ready.
    ///
    /// The reasons, and what to do about each: <https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html>
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(transform = crate::kubernetes::schema::kubernetes_type)]
    pub conditions: Vec<Condition>,

    /// The onion address being served.
    ///
    /// Set once the `OnionKey` is ready, and kept while it is not.
    pub hostname: Option<String>,

    /// The `metadata.generation` that this status describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// Only for rolling back to 1.1, which needs it.
    pub onion_services: i32,
}

impl OnionBalance {
    pub(crate) fn deployment(&self) -> &DeploymentSettings {
        self.spec
            .deployment
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn deployment_name(&self) -> ResourceName<'_> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_key_name(&self) -> ResourceName<'_> {
        ResourceName::from(&self.spec.onion_key.name)
    }

    pub(crate) fn metrics_enabled(&self) -> bool {
        self.spec.metrics.as_ref().is_some_and(|f| f.enabled)
    }

    pub(crate) fn secret(&self) -> &SecretSettings {
        self.spec.secret.as_ref().map_or_default(|f| &f.settings)
    }

    pub(crate) fn secret_name(&self) -> ResourceNameBuf {
        self.spec
            .secret
            .as_ref()
            .and_then(|f| f.name.clone())
            .map_or_else(|| self.default_secret_name(), Into::into)
    }

    pub(crate) fn torrc_template(&self) -> Option<&str> {
        self.spec
            .torrc
            .as_ref()
            .and_then(|f| f.template.as_ref())
            .map(String::as_str)
    }

    pub(crate) fn torrc_template_engine(&self) -> TorrcTemplateEngine {
        self.spec
            .torrc
            .as_ref()
            .map_or_default(|f| f.template_engine)
    }
}

impl KubernetesResource for OnionBalance {
    type Spec = OnionBalanceSpec;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl Object for OnionBalance {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str = "onion-balance";

    type Status = OnionBalanceStatus;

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

impl Subset for OnionBalanceSpec {
    fn is_subset(&self, superset: &Self) -> bool {
        self == superset
    }
}
