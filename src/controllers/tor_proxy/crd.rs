use std::collections::BTreeMap;

use k8s_openapi::{
    api::autoscaling::v2::{HorizontalPodAutoscalerBehavior, MetricSpec},
    apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
    apimachinery::pkg::apis::meta::v1::Condition,
};
use kube::{CustomResource, CustomResourceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kubernetes::{
    ConfigMapSettings, DeploymentSettings, Object, Resource as KubernetesResource, ResourceName,
    Torrc as KubernetesTorrc, TorrcTemplateEngine,
};

/// # `TorProxy`
///
/// A `TorProxy` is collection of `Tor` clients load balanced by a `Service`.
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    group = "tor.agabani.co.uk",
    kind = "TorProxy",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the tor proxy", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"Replicas", "type":"number", "description":"Number of pods", "jsonPath":".status.replicas"}"#,
    printcolumn = r#"{"name":"Available", "type":"number", "description":"Number of available pods", "jsonPath":".status.availableReplicas"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the TorProxy is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the TorProxy is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    scale = r#"{"specReplicasPath":".spec.deployment.replicas", "statusReplicasPath":".status.replicas", "labelSelectorPath":".status.labelSelector"}"#,
    status = "TorProxyStatus",
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpec {
    /// Config Map settings.
    pub config_map: Option<TorProxySpecConfigMap>,

    /// Deployment settings.
    pub deployment: Option<TorProxySpecDeployment>,

    /// `HorizontalPodAutoscaler` settings.
    pub horizontal_pod_autoscaler: Option<TorProxyHorizontalPodAutoscaler>,

    /// Service settings.
    pub service: TorProxySpecService,

    /// Tor torrc settings.
    pub torrc: Option<KubernetesTorrc>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecConfigMap {
    /// Name of the Config Map.
    ///
    /// Default: name of the `TorProxy`
    pub name: Option<String>,

    #[serde(flatten)]
    pub settings: ConfigMapSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecDeployment {
    /// Name of the Deployment.
    ///
    /// Default: name of the `TorProxy`
    pub name: Option<String>,

    /// Number of replicas.
    #[serde(default = "default_deployment_replicas")]
    pub replicas: i32,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

fn default_deployment_replicas() -> i32 {
    3
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxyHorizontalPodAutoscaler {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// behavior configures the scaling behavior of the target in both Up and Down directions (scaleUp and scaleDown fields respectively). If not set, the default `HPAScalingRules` for scale up and scale down are used.
    pub behavior: Option<HorizontalPodAutoscalerBehavior>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the `HorizontalPodAutoscaler`.
    ///
    /// Default: name of the `TorProxy`
    pub name: Option<String>,

    /// maxReplicas is the upper limit for the number of replicas to which the autoscaler can scale up. It cannot be less that minReplicas.
    pub max_replicas: i32,

    /// metrics contains the specifications for which to use to calculate the desired replica count (the maximum replica count across all metrics will be used).  The desired replica count is calculated multiplying the ratio between the target value and the current value by the current number of pods.  Ergo, metrics used must decrease as the pod count is increased, and vice-versa.  See the individual metric source types for more information about how each type of metric must respond. If not set, the default metric will be set to 80% average CPU utilization.
    pub metrics: Option<Vec<MetricSpec>>,

    /// minReplicas is the lower limit for the number of replicas to which the autoscaler can scale down.  It defaults to 1 pod.  minReplicas is allowed to be 0 if the alpha feature gate `HPAScaleToZero` is enabled and at least one Object or External metric is configured.  Scaling is active as long as at least one metric value is available.
    pub min_replicas: Option<i32>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecService {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the Service.
    ///
    /// Default: name of the `TorProxy`
    pub name: Option<String>,

    /// The list of ports that are exposed by this service. More info: <https://kubernetes.io/docs/concepts/services-networking/service/#virtual-ips-and-service-proxies>
    pub ports: Vec<TorProxySpecServicePort>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecServicePort {
    /// The name of this port within the service. This must be a `DNS_LABEL`. All ports within a `ServiceSpec` must have unique names. When considering the endpoints for a Service, this must match the 'name' field in the `EndpointPort`.
    pub name: String,

    /// The port that will be exposed by this service.
    pub port: i32,

    /// The IP protocol for this port. Supports "`HTTP_TUNNEL`", "SOCKS".
    pub protocol: TorProxySpecServicePortProtocol,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TorProxySpecServicePortProtocol {
    HttpTunnel,
    Socks,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxyStatus {
    /// Number of available pods, from the `Deployment`'s `status.availableReplicas`.
    #[serde(default)]
    pub available_replicas: i32,

    /// Conditions describing the state of the `TorProxy`.
    ///
    /// `Ready` is always present. `Reconciling` and `Stalled` are present only
    /// when `True`.
    ///
    /// - `Ready=True`: ready.
    /// - `Ready=Unknown`, `Reconciling=True`: progressing; expected to finish
    ///   by itself. Reasons: `RolloutInProgress`, `WaitingForReplicas`.
    /// - `Ready=False`, `Reconciling=True`: blocked; retrying, may clear without
    ///   a change. Reasons: `ReplicaFailure`, `Unavailable`, `ReconcileError`.
    /// - `Ready=False`, `Stalled=True`: stalled; needs a change. Reasons:
    ///   `NoPortsConfigured`, `TorrcTemplateInvalid`, `ApplyRejected`, `NameConflict`,
    ///   `ProgressDeadlineExceeded`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,

    /// The name of the Service to connect to.
    ///
    /// Set once the Service is applied, and kept while it is not.
    pub hostname: Option<String>,

    /// Label selector the Horizontal Pod Autoscaler will use to collect metrics.
    #[serde(default)]
    pub label_selector: String,

    /// The `metadata.generation` this status was computed from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// Number of pods, from the `Deployment`'s `status.replicas`.
    pub replicas: i32,
}

impl TorProxy {
    #[must_use]
    fn default_name(&self) -> ResourceName<'_> {
        self.metadata
            .name
            .as_ref()
            .map(Into::into)
            .expect(".metadata.name is always set on a live resource")
    }

    #[must_use]
    pub fn config_map(&self) -> &ConfigMapSettings {
        self.spec
            .config_map
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    #[must_use]
    pub fn deployment(&self) -> &DeploymentSettings {
        self.spec
            .deployment
            .as_ref()
            .map_or_default(|f| &f.settings)
    }

    #[must_use]
    pub fn config_map_name(&self) -> ResourceName<'_> {
        self.spec
            .config_map
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn deployment_name(&self) -> ResourceName<'_> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn deployment_replicas(&self) -> i32 {
        self.spec
            .deployment
            .as_ref()
            .map_or_else(default_deployment_replicas, |f| f.replicas)
    }

    #[must_use]
    pub fn horizontal_pod_autoscaler_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
    }

    #[must_use]
    pub fn horizontal_pod_autoscaler_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.labels.as_ref())
    }

    #[must_use]
    pub fn horizontal_pod_autoscaler_name(&self) -> ResourceName<'_> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn service_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.service.annotations.as_ref()
    }

    #[must_use]
    pub fn service_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.service.labels.as_ref()
    }

    #[must_use]
    pub fn service_name(&self) -> ResourceName<'_> {
        self.spec
            .service
            .name
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub fn service_ports_http_tunnel(&self) -> impl Iterator<Item = &TorProxySpecServicePort> {
        self.spec
            .service
            .ports
            .iter()
            .filter(|port| port.protocol == TorProxySpecServicePortProtocol::HttpTunnel)
    }

    pub fn service_ports_socks(&self) -> impl Iterator<Item = &TorProxySpecServicePort> {
        self.spec
            .service
            .ports
            .iter()
            .filter(|port| port.protocol == TorProxySpecServicePortProtocol::Socks)
    }

    #[must_use]
    pub fn torrc_template(&self) -> Option<&str> {
        self.spec
            .torrc
            .as_ref()
            .and_then(|f| f.template.as_ref())
            .map(String::as_str)
    }

    #[must_use]
    pub fn torrc_template_engine(&self) -> TorrcTemplateEngine {
        self.spec
            .torrc
            .as_ref()
            .map_or_default(|f| f.template_engine)
    }

    #[must_use]
    pub fn status_conditions(&self) -> &[Condition] {
        self.status
            .as_ref()
            .map_or(&[], |status| &status.conditions)
    }
}

impl KubernetesResource for TorProxy {
    type Spec = TorProxySpec;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl Object for TorProxy {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str = "tor-proxy";

    type Status = TorProxyStatus;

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
    TorProxy::crd()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_spec_replicas_unset_returns_default() {
        // Arrange
        let value = serde_json::json!({ "name": "proxy" });

        // Act
        let actual: TorProxySpecDeployment = serde_json::from_value(value).unwrap();

        // Assert
        assert_eq!(actual.replicas, 3);
    }

    #[test]
    fn deployment_spec_settings_set_returns_settings() {
        // Arrange
        let value = serde_json::json!({
            "containers": [{
                "name": "tor",
                "readinessProbe": { "tcpSocket": { "port": 9050 } },
                "resources": { "limits": { "cpu": "500m", "memory": "128Mi" } }
            }],
            "labels": { "app": "proxy" },
            "name": "proxy",
            "replicas": 2,
            "securityContext": { "runAsUser": 1000 }
        });

        // Act
        let actual: TorProxySpecDeployment = serde_json::from_value(value.clone()).unwrap();

        // Assert
        assert_eq!(actual.name.as_deref(), Some("proxy"));
        assert_eq!(actual.replicas, 2);
        assert_eq!(
            serde_json::to_value(&actual.settings.containers).unwrap(),
            value["containers"]
        );
        assert_eq!(
            serde_json::to_value(&actual.settings.labels).unwrap(),
            value["labels"]
        );
        assert_eq!(
            serde_json::to_value(&actual.settings.security_context).unwrap(),
            value["securityContext"]
        );
    }

    #[test]
    fn service_port_protocol_invalid_returns_error() {
        // Arrange
        let value = serde_json::json!({ "name": "socks", "port": 9050, "protocol": "socks" });

        // Act
        let actual = serde_json::from_value::<TorProxySpecServicePort>(value);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn service_port_protocol_valid_returns_parsed() {
        // Arrange
        let value = serde_json::json!(["HTTP_TUNNEL", "SOCKS"]);

        // Act
        let actual: Vec<TorProxySpecServicePortProtocol> = serde_json::from_value(value).unwrap();

        // Assert
        assert_eq!(
            actual,
            vec![
                TorProxySpecServicePortProtocol::HttpTunnel,
                TorProxySpecServicePortProtocol::Socks,
            ]
        );
    }
}
