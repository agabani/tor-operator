use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::LazyLock,
};

use k8s_openapi::{
    api::{
        autoscaling::v2::{
            CrossVersionObjectReference, HorizontalPodAutoscalerBehavior,
            HorizontalPodAutoscalerSpec, MetricSpec,
        },
        core::v1::{
            Affinity, Container, HostAlias, LocalObjectReference, PodDNSConfig, PodOS,
            PodReadinessGate, PodResourceClaim, PodSecurityContext, PodSpec, ResourceRequirements,
            Toleration, TopologySpreadConstraint, Volume,
        },
    },
    apimachinery::pkg::apis::meta::v1::ObjectMeta,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    ConfigHash, ImageConfig, KubernetesResource, Labels,
    pod::{pod_security_context, tor_operator_init_containers},
};

static DEPLOYMENT_SETTINGS: LazyLock<DeploymentSettings> =
    LazyLock::new(DeploymentSettings::default);

static SECRET_SETTINGS: LazyLock<SecretSettings> = LazyLock::new(SecretSettings::default);

/// Deployment settings shared by every resource that owns a Deployment.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentSettings {
    /// Which nodes the pods run on, and next to which pods.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub affinity: Option<Affinity>,

    /// Annotations of the Deployment. For the pods', see `podAnnotations`.
    pub annotations: Option<BTreeMap<String, String>>,

    /// Whether the pods mount a token of their service account, for your own containers to call the Kubernetes API.
    ///
    /// Default: false
    pub automount_service_account_token: Option<bool>,

    /// Your own containers. One named `tor`, `tor-metrics` or `onionbalance` changes the operator's container of that name, except its `command` and `args`.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub containers: Option<Vec<Container>>,

    /// DNS settings of the pods, added to those that `dnsPolicy` gives.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub dns_config: Option<PodDNSConfig>,

    /// How the pods resolve names: `ClusterFirst`, `ClusterFirstWithHostNet`, `Default` or `None`.
    ///
    /// Default: `ClusterFirst`
    pub dns_policy: Option<String>,

    /// Whether the pods get environment variables for the Services in their namespace.
    ///
    /// Default: true
    pub enable_service_links: Option<bool>,

    /// Entries added to the pods' `/etc/hosts`.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub host_aliases: Option<Vec<HostAlias>>,

    /// Whether the pods use the node's user namespace. With `false`, root in a container is not root on the node.
    ///
    /// Default: true
    pub host_users: Option<bool>,

    /// Secrets to pull the pods' images with, the operator's included.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub image_pull_secrets: Option<Vec<LocalObjectReference>>,

    /// Your own init containers. One named `tor-operator` changes the operator's init container.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub init_containers: Option<Vec<Container>>,

    /// Labels of the Deployment. For the pods', see `podLabels`.
    pub labels: Option<BTreeMap<String, String>>,

    /// Labels that a node needs for the pods to run on it.
    pub node_selector: Option<BTreeMap<String, String>>,

    /// The operating system that the pods need.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub os: Option<PodOS>,

    /// Annotations of the pods. Changing them restarts the pods.
    pub pod_annotations: Option<BTreeMap<String, String>>,

    /// Labels of the pods. Changing them restarts the pods.
    pub pod_labels: Option<BTreeMap<String, String>>,

    /// The `PriorityClass` of the pods, which decides which pods are evicted first.
    pub priority_class_name: Option<String>,

    /// How long a rollout can take before the resource reports `ProgressDeadlineExceeded`.
    ///
    /// Default: 600
    pub progress_deadline_seconds: Option<i32>,

    /// Conditions that must also be true for the pods to be ready.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub readiness_gates: Option<Vec<PodReadinessGate>>,

    /// Claims of dynamically allocated resources, such as devices, for the pods' containers.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub resource_claims: Option<Vec<PodResourceClaim>>,

    /// Resources of the whole pod, which its containers share.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub resources: Option<ResourceRequirements>,

    /// The `RuntimeClass` that runs the pods, such as one for gVisor or Kata Containers.
    pub runtime_class_name: Option<String>,

    /// The scheduler that places the pods.
    ///
    /// Default: the cluster's default scheduler
    pub scheduler_name: Option<String>,

    /// Security settings of the pods.
    ///
    /// Default: `fsGroup: 20002`, `runAsNonRoot: true`, `runAsUser: 10001` and `seccompProfile: {type: RuntimeDefault}`, each unless you set it
    #[schemars(transform = super::schema::kubernetes_type)]
    pub security_context: Option<PodSecurityContext>,

    /// The service account of the pods, whose token `automountServiceAccountToken` mounts.
    ///
    /// Default: the namespace's `default`
    pub service_account_name: Option<String>,

    /// Whether the pods' containers see each other's processes, and so can read tor's memory, which holds the key.
    ///
    /// Default: false
    pub share_process_namespace: Option<bool>,

    /// How long a stopping pod has before it is killed.
    ///
    /// Default: long enough for the operator's containers to finish what they serve, or 30
    pub termination_grace_period_seconds: Option<i64>,

    /// Taints of the nodes that the pods may run on.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub tolerations: Option<Vec<Toleration>>,

    /// How the pods spread across zones, nodes or other domains.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub topology_spread_constraints: Option<Vec<TopologySpreadConstraint>>,

    /// Your own volumes. One with the name of an operator's volume changes it.
    #[schemars(transform = super::schema::kubernetes_type)]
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

    /// The pods' metadata: yours, with the operator's labels and `config_hash`.
    #[must_use]
    pub(crate) fn pod_metadata(&self, labels: &Labels, config_hash: &ConfigHash) -> ObjectMeta {
        ObjectMeta {
            annotations: Some(config_hash.annotations(self.pod_annotations.as_ref())),
            labels: Some(labels.merged_with(self.pod_labels.as_ref())),
            ..Default::default()
        }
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
            dns_config: self.dns_config.clone(),
            dns_policy: self.dns_policy.clone(),
            enable_service_links: self.enable_service_links,
            host_aliases: self.host_aliases.clone(),
            host_users: self.host_users,
            image_pull_secrets: self.image_pull_secrets.clone(),
            init_containers: Some(tor_operator_init_containers(self, tor_operator_image)),
            node_selector: self.node_selector.clone(),
            os: self.os.clone(),
            priority_class_name: self.priority_class_name.clone(),
            readiness_gates: self.readiness_gates.clone(),
            resource_claims: self.resource_claims.clone(),
            resources: self.resources.clone(),
            runtime_class_name: self.runtime_class_name.clone(),
            scheduler_name: self.scheduler_name.clone(),
            security_context: Some(self.pod_security_context()),
            service_account_name: self.service_account_name.clone(),
            share_process_namespace: self.share_process_namespace,
            termination_grace_period_seconds: self.termination_grace_period_seconds,
            tolerations: self.tolerations.clone(),
            topology_spread_constraints: self.topology_spread_constraints.clone(),
            volumes: Some(volumes),
            ..Default::default()
        }
    }
}

/// The rule that an autoscaler's `minReplicas` is not more than its `maxReplicas`.
pub(crate) const MIN_REPLICAS_RULE: &str =
    "!has(self.minReplicas) || self.minReplicas <= self.maxReplicas";

/// Autoscaler settings shared by every resource that can be scaled.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HorizontalPodAutoscalerSettings {
    /// Annotations of the `HorizontalPodAutoscaler`.
    pub annotations: Option<BTreeMap<String, String>>,

    /// How fast it scales up and down.
    #[schemars(transform = super::schema::kubernetes_type)]
    pub behavior: Option<HorizontalPodAutoscalerBehavior>,

    /// Labels of the `HorizontalPodAutoscaler`.
    pub labels: Option<BTreeMap<String, String>>,

    /// What it scales on.
    ///
    /// Default: 80% average CPU utilization
    #[schemars(transform = super::schema::kubernetes_type)]
    pub metrics: Option<Vec<MetricSpec>>,

    /// The fewest to scale down to.
    ///
    /// Default: 1
    #[schemars(range(min = 1))]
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

/// Settings of the Secret that holds a resource's configuration.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SecretSettings {
    /// Annotations of the Secret.
    pub annotations: Option<BTreeMap<String, String>>,

    /// Labels of the Secret.
    pub labels: Option<BTreeMap<String, String>>,
}

impl Default for &SecretSettings {
    fn default() -> Self {
        &SECRET_SETTINGS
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
    use k8s_openapi::api::apps::v1::Deployment;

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
    fn pod_metadata_pod_annotations_and_labels_returns_them_with_the_operators() {
        // Arrange
        let settings = DeploymentSettings {
            annotations: Some([("deployment".into(), "a".into())].into()),
            labels: Some([("deployment".into(), "l".into())].into()),
            pod_annotations: Some([("pod".into(), "a".into())].into()),
            pod_labels: Some([("pod".into(), "l".into())].into()),
            ..Default::default()
        };
        let config_hash = ConfigHash::new(None, None);
        let labels = Labels::from(BTreeMap::from([("operator".into(), "l".into())]));

        // Act
        let actual = settings.pod_metadata(&labels, &config_hash);

        // Assert
        assert_eq!(
            (actual.annotations, actual.labels),
            (
                Some(config_hash.annotations(settings.pod_annotations.as_ref())),
                Some([("operator".into(), "l".into()), ("pod".into(), "l".into())].into())
            )
        );
    }

    #[test]
    fn pod_spec_every_setting_returns_them() {
        // Arrange
        let settings = DeploymentSettings {
            affinity: Some(Affinity::default()),
            automount_service_account_token: Some(true),
            dns_config: Some(PodDNSConfig::default()),
            dns_policy: Some("None".into()),
            enable_service_links: Some(false),
            host_aliases: Some(vec![HostAlias::default()]),
            host_users: Some(false),
            image_pull_secrets: Some(vec![LocalObjectReference {
                name: "registry".into(),
            }]),
            node_selector: Some([("disk".into(), "ssd".into())].into()),
            os: Some(PodOS::default()),
            priority_class_name: Some("high".into()),
            readiness_gates: Some(vec![PodReadinessGate::default()]),
            resource_claims: Some(vec![PodResourceClaim::default()]),
            resources: Some(ResourceRequirements::default()),
            runtime_class_name: Some("gvisor".into()),
            scheduler_name: Some("scheduler".into()),
            service_account_name: Some("account".into()),
            share_process_namespace: Some(true),
            termination_grace_period_seconds: Some(1),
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
                dns_config: settings.dns_config,
                dns_policy: settings.dns_policy,
                enable_service_links: settings.enable_service_links,
                host_aliases: settings.host_aliases,
                host_users: settings.host_users,
                image_pull_secrets: settings.image_pull_secrets,
                init_containers: actual.init_containers.clone(),
                node_selector: settings.node_selector,
                os: settings.os,
                priority_class_name: settings.priority_class_name,
                readiness_gates: settings.readiness_gates,
                resource_claims: settings.resource_claims,
                resources: settings.resources,
                runtime_class_name: settings.runtime_class_name,
                scheduler_name: settings.scheduler_name,
                security_context: actual.security_context.clone(),
                service_account_name: settings.service_account_name,
                share_process_namespace: settings.share_process_namespace,
                termination_grace_period_seconds: settings.termination_grace_period_seconds,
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
