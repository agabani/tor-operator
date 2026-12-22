use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::{CustomResource, core::Rule};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kubernetes::{
    DeploymentSettings, HorizontalPodAutoscalerSettings, IpFamily, IpFamilyPolicy,
    KubernetesResource, MIN_REPLICAS_RULE, MetricsSettings, Object, RESOURCE_NAME_MAX_LENGTH,
    ResourceName, ResourceNameBuf, SecretSettings, TorrcSettings, TorrcTemplateEngine,
    resource_name_rule,
};

/// The longest DNS label, such as the name of a Service or of its port.
const DNS_LABEL_MAX_LENGTH: u32 = 63;

/// A DNS label, such as the name of a Service's port.
const DNS_LABEL_PATTERN: &str = "^[a-z0-9]([-a-z0-9]*[a-z0-9])?$";

/// A DNS label that starts with a letter, such as the name of a Service.
const SERVICE_NAME_PATTERN: &str = "^[a-z]([-a-z0-9]*[a-z0-9])?$";

/// The rule that, without `spec.service.name`, the `TorProxy`'s name can name its Service.
fn service_name_rule() -> Rule {
    // Kept for a TorProxy from before the rule, which the API server would otherwise refuse every
    // write to.
    Rule::new(format!(
        "has(self.spec.service.name) || self.metadata.name.matches('{SERVICE_NAME_PATTERN}') || (oldSelf.hasValue() && !has(oldSelf.value().spec.service.name))"
    ))
    .optional_old_self(true)
    .message(
        "without spec.service.name, metadata.name names the Service, so it must start with a letter and have no dots",
    )
}

/// The desired state of the `TorProxy`.
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    doc = "Sends workloads' traffic through Tor, from tor pods behind a Service. More info: https://agabani.github.io/tor-operator/docs/custom_resource_definitions/torproxy.html",
    group = "tor.agabani.co.uk",
    kind = "TorProxy",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the TorProxy", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"Replicas", "type":"number", "description":"Number of pods", "jsonPath":".status.replicas"}"#,
    printcolumn = r#"{"name":"Available", "type":"number", "description":"Number of available pods", "jsonPath":".status.availableReplicas"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the TorProxy is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the TorProxy is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    scale = r#"{"specReplicasPath":".spec.deployment.replicas", "statusReplicasPath":".status.replicas", "labelSelectorPath":".status.labelSelector"}"#,
    status = "TorProxyStatus",
    validation = resource_name_rule(RESOURCE_NAME_MAX_LENGTH),
    validation = service_name_rule(),
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorProxySpec {
    /// The Deployment that the operator creates.
    // Present by default, because autoscalers read its replicas.
    #[schemars(extend("default" = {}))]
    pub deployment: Option<TorProxySpecDeployment>,

    /// A `HorizontalPodAutoscaler` that scales the tor pods.
    pub horizontal_pod_autoscaler: Option<TorProxySpecHorizontalPodAutoscaler>,

    /// Tor's own metrics.
    pub metrics: Option<MetricsSettings>,

    /// The Secret that the operator creates for tor's configuration.
    pub secret: Option<TorProxySpecSecret>,

    /// The Service that workloads send their traffic to.
    pub service: TorProxySpecService,

    /// Your own tor options.
    pub torrc: Option<TorrcSettings>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorProxySpecDeployment {
    /// Its name.
    ///
    /// Default: the name of the `TorProxy`
    pub name: Option<ResourceNameBuf>,

    /// The number of tor pods.
    ///
    /// Default: 3
    #[serde(default = "default_deployment_replicas")]
    #[schemars(range(min = 0))]
    pub replicas: i32,

    #[serde(flatten)]
    pub settings: DeploymentSettings,
}

fn default_deployment_replicas() -> i32 {
    3
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("x-kubernetes-validations" = [{
    "message": "minReplicas must not be more than maxReplicas",
    "rule": MIN_REPLICAS_RULE
}]))]
pub(crate) struct TorProxySpecHorizontalPodAutoscaler {
    /// Its name.
    ///
    /// Default: the name of the `TorProxy`
    pub name: Option<ResourceNameBuf>,

    /// The most tor pods to scale up to, not less than `minReplicas`.
    #[schemars(range(min = 1))]
    pub max_replicas: i32,

    #[serde(flatten)]
    pub settings: HorizontalPodAutoscalerSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorProxySpecSecret {
    /// Its name.
    ///
    /// Default: the name of the `TorProxy`, then `-torproxy`
    pub name: Option<ResourceNameBuf>,

    #[serde(flatten)]
    pub settings: SecretSettings,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("x-kubernetes-validations" = [{
    "message": "a SingleStack Service has one IP version",
    "rule": "!has(self.ipFamilyPolicy) || self.ipFamilyPolicy != 'SingleStack' || !has(self.ipFamilies) || size(self.ipFamilies) == 1"
}]))]
pub(crate) struct TorProxySpecService {
    /// Annotations of the Service.
    pub annotations: Option<BTreeMap<String, String>>,

    /// The IP versions of the Service's addresses, the main one first.
    ///
    /// Default: the cluster's
    #[schemars(
        length(min = 1, max = 2),
        extend("x-kubernetes-validations" = [{
            "message": "name each IP version only once",
            "rule": "self.all(a, self.exists_one(b, a == b))"
        }])
    )]
    pub ip_families: Option<Vec<IpFamily>>,

    /// Whether the Service gets an address of one IP version or of both: `SingleStack`, `PreferDualStack` for both if the cluster has both, or `RequireDualStack`.
    ///
    /// Default: `SingleStack` for a new Service.
    #[schemars(transform = crate::kubernetes::schema::optional_enum)]
    pub ip_family_policy: Option<IpFamilyPolicy>,

    /// Labels of the Service.
    pub labels: Option<BTreeMap<String, String>>,

    /// Its name.
    ///
    /// Default: the name of the `TorProxy`
    #[schemars(regex(pattern = SERVICE_NAME_PATTERN), length(max = DNS_LABEL_MAX_LENGTH))]
    pub name: Option<ResourceNameBuf>,

    /// The ports of the Service.
    #[schemars(
        // Kubernetes only accepts rules that compare every port if the number of ports and the length
        // of their names are limited.
        length(min = 1, max = 100),
        extend("x-kubernetes-validations" = [
            {
                "message": "each port needs a different name",
                "rule": "self.all(a, self.exists_one(b, a.name == b.name))"
            },
            {
                "message": "each port needs a different number",
                "rule": "self.all(a, self.exists_one(b, a.port == b.port))"
            }
        ])
    )]
    pub ports: Vec<TorProxySpecServicePort>,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorProxySpecServicePort {
    /// The name of the port, unique in the Service.
    #[schemars(regex(pattern = DNS_LABEL_PATTERN), length(max = DNS_LABEL_MAX_LENGTH))]
    pub name: String,

    /// The port of the Service.
    #[schemars(range(min = 1, max = 65535))]
    pub port: i32,

    /// How clients connect: `SOCKS`, or `HTTP_TUNNEL` for clients that only take an HTTP proxy.
    pub protocol: TorProxySpecServicePortProtocol,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum TorProxySpecServicePortProtocol {
    HttpTunnel,
    Socks,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorProxyStatus {
    /// The number of available tor pods.
    #[serde(default)]
    pub available_replicas: i32,

    /// The state of the `TorProxy`: `Ready`, with `Reconciling` or `Stalled` while it is not ready.
    ///
    /// The reasons, and what to do about each: <https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html>
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(transform = crate::kubernetes::schema::kubernetes_type)]
    pub conditions: Vec<Condition>,

    /// The name of the Service to connect to.
    ///
    /// Set once the Service is applied, and kept while it is not.
    pub hostname: Option<String>,

    /// The label selector that a `HorizontalPodAutoscaler` finds the pods by.
    #[serde(default)]
    pub label_selector: String,

    /// The `metadata.generation` that this status describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// The number of tor pods that exist.
    pub replicas: i32,
}

impl TorProxy {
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

    pub(crate) fn deployment_replicas(&self) -> i32 {
        self.spec
            .deployment
            .as_ref()
            .map_or_else(default_deployment_replicas, |f| f.replicas)
    }

    pub(crate) fn horizontal_pod_autoscaler_name(&self) -> ResourceName<'_> {
        self.spec
            .horizontal_pod_autoscaler
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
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

    pub(crate) fn service_annotations(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.service.annotations.as_ref()
    }

    pub(crate) fn service_labels(&self) -> Option<&BTreeMap<String, String>> {
        self.spec.service.labels.as_ref()
    }

    pub(crate) fn service_name(&self) -> ResourceName<'_> {
        self.spec
            .service
            .name
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    pub(crate) fn service_ports_http_tunnel(
        &self,
    ) -> impl Iterator<Item = &TorProxySpecServicePort> {
        self.spec
            .service
            .ports
            .iter()
            .filter(|port| port.protocol == TorProxySpecServicePortProtocol::HttpTunnel)
    }

    pub(crate) fn service_ports_socks(&self) -> impl Iterator<Item = &TorProxySpecServicePort> {
        self.spec
            .service
            .ports
            .iter()
            .filter(|port| port.protocol == TorProxySpecServicePortProtocol::Socks)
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

impl KubernetesResource for TorProxy {}

impl Object for TorProxy {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str = "tor-proxy";

    type Status = TorProxyStatus;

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
        assert_eq!(
            actual.name.as_ref().map(ResourceNameBuf::as_str),
            Some("proxy")
        );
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
