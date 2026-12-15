use std::{collections::BTreeMap, sync::Arc, time::Duration};

use futures::StreamExt;
use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        autoscaling::v2::{
            CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerBehavior,
            HorizontalPodAutoscalerSpec, MetricSpec,
        },
        core::v1::{
            Affinity, Capabilities, ConfigMap, ConfigMapVolumeSource, Container,
            EmptyDirVolumeSource, KeyToPath, LocalObjectReference, PodSecurityContext, PodSpec,
            PodTemplateSpec, SecurityContext, Service, ServicePort, ServiceSpec, Toleration,
            TopologySpreadConstraint, Volume,
        },
    },
    apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
    apimachinery::pkg::{
        apis::meta::v1::{Condition, LabelSelector},
        util::intstr::IntOrString,
    },
    jiff::Timestamp,
};
use kube::{
    Client, CustomResource, CustomResourceExt, Resource,
    core::ObjectMeta,
    runtime::{Controller, controller::Action, events::Recorder, watcher::Config as WatcherConfig},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    collections::vec_get_or_insert,
    kubernetes::{
        self, Annotations, Api, ConditionsExt, ErrorBackoff, Failure, Labels, Object, Problem,
        ReadyEvent, Reason, Resource as KubernetesResource, ResourceName, SelectorLabels,
        Torrc as KubernetesTorrc, TorrcTemplateEngine, conditions, deployment_outcome,
        error_policy, owned_watcher_config, pod_security_context, publish_event,
        tor_container_liveness_probe, tor_container_readiness_probe, tor_env,
    },
    metrics::Metrics,
    tor::{Torrc, TorrcTemplateError},
};

/*
 * ============================================================================
 * Custom Resource Definition
 * ============================================================================
 */
/// # `TorProxy`
///
/// A `TorProxy` is collection of `Tor` clients load balanced by a `Service`.
#[allow(clippy::module_name_repetitions)]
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

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecConfigMap {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the Config Map.
    ///
    /// Default: name of the `OnionService`
    pub name: Option<String>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecDeployment {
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
    /// Default: name of the `OnionService`
    pub name: Option<String>,

    /// `NodeSelector` is a selector which must be true for the pod to fit on a node. Selector which must match a node's labels for the pod to be scheduled on that node. More info: <https://kubernetes.io/docs/concepts/configuration/assign-pod-node/>
    pub node_selector: Option<std::collections::BTreeMap<String, String>>,

    /// The maximum time in seconds for a deployment to make progress before it is considered to be failed. The deployment controller will continue to process failed deployments and a condition with a `ProgressDeadlineExceeded` reason will be surfaced in the deployment status. Note that progress will not be estimated during the time a deployment is paused. Defaults to 600s.
    pub progress_deadline_seconds: Option<i32>,

    /// Number of replicas.
    #[serde(default = "default_deployment_replicas")]
    pub replicas: i32,

    /// `SecurityContext` holds pod-level security attributes and common container settings. Optional: Defaults to empty.  See type description for default values of each field.
    pub security_context: Option<PodSecurityContext>,

    /// If specified, the pod's tolerations.
    pub tolerations: Option<Vec<Toleration>>,

    /// `TopologySpreadConstraints` describes how a group of pods ought to spread across topology domains. Scheduler will schedule pods in a way which abides by the constraints. All topologySpreadConstraints are `ANDed`.
    pub topology_spread_constraints: Option<Vec<TopologySpreadConstraint>>,

    /// List of volumes that can be mounted by containers belonging to the pod. More info: <https://kubernetes.io/docs/concepts/storage/volumes>
    pub volumes: Option<Vec<Volume>>,
}

fn default_deployment_replicas() -> i32 {
    3
}

#[allow(clippy::module_name_repetitions)]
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
pub struct TorProxySpecService {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the Service.
    ///
    /// Default: name of the Service
    pub name: Option<String>,

    /// The list of ports that are exposed by this service. More info: <https://kubernetes.io/docs/concepts/services-networking/service/#virtual-ips-and-service-proxies>
    pub ports: Vec<TorProxySpecServicePort>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorProxySpecServicePort {
    /// The name of this port within the service. This must be a `DNS_LABEL`. All ports within a `ServiceSpec` must have unique names. When considering the endpoints for a Service, this must match the 'name' field in the `EndpointPort`.
    pub name: String,

    /// The port that will be exposed by this service.
    pub port: i32,

    /// The IP protocol for this port. Supports "`HTTP_TUNNEL`", "SOCKS".
    pub protocol: String,
}

#[allow(clippy::module_name_repetitions)]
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
    ///   `NoPortsConfigured`, `TorrcTemplateInvalid`, `ApplyRejected`,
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
    fn default_name(&self) -> ResourceName {
        self.try_name()
            .expect(".metadata.name is always set on a live resource")
    }

    #[must_use]
    pub fn config_map_annotations(&self) -> Option<Annotations> {
        self.spec
            .config_map
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn config_map_labels(&self) -> Option<Labels> {
        self.spec
            .config_map
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn config_map_name(&self) -> ResourceName {
        self.spec
            .config_map
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn deployment_affinity(&self) -> Option<Affinity> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.affinity.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn deployment_annotations(&self) -> Option<Annotations> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.annotations.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn deployment_containers(&self) -> Vec<Container> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.containers.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub fn deployment_image_pull_secrets(&self) -> Option<Vec<LocalObjectReference>> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.image_pull_secrets.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn deployment_init_containers(&self) -> Vec<Container> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.init_containers.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub fn deployment_labels(&self) -> Option<Labels> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.labels.as_ref())
            .cloned()
            .map(Into::into)
    }

    #[must_use]
    pub fn deployment_name(&self) -> ResourceName {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.name.as_ref())
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn deployment_node_selector(&self) -> Option<BTreeMap<String, String>> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.node_selector.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn deployment_progress_deadline_seconds(&self) -> Option<i32> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.progress_deadline_seconds)
    }

    #[must_use]
    pub fn deployment_replicas(&self) -> i32 {
        self.spec
            .deployment
            .as_ref()
            .map_or_else(default_deployment_replicas, |f| f.replicas)
    }

    #[must_use]
    pub fn deployment_security_context(&self) -> PodSecurityContext {
        pod_security_context(
            self.spec
                .deployment
                .as_ref()
                .and_then(|f| f.security_context.as_ref())
                .cloned()
                .unwrap_or_default(),
        )
    }

    #[must_use]
    pub fn deployment_tolerations(&self) -> Option<Vec<Toleration>> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.tolerations.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn deployment_topology_spread_constraints(&self) -> Option<Vec<TopologySpreadConstraint>> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.topology_spread_constraints.as_ref())
            .cloned()
    }

    #[must_use]
    pub fn deployment_volumes(&self) -> Vec<Volume> {
        self.spec
            .deployment
            .as_ref()
            .and_then(|f| f.volumes.as_ref())
            .cloned()
            .unwrap_or_default()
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
    pub fn service_annotations(&self) -> Option<Annotations> {
        self.spec.service.annotations.clone().map(Into::into)
    }

    #[must_use]
    pub fn service_labels(&self) -> Option<Labels> {
        self.spec.service.labels.clone().map(Into::into)
    }

    #[must_use]
    pub fn service_name(&self) -> ResourceName {
        self.spec
            .service
            .name
            .as_ref()
            .map_or_else(|| self.default_name(), Into::into)
    }

    #[must_use]
    pub fn service_ports_http_tunnel(&self) -> Vec<&TorProxySpecServicePort> {
        self.spec
            .service
            .ports
            .iter()
            .filter(|port| port.protocol == "HTTP_TUNNEL")
            .collect()
    }

    #[must_use]
    pub fn service_ports_socks(&self) -> Vec<&TorProxySpecServicePort> {
        self.spec
            .service
            .ports
            .iter()
            .filter(|port| port.protocol == "SOCKS")
            .collect()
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

/*
 * ============================================================================
 * Config
 * ============================================================================
 */
pub struct Config {
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub struct ImageConfig {
    pub pull_policy: String,
    pub uri: String,
}

/*
 * ============================================================================
 * Controller
 * ============================================================================
 */
pub async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    metrics.kubernetes_api_usage_count::<TorProxy>("watch");
    metrics.kubernetes_api_usage_count::<HorizontalPodAutoscaler>("watch");
    metrics.kubernetes_api_usage_count::<ConfigMap>("watch");
    metrics.kubernetes_api_usage_count::<Deployment>("watch");
    metrics.kubernetes_api_usage_count::<Service>("watch");
    let controller = Controller::new(
        kube::Api::<TorProxy>::all(client.clone()),
        WatcherConfig::default(),
    );
    metrics.observe_conditions(controller.store());

    controller
        .owns(
            kube::Api::<HorizontalPodAutoscaler>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<ConfigMap>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<Deployment>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<Service>::all(client.clone()),
            owned_watcher_config(),
        )
        .shutdown_on_signal()
        .run(
            reconciler,
            error_policy,
            Arc::new(Context {
                client: client.clone(),
                config,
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
    config: Config,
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
    deployment: Result<Option<Deployment>, Failure>,
    port: Result<(), PortError>,
    torrc: Result<(), TorrcTemplateError>,
}

enum PortError {
    NotFound,
}

impl State {
    #[allow(clippy::unused_self)]
    fn action(&self) -> Action {
        Action::requeue(Duration::from_hours(1))
    }

    fn conditions(&self, object: &TorProxy, now: Timestamp) -> Vec<Condition> {
        let mut problems = vec![];

        if let Err(PortError::NotFound) = self.port {
            problems.push(Problem::new(
                Reason::NoPortsConfigured,
                "spec.service.ports has no SOCKS or HTTP_TUNNEL port.",
            ));
        }

        if let Err(error) = &self.torrc {
            problems.push(Problem::new(
                Reason::TorrcTemplateInvalid,
                format!("The torrc template is invalid: {error}."),
            ));
        }

        let deployment = match &self.deployment {
            Ok(deployment) => deployment.as_ref(),
            Err(failure) => {
                problems.push(failure.problem.clone());
                None
            }
        };

        let deployment_name = object.deployment_name();
        let generation = object.meta().generation;

        if !problems.is_empty() {
            let serving = deployment
                .and_then(|deployment| deployment.status.as_ref())
                .and_then(|status| status.available_replicas)
                .is_some_and(|available| available > 0);
            let current = if serving {
                format!(
                    "Deployment \"{deployment_name}\" is still serving the previous configuration."
                )
            } else {
                String::new()
            };
            return conditions(&problems, &current, generation, now);
        }

        match deployment_outcome(&deployment_name, deployment) {
            Ok(ready_message) => conditions(&[], &ready_message, generation, now),
            Err(problem) => conditions(&[problem], "", generation, now),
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
async fn reconciler(object: Arc<TorProxy>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(TorProxy::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let torrc = generate_torrc(&object);

    let labels = object.try_labels()?;
    let selector_labels = object.try_selector_labels()?;

    let port = if object.service_ports_http_tunnel().is_empty()
        && object.service_ports_socks().is_empty()
    {
        Err(PortError::NotFound)
    } else {
        Ok(())
    };

    let deployment = if port.is_ok()
        && let Ok(torrc) = &torrc
    {
        let annotations = Annotations::new().add(torrc);

        let applied: Result<_, Failure> = async {
            // ConfigMap
            reconcile_config_map(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                torrc,
            )
            .await?;

            // Deployment
            let deployment = reconcile_deployment(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &ctx.config,
                &object,
                &annotations,
                &labels,
                &selector_labels,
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

            // Service
            reconcile_service(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                &selector_labels,
            )
            .await?;

            Ok(deployment)
        }
        .await;

        match applied {
            Ok(deployment) => Ok(deployment),
            Err(failure) => {
                if failure.is_transient() && !ctx.error_backoff.should_report(object.as_ref()) {
                    return Err(failure.error);
                }

                Err(failure)
            }
        }
    } else {
        Ok(Api::<Deployment>::new(
            kube::Api::namespaced(ctx.client.clone(), &namespace),
            ctx.metrics.clone(),
        )
        .get_opt(&object.deployment_name())
        .await
        .inspect_err(|error| tracing::warn!(%error, "failed to read the deployment"))
        .ok()
        .flatten())
    };

    // TorProxy
    let state = State {
        deployment,
        port,
        torrc: torrc.map(|_| ()),
    };

    let reported = state.deployment.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_tor_proxy(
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

    if let Err(failure) = state.deployment {
        return Err(failure.error);
    }

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_config_map(
    api: &Api<ConfigMap>,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("ConfigMap", &object.config_map_name(), error);
    let config_map = generate_config_map(object, annotations, labels, torrc).map_err(failed)?;
    api.sync(object, [((), config_map)].into())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<Option<Deployment>, Failure> {
    let failed = |error| Failure::new("Deployment", &object.deployment_name(), error);
    let deployment = generate_deployment(object, config, annotations, labels, selector_labels)
        .map_err(failed)?;
    let mut deployments = api
        .sync(object, [((), deployment)].into())
        .await
        .map_err(failed)?;
    Ok(deployments.remove(&()))
}

async fn reconcile_horizontal_pod_autoscaler(
    api: &Api<HorizontalPodAutoscaler>,
    object: &TorProxy,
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
    let horizontal_pod_autoscaler =
        generate_horizontal_pod_autoscaler(object, annotations, labels).map_err(failed)?;
    api.sync(
        object,
        horizontal_pod_autoscaler
            .into_iter()
            .map(|horizontal_pod_autoscaler| ((), horizontal_pod_autoscaler))
            .collect(),
    )
    .await
    .map_err(failed)?;
    Ok(())
}

async fn reconcile_service(
    api: &Api<Service>,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("Service", &object.service_name(), error);
    let service = generate_service(object, annotations, labels, selector_labels).map_err(failed)?;
    api.sync(object, [((), service)].into())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_tor_proxy(
    api: &Api<TorProxy>,
    recorder: &Recorder,
    object: &TorProxy,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let (available_replicas, replicas) = match &state.deployment {
        Ok(deployment) => {
            let status = deployment
                .as_ref()
                .and_then(|deployment| deployment.status.as_ref());
            (
                status
                    .and_then(|status| status.available_replicas)
                    .unwrap_or(0),
                status.and_then(|status| status.replicas).unwrap_or(0),
            )
        }
        Err(_) => object.status.as_ref().map_or((0, 0), |status| {
            (status.available_replicas, status.replicas)
        }),
    };

    let status = TorProxyStatus {
        available_replicas,
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: if state.deployment.is_ok() && state.port.is_ok() && state.torrc.is_ok() {
            Some(object.service_name().into())
        } else {
            object
                .status
                .as_ref()
                .and_then(|status| status.hostname.clone())
        },
        label_selector: object.try_label_selector::<TorProxy>()?,
        observed_generation: object.meta().generation,
        replicas,
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}

fn generate_torrc(object: &TorProxy) -> Result<Torrc, TorrcTemplateError> {
    let mut torrc = Torrc::builder()
        .data_dir("${TOR_TMP_DIR}/home/.tor")
        .control_socket("/run/tor/control/socket")
        .cookie_authentication(true)
        .cookie_auth_file("/run/tor/control/cookie");
    if !object.service_ports_http_tunnel().is_empty() {
        torrc = torrc.http_tunnel_port("0.0.0.0:1080");
    }
    torrc = if object.service_ports_socks().is_empty() {
        torrc.default_socks_port("0")
    } else {
        torrc.socks_port("0.0.0.0:9050")
    };
    torrc.render(object.torrc_template_engine(), object.torrc_template())
}

fn generate_config_map(
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
) -> Result<ConfigMap> {
    Ok(ConfigMap {
        metadata: ObjectMeta {
            name: Some(object.config_map_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.config_map_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.config_map_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        data: Some(BTreeMap::from([("torrc".into(), torrc.to_string())])),
        ..Default::default()
    })
}

#[allow(clippy::too_many_lines)]
fn generate_deployment(
    object: &TorProxy,
    config: &Config,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<Deployment> {
    Ok(Deployment {
        metadata: ObjectMeta {
            name: Some(object.deployment_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.deployment_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.deployment_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: Some(DeploymentSpec {
            progress_deadline_seconds: object.deployment_progress_deadline_seconds(),
            replicas: Some(object.deployment_replicas()),
            selector: LabelSelector {
                match_labels: Some(selector_labels.into()),
                ..Default::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    annotations: Some(
                        annotations
                            .clone()
                            .append_reverse(object.deployment_annotations())
                            .into(),
                    ),
                    labels: Some(
                        labels
                            .clone()
                            .append_reverse(object.deployment_labels())
                            .into(),
                    ),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    affinity: object.deployment_affinity(),
                    containers: generate_deployment_containers(object, config),
                    image_pull_secrets: object.deployment_image_pull_secrets(),
                    init_containers: Some(generate_deployment_init_containers(object, config)),
                    node_selector: object.deployment_node_selector(),
                    security_context: Some(object.deployment_security_context()),
                    tolerations: object.deployment_tolerations(),
                    topology_spread_constraints: object.deployment_topology_spread_constraints(),
                    volumes: Some(generate_deployment_volumes(object)),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn generate_deployment_containers(object: &TorProxy, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment_containers();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor");
        container.name = "tor".to_string();
        container.args = Some(vec![
            "-c".into(),
            [
                "mkdir -p -m 700 $TOR_TMP_DIR",
                // torrc
                "mkdir -p $TOR_TMP_DIR/usr/local/etc/tor",
                "envsubst < /etc/configs/torrc > $TOR_TMP_DIR/usr/local/etc/tor/torrc",
                // data directory
                "mkdir -p $TOR_TMP_DIR/home/.tor",
                "chmod 700 $TOR_TMP_DIR/home/.tor",
                // control socket
                "mkdir -p /run/tor/control",
                "chmod 700 /run/tor/control",
                // executable
                "tor -f $TOR_TMP_DIR/usr/local/etc/tor/torrc",
            ]
            .join(" && "),
        ]);
        container.command = Some(vec!["/bin/bash".into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        container.image = Some(config.tor_image.uri.clone());
        container.image_pull_policy = Some(config.tor_image.pull_policy.clone());
        container
            .liveness_probe
            .get_or_insert_with(tor_container_liveness_probe);

        let ports = container.ports.get_or_insert_with(Default::default);

        {
            let port = vec_get_or_insert(ports, |f| match &f.name {
                Some(name) => name == "http-tunnel",
                None => false,
            });
            port.name = Some("http-tunnel".to_string());
            port.container_port = 1080;
            port.protocol = Some("TCP".to_string());
        }

        {
            let port = vec_get_or_insert(ports, |f| match &f.name {
                Some(name) => name == "socks",
                None => false,
            });
            port.name = Some("socks".to_string());
            port.container_port = 9050;
            port.protocol = Some("TCP".to_string());
        }

        container
            .readiness_probe
            .get_or_insert_with(tor_container_readiness_probe);

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-configs");
            volume_mount.name = "etc-configs".to_string();
            volume_mount.mount_path = "/etc/configs".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "opt-tor-operator");
            volume_mount.name = "opt-tor-operator".to_string();
            volume_mount.mount_path = "/opt/tor-operator".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "run-tor");
            volume_mount.name = "run-tor".to_string();
            volume_mount.mount_path = "/run/tor".into();
            volume_mount.read_only = Some(false);
        }
    }

    for container in &mut containers {
        container.security_context = Some(SecurityContext {
            capabilities: Some(Capabilities {
                drop: Some(vec!["ALL".to_string()]),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    containers
}

fn generate_deployment_init_containers(object: &TorProxy, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment_init_containers();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor-operator");
        container.name = "tor-operator".to_string();
        container.args = Some(vec![
            "binary".into(),
            "copy".into(),
            "/opt/tor-operator/tor-operator".into(),
        ]);
        container.command = Some(vec!["tor-operator".into()]);
        container.image = Some(config.tor_operator_image.uri.clone());
        container.image_pull_policy = Some(config.tor_operator_image.pull_policy.clone());

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "opt-tor-operator");
            volume_mount.name = "opt-tor-operator".to_string();
            volume_mount.mount_path = "/opt/tor-operator".into();
            volume_mount.read_only = Some(false);
        }
    }

    for container in &mut containers {
        container.security_context = Some(SecurityContext {
            capabilities: Some(Capabilities {
                drop: Some(vec!["ALL".to_string()]),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    containers
}

fn generate_deployment_volumes(object: &TorProxy) -> Vec<Volume> {
    let mut volumes = object.deployment_volumes();

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs");
        volume.name = "etc-configs".to_string();
        volume.config_map = Some(ConfigMapVolumeSource {
            default_mode: Some(0o400),
            items: Some(vec![KeyToPath {
                key: "torrc".into(),
                mode: Some(0o400),
                path: "torrc".into(),
            }]),
            name: object.config_map_name().into(),
            optional: Some(false),
        });
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "opt-tor-operator");
        volume.name = "opt-tor-operator".to_string();
        volume.empty_dir = Some(EmptyDirVolumeSource::default());
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "run-tor");
        volume.name = "run-tor".to_string();
        volume.empty_dir = Some(EmptyDirVolumeSource::default());
    }

    volumes
}

fn generate_horizontal_pod_autoscaler(
    object: &TorProxy,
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
                api_version: Some(TorProxy::api_version(&()).into()),
                kind: TorProxy::kind(&()).into(),
                name: object.try_name()?.into(),
            },
        }),
        ..Default::default()
    }))
}

fn generate_service(
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<Service> {
    Ok(Service {
        metadata: ObjectMeta {
            name: Some(object.service_name().into()),
            annotations: Some(
                annotations
                    .clone()
                    .append_reverse(object.service_annotations())
                    .into(),
            ),
            labels: Some(
                labels
                    .clone()
                    .append_reverse(object.service_labels())
                    .into(),
            ),
            owner_references: Some(vec![
                object
                    .controller_owner_ref(&())
                    .ok_or(Error::MissingObjectKey("uid"))?,
            ]),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            ports: Some({
                let mut vec = Vec::new();
                vec.append(
                    &mut object
                        .service_ports_http_tunnel()
                        .into_iter()
                        .map(|service_port| ServicePort {
                            name: Some(service_port.name.clone()),
                            port: service_port.port,
                            protocol: Some("TCP".to_string()),
                            target_port: Some(IntOrString::String("http-tunnel".to_string())),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>(),
                );
                vec.append(
                    &mut object
                        .service_ports_socks()
                        .into_iter()
                        .map(|service_port| ServicePort {
                            name: Some(service_port.name.clone()),
                            port: service_port.port,
                            protocol: Some("TCP".to_string()),
                            target_port: Some(IntOrString::String("socks".to_string())),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>(),
                );
                vec
            }),
            selector: Some(selector_labels.into()),
            type_: Some("ClusterIP".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::{
            apps::v1::{DeploymentCondition, DeploymentStatus},
            core::v1::{ExecAction, Probe, ResourceRequirements, VolumeMount},
        },
        apimachinery::pkg::{api::resource::Quantity, apis::meta::v1::Time},
    };

    use super::*;

    #[test]
    fn config_default() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0",
            torrc.to_string()
        );
    }

    #[test]
    fn config_http_tunnel() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "http-tunnel".to_string(),
                        port: 1080,
                        protocol: "HTTP_TUNNEL".to_string(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
HTTPTunnelPort 0.0.0.0:1080
SocksPort 0",
            torrc.to_string()
        );
    }

    #[test]
    fn config_socks() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: "SOCKS".to_string(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0.0.0.0:9050",
            torrc.to_string()
        );
    }

    #[test]
    fn config_http_tunnel_socks() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![
                        TorProxySpecServicePort {
                            name: "http-tunnel".to_string(),
                            port: 1080,
                            protocol: "HTTP_TUNNEL".to_string(),
                        },
                        TorProxySpecServicePort {
                            name: "socks".to_string(),
                            port: 9050,
                            protocol: "SOCKS".to_string(),
                        },
                    ],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
HTTPTunnelPort 0.0.0.0:1080
SocksPort 0.0.0.0:9050",
            torrc.to_string()
        );
    }

    #[test]
    fn config_template_prepend() {
        let object = |template_engine| TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: "SOCKS".to_string(),
                    }],
                    ..Default::default()
                },
                torrc: Some(KubernetesTorrc {
                    template: Some("MetricsPort ${TOR_METRIC_PORT}".into()),
                    template_engine,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let expected = r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0.0.0.0:9050";

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::default()))
                .unwrap()
                .to_string()
        );

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::Prepend))
                .unwrap()
                .to_string()
        );
    }

    #[test]
    fn config_template_placeholder() {
        let object = &TorProxy {
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports: vec![TorProxySpecServicePort {
                        name: "socks".to_string(),
                        port: 9050,
                        protocol: "SOCKS".to_string(),
                    }],
                    ..Default::default()
                },
                torrc: Some(KubernetesTorrc {
                    template: Some(
                        "MetricsPort ${TOR_METRIC_PORT}\n%{generated}\nSocksPolicy accept *\n"
                            .into(),
                    ),
                    template_engine: TorrcTemplateEngine::Placeholder,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(object).unwrap();

        assert_eq!(
            r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0.0.0.0:9050
SocksPolicy accept *
",
            torrc.to_string()
        );
    }

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            deployment: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request.",
                ),
            }),
            port: Ok(()),
            torrc: Ok(()),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_no_ports_and_invalid_torrc_returns_ready_false_and_stalled_with_both_problems() {
        // Arrange
        let state = State {
            deployment: Ok(None),
            port: Err(PortError::NotFound),
            torrc: Err(TorrcTemplateError::PlaceholderNotFound),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Also: The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Also: The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_no_ports_with_unavailable_deployment_returns_only_the_spec_problem() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    conditions: Some(vec![DeploymentCondition {
                        reason: Some("NewReplicaSetAvailable".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    }]),
                    observed_generation: Some(1),
                    replicas: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            })),
            port: Err(PortError::NotFound),
            torrc: Ok(()),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_no_ports_with_available_deployment_returns_the_still_serving_sentence() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                status: Some(DeploymentStatus {
                    available_replicas: Some(1),
                    ..Default::default()
                }),
                ..Default::default()
            })),
            port: Err(PortError::NotFound),
            torrc: Ok(()),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Deployment \"proxy\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Deployment \"proxy\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_unavailable_deployment_returns_ready_false_and_reconciling() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    conditions: Some(vec![DeploymentCondition {
                        reason: Some("NewReplicaSetAvailable".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    }]),
                    observed_generation: Some(1),
                    replicas: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            })),
            port: Ok(()),
            torrc: Ok(()),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "Deployment \"proxy\" has 0/1 available replicas.".into(),
                    observed_generation: Some(3),
                    reason: "Unavailable".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"proxy\" has 0/1 available replicas.".into(),
                    observed_generation: Some(3),
                    reason: "Unavailable".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_available_deployment_returns_ready_true_with_its_message() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    available_replicas: Some(1),
                    conditions: Some(vec![DeploymentCondition {
                        reason: Some("NewReplicaSetAvailable".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    }]),
                    observed_generation: Some(1),
                    replicas: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            })),
            port: Ok(()),
            torrc: Ok(()),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                message: "Deployment \"proxy\" has 1/1 available replicas.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            },]
        );
    }

    fn config() -> Config {
        Config {
            tor_image: ImageConfig {
                pull_policy: "tor-pull-policy".into(),
                uri: "tor:tag".into(),
            },
            tor_operator_image: ImageConfig {
                pull_policy: "tor-operator-pull-policy".into(),
                uri: "tor-operator:tag".into(),
            },
        }
    }

    fn tor_operator_init_container(resources: Option<ResourceRequirements>) -> Container {
        Container {
            args: Some(vec![
                "binary".into(),
                "copy".into(),
                "/opt/tor-operator/tor-operator".into(),
            ]),
            command: Some(vec!["tor-operator".into()]),
            image: Some("tor-operator:tag".into()),
            image_pull_policy: Some("tor-operator-pull-policy".into()),
            name: "tor-operator".into(),
            resources,
            security_context: Some(SecurityContext {
                capabilities: Some(Capabilities {
                    drop: Some(vec!["ALL".into()]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            volume_mounts: Some(vec![VolumeMount {
                mount_path: "/opt/tor-operator".into(),
                name: "opt-tor-operator".into(),
                read_only: Some(false),
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    #[test]
    fn generate_deployment_containers_customer_readiness_probe_returns_kept() {
        // Arrange
        let probe = Probe {
            exec: Some(ExecAction {
                command: Some(vec!["customer".to_string()]),
            }),
            ..Default::default()
        };
        let object = &TorProxy {
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
                    containers: Some(vec![Container {
                        name: "tor".into(),
                        readiness_probe: Some(probe.clone()),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers.iter().find(|f| f.name == "tor").unwrap();

        // Assert
        assert_eq!(
            (
                actual.liveness_probe.clone(),
                actual.readiness_probe.clone()
            ),
            (Some(tor_container_liveness_probe()), Some(probe))
        );
    }

    #[test]
    fn generate_deployment_containers_default_returns_run_tor_mount() {
        // Arrange
        let object = &TorProxy::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers
            .iter()
            .find(|f| f.name == "tor")
            .and_then(|f| f.volume_mounts.as_ref())
            .and_then(|f| f.iter().find(|f| f.name == "run-tor"));

        // Assert
        assert_eq!(
            actual,
            Some(&VolumeMount {
                mount_path: "/run/tor".into(),
                name: "run-tor".into(),
                read_only: Some(false),
                ..Default::default()
            })
        );
    }

    #[test]
    fn generate_deployment_containers_default_returns_tor_check_probes() {
        // Arrange
        let object = &TorProxy::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let actual = containers.iter().find(|f| f.name == "tor").unwrap();

        // Assert
        assert_eq!(
            (
                actual.liveness_probe.clone(),
                actual.readiness_probe.clone()
            ),
            (
                Some(tor_container_liveness_probe()),
                Some(tor_container_readiness_probe())
            )
        );
    }

    #[test]
    fn generate_deployment_init_containers_customer_tor_operator_returns_merged() {
        // Arrange
        let resources = ResourceRequirements {
            limits: Some(BTreeMap::from([(
                "memory".to_string(),
                Quantity("1Mi".to_string()),
            )])),
            ..Default::default()
        };
        let object = &TorProxy {
            spec: TorProxySpec {
                deployment: Some(TorProxySpecDeployment {
                    init_containers: Some(vec![Container {
                        image: Some("customer:tag".into()),
                        name: "tor-operator".into(),
                        resources: Some(resources.clone()),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = generate_deployment_init_containers(object, &config());

        // Assert
        assert_eq!(actual, vec![tor_operator_init_container(Some(resources))]);
    }

    #[test]
    fn generate_deployment_init_containers_default_returns_tor_operator() {
        // Arrange
        let object = &TorProxy::default();

        // Act
        let actual = generate_deployment_init_containers(object, &config());

        // Assert
        assert_eq!(actual, vec![tor_operator_init_container(None)]);
    }

    #[test]
    fn generate_deployment_volumes_default_returns_run_tor() {
        // Arrange
        let object = &TorProxy {
            metadata: ObjectMeta {
                name: Some("a".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let volumes = generate_deployment_volumes(object);
        let actual = volumes.iter().find(|f| f.name == "run-tor");

        // Assert
        assert_eq!(
            actual,
            Some(&Volume {
                empty_dir: Some(EmptyDirVolumeSource::default()),
                name: "run-tor".into(),
                ..Default::default()
            })
        );
    }
}
