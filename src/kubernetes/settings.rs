use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::LazyLock,
};

use k8s_openapi::api::{
    autoscaling::v2::{
        CrossVersionObjectReference, HorizontalPodAutoscalerBehavior, HorizontalPodAutoscalerSpec,
        MetricSpec,
    },
    core::v1::{
        Affinity, Container, LocalObjectReference, PodSecurityContext, PodSpec, Toleration,
        TopologySpreadConstraint, Volume,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    ImageConfig, KubernetesResource,
    pod::{pod_security_context, tor_operator_init_containers},
};

static CONFIG_MAP_SETTINGS: LazyLock<ConfigMapSettings> = LazyLock::new(ConfigMapSettings::default);

static DEPLOYMENT_SETTINGS: LazyLock<DeploymentSettings> =
    LazyLock::new(DeploymentSettings::default);

/// Config Map settings shared by every resource that owns a Config Map.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigMapSettings {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,
}

impl Default for &ConfigMapSettings {
    fn default() -> Self {
        &CONFIG_MAP_SETTINGS
    }
}

/// Deployment settings shared by every resource that owns a Deployment.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentSettings {
    /// If specified, the pod's scheduling constraints
    pub affinity: Option<Affinity>,

    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Whether the pods mount a token of their namespace's default service account, for your own containers to call the Kubernetes API.
    ///
    /// Default: false
    pub automount_service_account_token: Option<bool>,

    /// Your own containers. One named `tor`, `tor-metrics` or `onionbalance` changes the operator's container of that name.
    pub containers: Option<Vec<Container>>,

    /// `ImagePullSecrets` is an optional list of references to secrets in the same namespace to use for pulling any of the images used by this `PodSpec`. If specified, these secrets will be passed to individual puller implementations for them to use. More info: <https://kubernetes.io/docs/concepts/containers/images#specifying-imagepullsecrets-on-a-pod>
    pub image_pull_secrets: Option<Vec<LocalObjectReference>>,

    /// List of initialization containers belonging to the pod. Init containers are executed in order prior to containers being started. If any init container fails, the pod is considered to have failed and is handled according to its restartPolicy. The name for an init container or normal container must be unique among all containers. Init containers may not have Lifecycle actions, Readiness probes, Liveness probes, or Startup probes. The resourceRequirements of an init container are taken into account during scheduling by finding the highest request/limit for each resource type, and then using the max of of that value or the sum of the normal containers. Limits are applied to init containers in a similar fashion. Init containers cannot currently be added or removed. Cannot be updated. More info: <https://kubernetes.io/docs/concepts/workloads/pods/init-containers/>
    pub init_containers: Option<Vec<Container>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// `NodeSelector` is a selector which must be true for the pod to fit on a node. Selector which must match a node's labels for the pod to be scheduled on that node. More info: <https://kubernetes.io/docs/concepts/configuration/assign-pod-node/>
    pub node_selector: Option<BTreeMap<String, String>>,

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

impl Default for &DeploymentSettings {
    fn default() -> Self {
        &DEPLOYMENT_SETTINGS
    }
}

impl DeploymentSettings {
    /// The pod's security context, with the operator's defaults filled in.
    #[must_use]
    pub fn pod_security_context(&self) -> PodSecurityContext {
        pod_security_context(self.security_context.clone().unwrap_or_default())
    }

    /// The pod these settings ask for, with the operator's containers and volumes.
    #[must_use]
    pub fn pod_spec(
        &self,
        containers: Vec<Container>,
        tor_operator_image: &ImageConfig,
        volumes: Vec<Volume>,
    ) -> PodSpec {
        PodSpec {
            affinity: self.affinity.clone(),
            automount_service_account_token: Some(
                self.automount_service_account_token.unwrap_or(false),
            ),
            containers,
            image_pull_secrets: self.image_pull_secrets.clone(),
            init_containers: Some(tor_operator_init_containers(self, tor_operator_image)),
            node_selector: self.node_selector.clone(),
            security_context: Some(self.pod_security_context()),
            tolerations: self.tolerations.clone(),
            topology_spread_constraints: self.topology_spread_constraints.clone(),
            volumes: Some(volumes),
            ..Default::default()
        }
    }
}

/// Autoscaler settings shared by every resource that can be scaled.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HorizontalPodAutoscalerSettings {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// behavior configures the scaling behavior of the target in both Up and Down directions (scaleUp and scaleDown fields respectively). If not set, the default `HPAScalingRules` for scale up and scale down are used.
    pub behavior: Option<HorizontalPodAutoscalerBehavior>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// metrics contains the specifications for which to use to calculate the desired replica count (the maximum replica count across all metrics will be used).  The desired replica count is calculated multiplying the ratio between the target value and the current value by the current number of pods.  Ergo, metrics used must decrease as the pod count is increased, and vice-versa.  See the individual metric source types for more information about how each type of metric must respond. If not set, the default metric will be set to 80% average CPU utilization.
    pub metrics: Option<Vec<MetricSpec>>,

    /// minReplicas is the lower limit for the number of replicas to which the autoscaler can scale down.  It defaults to 1 pod.  minReplicas is allowed to be 0 if the alpha feature gate `HPAScaleToZero` is enabled and at least one Object or External metric is configured.  Scaling is active as long as at least one metric value is available.
    pub min_replicas: Option<i32>,
}

impl HorizontalPodAutoscalerSettings {
    /// The autoscaler these settings ask for, scaling `target`.
    pub(crate) fn spec<T: KubernetesResource>(
        &self,
        target: &T,
        max_replicas: i32,
    ) -> HorizontalPodAutoscalerSpec {
        HorizontalPodAutoscalerSpec {
            behavior: self.behavior.clone(),
            max_replicas,
            metrics: self.metrics.clone(),
            min_replicas: self.min_replicas,
            scale_target_ref: CrossVersionObjectReference {
                api_version: Some(T::api_version(&()).into()),
                kind: T::kind(&()).into(),
                name: target.name_any(),
            },
        }
    }
}

/// Settings of tor's own metrics, shared by every resource that runs tor.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetricsSettings {
    /// Whether a `tor-metrics` container sends tor's metrics to an OpenTelemetry collector. More info: <https://agabani.github.io/tor-operator/docs/operations/tor_metrics.html>
    ///
    /// Default: false
    #[serde(default)]
    pub enabled: bool,
}

/// A version of the Internet Protocol.
#[derive(
    JsonSchema, Deserialize, Serialize, clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq,
)]
pub(crate) enum IpFamily {
    #[serde(rename = "IPv4")]
    #[value(name = "IPv4")]
    Ipv4,
    #[serde(rename = "IPv6")]
    #[value(name = "IPv6")]
    Ipv6,
}

impl IpFamily {
    /// The address that stands for every address of this version.
    pub(crate) fn unspecified(self) -> IpAddr {
        match self {
            Self::Ipv4 => Ipv4Addr::UNSPECIFIED.into(),
            Self::Ipv6 => Ipv6Addr::UNSPECIFIED.into(),
        }
    }
}

impl From<IpFamily> for String {
    fn from(value: IpFamily) -> Self {
        clap::ValueEnum::to_possible_value(&value)
            .expect("no variant is skipped")
            .get_name()
            .into()
    }
}

/// Which IP addresses a Service gets.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IpFamilyPolicy {
    #[serde(rename = "SingleStack")]
    Single,
    #[serde(rename = "PreferDualStack")]
    PreferDual,
    #[serde(rename = "RequireDualStack")]
    RequireDual,
}

impl From<IpFamilyPolicy> for String {
    fn from(value: IpFamilyPolicy) -> Self {
        match value {
            IpFamilyPolicy::Single => "SingleStack",
            IpFamilyPolicy::PreferDual => "PreferDualStack",
            IpFamilyPolicy::RequireDual => "RequireDualStack",
        }
        .into()
    }
}

/// Tor torrc settings.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TorrcSettings {
    /// Your own tor options, which `templateEngine` combines with the operator's. More info: <https://agabani.github.io/tor-operator/docs/templating/torrc.html>
    pub template: Option<String>,

    /// How `template` and the operator's lines combine.
    ///
    /// `Prepend` (default): the template goes before the operator's lines.
    ///
    /// `Placeholder`: the operator's lines take the place of the template's `%{generated}` line.
    #[serde(default)]
    pub template_engine: TorrcTemplateEngine,
}

#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TorrcTemplateEngine {
    #[default]
    Prepend,
    Placeholder,
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::ObjectMeta};

    use super::*;

    #[test]
    fn horizontal_pod_autoscaler_spec_every_setting_returns_them() {
        // Arrange
        let settings = HorizontalPodAutoscalerSettings {
            behavior: Some(HorizontalPodAutoscalerBehavior::default()),
            metrics: Some(vec![MetricSpec::default()]),
            min_replicas: Some(2),
            ..Default::default()
        };
        let target = Deployment {
            metadata: ObjectMeta {
                name: Some("web".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = settings.spec(&target, 5);

        // Assert
        assert_eq!(
            actual,
            HorizontalPodAutoscalerSpec {
                behavior: settings.behavior,
                max_replicas: 5,
                metrics: settings.metrics,
                min_replicas: Some(2),
                scale_target_ref: CrossVersionObjectReference {
                    api_version: Some("apps/v1".into()),
                    kind: "Deployment".into(),
                    name: "web".into(),
                },
            }
        );
    }

    #[test]
    fn ip_family_into_string_returns_its_name_in_the_definition_and_on_the_command_line() {
        // Arrange
        let families = [IpFamily::Ipv4, IpFamily::Ipv6];

        // Act
        let actual = families.map(String::from);

        // Assert
        assert_eq!(serde_json::json!(actual), serde_json::json!(families));
    }

    #[test]
    fn ip_family_policy_into_string_returns_its_name_in_the_definition() {
        // Arrange
        let policies = [
            IpFamilyPolicy::Single,
            IpFamilyPolicy::PreferDual,
            IpFamilyPolicy::RequireDual,
        ];

        // Act
        let actual = policies.map(String::from);

        // Assert
        assert_eq!(serde_json::json!(actual), serde_json::json!(policies));
    }

    #[test]
    fn pod_spec_every_setting_returns_them() {
        // Arrange
        let settings = DeploymentSettings {
            affinity: Some(Affinity::default()),
            automount_service_account_token: Some(true),
            image_pull_secrets: Some(vec![LocalObjectReference {
                name: "registry".into(),
            }]),
            node_selector: Some([("disk".into(), "ssd".into())].into()),
            tolerations: Some(vec![Toleration {
                key: Some("dedicated".into()),
                ..Default::default()
            }]),
            topology_spread_constraints: Some(vec![TopologySpreadConstraint {
                max_skew: 1,
                ..Default::default()
            }]),
            ..Default::default()
        };
        let image = ImageConfig {
            pull_policy: "IfNotPresent".into(),
            uri: "tor-operator:latest".into(),
        };

        // Act
        let actual = settings.pod_spec(Vec::new(), &image, Vec::new());

        // Assert
        assert_eq!(
            actual,
            PodSpec {
                affinity: settings.affinity,
                automount_service_account_token: Some(true),
                image_pull_secrets: settings.image_pull_secrets,
                init_containers: actual.init_containers.clone(),
                node_selector: settings.node_selector,
                security_context: actual.security_context.clone(),
                tolerations: settings.tolerations,
                topology_spread_constraints: settings.topology_spread_constraints,
                volumes: Some(Vec::new()),
                ..Default::default()
            }
        );
    }

    #[test]
    fn torrc_settings_engine_lowercase_returns_error() {
        // Arrange
        let json = r#"{"templateEngine":"placeholder"}"#;

        // Act
        let actual = serde_json::from_str::<TorrcSettings>(json);

        // Assert
        assert!(actual.is_err());
    }

    #[test]
    fn torrc_settings_engine_named_returns_placeholder() {
        // Arrange
        let json = r#"{"templateEngine":"Placeholder"}"#;

        // Act
        let actual = serde_json::from_str::<TorrcSettings>(json).unwrap();

        // Assert
        assert_eq!(actual.template_engine, TorrcTemplateEngine::Placeholder);
    }

    #[test]
    fn torrc_settings_engine_unset_returns_prepend() {
        // Arrange
        let json = r#"{"template":"a"}"#;

        // Act
        let actual = serde_json::from_str::<TorrcSettings>(json).unwrap();

        // Assert
        assert_eq!(actual.template_engine, TorrcTemplateEngine::Prepend);
    }
}
