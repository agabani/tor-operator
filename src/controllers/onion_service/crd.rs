use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    kubernetes::{
        ConfigMapSettings, DeploymentSettings, KubernetesResource, MetricsSettings, Object,
        ResourceName, Subset, TorrcSettings, TorrcTemplateEngine,
    },
    tor::Hostname,
};

/// The desired state of the `OnionService`.
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    doc = "Publishes a service at an onion address, from a single tor instance. For a highly available address, use a `TorIngress`. More info: https://agabani.github.io/tor-operator/docs/custom_resource_definitions/onionservice.html",
    group = "tor.agabani.co.uk",
    kind = "OnionService",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the OnionService", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"OnionBalance Hostname", "type":"string", "description":"The hostname of the OnionBalance", "jsonPath":".spec.onionBalance.onionKey.hostname"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the OnionService is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the OnionService is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    status = "OnionServiceStatus",
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpec {
    /// The `ConfigMap` that the operator creates.
    pub config_map: Option<OnionServiceSpecConfigMap>,

    /// The Deployment that the operator creates.
    pub deployment: Option<OnionServiceSpecDeployment>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// The `OnionBalance` that publishes this `OnionService`.
    ///
    /// Unset for an `OnionService` published on its own.
    pub onion_balance: Option<OnionServiceSpecOnionBalance>,

    /// The `OnionKey` of the address to publish.
    pub onion_key: OnionServiceSpecOnionKey,

    /// The ports of the onion address.
    #[schemars(length(min = 1))]
    pub ports: Vec<OnionServiceSpecHiddenServicePort>,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpecConfigMap {
    /// Its name.
    ///
    /// Default: the name of the `OnionService`
    pub name: Option<String>,

    #[serde(flatten)]
    pub settings: ConfigMapSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpecDeployment {
    /// Its name.
    ///
    /// Default: the name of the `OnionService`
    pub name: Option<String>,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpecOnionBalance {
    /// The `OnionBalance`'s key.
    pub onion_key: OnionServiceSpecOnionBalanceOnionKey,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpecOnionBalanceOnionKey {
    /// The `OnionBalance`'s onion address.
    ///
    /// Example: `abcdefg.onion`
    #[schemars(regex(pattern = r"^[a-zA-Z2-7]{56}\.onion$"))]
    pub hostname: Hostname,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpecOnionKey {
    /// The name of the `OnionKey`.
    pub name: String,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnionServiceSpecHiddenServicePort {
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
pub(crate) struct OnionServiceStatus {
    /// The state of the `OnionService`: `Ready`, with `Reconciling` or `Stalled` while it is not ready.
    ///
    /// The reasons, and what to do about each: <https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html>
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,

    /// The onion address being served.
    ///
    /// Set once the `OnionKey` is ready, and kept while it is not.
    pub hostname: Option<String>,

    /// The `metadata.generation` that this status describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
}

impl OnionService {
    pub(crate) fn config_map(&self) -> &ConfigMapSettings {
        self.spec
            .config_map
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn deployment(&self) -> &DeploymentSettings {
        self.spec
            .deployment
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    pub(crate) fn config_map_name(&self) -> ResourceName<'_> {
        self.spec
            .config_map
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn deployment_name(&self) -> ResourceName<'_> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn onion_balanced(&self) -> bool {
        self.spec.onion_balance.is_some()
    }

    pub(crate) fn onion_balance_onion_key_hostname(&self) -> Option<&Hostname> {
        self.spec
            .onion_balance
            .as_ref()
            .map(|onion_balance| &onion_balance.onion_key.hostname)
    }

    pub(crate) fn onion_key_name(&self) -> ResourceName<'_> {
        ResourceName::from(&self.spec.onion_key.name)
    }

    pub(crate) fn ports(&self) -> &[OnionServiceSpecHiddenServicePort] {
        &self.spec.ports
    }

    pub(crate) fn metrics_enabled(&self) -> bool {
        self.spec.metrics.as_ref().is_some_and(|f| f.enabled)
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

impl KubernetesResource for OnionService {
    type Spec = OnionServiceSpec;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl Object for OnionService {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str = "onion-service";

    type Status = OnionServiceStatus;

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

impl Subset for OnionServiceSpec {
    fn is_subset(&self, superset: &Self) -> bool {
        self == superset
    }
}
