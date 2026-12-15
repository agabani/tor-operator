use std::{collections::BTreeMap, sync::Arc, time::Duration};

use futures::StreamExt;
use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{
            Affinity, Capabilities, ConfigMap, ConfigMapVolumeSource, Container,
            EmptyDirVolumeSource, KeyToPath, LocalObjectReference, PodSecurityContext, PodSpec,
            PodTemplateSpec, SecretVolumeSource, SecurityContext, Toleration,
            TopologySpreadConstraint, Volume,
        },
    },
    apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
    apimachinery::pkg::apis::meta::v1::{Condition, LabelSelector},
    jiff::Timestamp,
};
use kube::{
    Client, CustomResource, CustomResourceExt, Resource, ResourceExt,
    core::{ObjectMeta, PartialObjectMeta},
    runtime::{
        Controller, controller::Action, events::Recorder, reflector::ObjectRef,
        watcher::Config as WatcherConfig,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    collections::vec_get_or_insert,
    kubernetes::{
        self, Annotations, Api, ConditionsExt, ErrorBackoff, Failure, Labels, Object, Problem,
        Readiness, ReadyEvent, Reason, Resource as KubernetesResource, ResourceName,
        SelectorLabels, Subset, Torrc as KubernetesTorrc, TorrcTemplateEngine, conditions,
        deployment_outcome, error_policy, owned_watcher_config, pod_security_context,
        publish_event, readiness, tor_container_liveness_probe, tor_container_readiness_probe,
        tor_env,
    },
    metrics::Metrics,
    onion_key::{OnionKey, onion_key_outcome},
    tor::{ConfigYaml, ConfigYamlService, ConfigYamlServiceInstance, Torrc, TorrcTemplateError},
};

/*
 * ============================================================================
 * Custom Resource Definition
 * ============================================================================
 */
/// # `OnionBalance`
///
/// An `OnionBalance` is an abstraction of a Tor Onion Balance.
///
/// Tor Onion Balance is the best way to load balance Tor Onion Services. The
/// load of introduction and rendezvous requests gets distributed across
/// multiple hosts while also increasing resiliency by eliminating single
/// points of failure.
#[allow(clippy::module_name_repetitions)]
#[derive(CustomResource, JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[kube(
    derive = "Default",
    derive = "PartialEq",
    group = "tor.agabani.co.uk",
    kind = "OnionBalance",
    namespaced,
    printcolumn = r#"{"name":"Hostname", "type":"string", "description":"The hostname of the OnionBalance", "jsonPath":".status.hostname"}"#,
    printcolumn = r#"{"name":"OnionServices", "type":"number", "description":"Number of OnionServices", "jsonPath":".status.onionServices"}"#,
    printcolumn = r#"{"name":"Ready", "type":"string", "description":"Whether the OnionBalance is ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name":"Reason", "type":"string", "description":"Why the OnionBalance is or isn't ready", "jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
    printcolumn = r#"{"name":"Message", "type":"string", "description":"Details of the Ready condition", "priority":1, "jsonPath":".status.conditions[?(@.type==\"Ready\")].message"}"#,
    status = "OnionBalanceStatus",
    version = "v1"
)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceSpec {
    /// Config Map settings.
    pub config_map: Option<OnionBalanceSpecConfigMap>,

    /// Deployment settings.
    pub deployment: Option<OnionBalanceSpecDeployment>,

    /// `OnionKey` settings.
    pub onion_key: OnionBalanceSpecOnionKey,

    /// `OnionService` part of the `OnionBalance` load balancing.
    pub onion_services: Vec<OnionBalanceSpecOnionService>,

    /// Tor torrc settings.
    pub torrc: Option<KubernetesTorrc>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceSpecConfigMap {
    /// Annotations is an unstructured key value map stored with a resource that may be set by external tools to store and retrieve arbitrary metadata. They are not queryable and should be preserved when modifying objects. More info: <http://kubernetes.io/docs/user-guide/annotations>
    pub annotations: Option<BTreeMap<String, String>>,

    /// Map of string keys and values that can be used to organize and categorize (scope and select) objects. May match selectors of replication controllers and services. More info: <http://kubernetes.io/docs/user-guide/labels>
    pub labels: Option<BTreeMap<String, String>>,

    /// Name of the Config Map.
    ///
    /// Default: name of the `OnionBalance`
    pub name: Option<String>,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceSpecDeployment {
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
    /// Default: name of the `OnionBalance`
    pub name: Option<String>,

    /// `NodeSelector` is a selector which must be true for the pod to fit on a node. Selector which must match a node's labels for the pod to be scheduled on that node. More info: <https://kubernetes.io/docs/concepts/configuration/assign-pod-node/>
    pub node_selector: Option<std::collections::BTreeMap<String, String>>,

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

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceSpecOnionKey {
    /// Name of the `OnionKey`.
    pub name: String,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceSpecOnionService {
    /// `OnionKey` reference of the `OnionService`.
    pub onion_key: OnionBalanceSpecOnionServiceOnionKey,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceSpecOnionServiceOnionKey {
    /// Hostname value of the `OnionKey`.
    ///
    /// Example: "abcdefg.onion"
    pub hostname: String,
}

#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionBalanceStatus {
    /// Conditions describing the state of the `OnionBalance`.
    ///
    /// `Ready` is always present. `Reconciling` and `Stalled` are present only
    /// when `True`.
    ///
    /// - `Ready=True`: ready.
    /// - `Ready=Unknown`, `Reconciling=True`: progressing; expected to finish
    ///   by itself. Reasons: `OnionKeyPending`, `RolloutInProgress`,
    ///   `WaitingForReplicas`.
    /// - `Ready=False`, `Reconciling=True`: blocked; retrying, may clear without
    ///   a change. Reasons: `OnionKeyNotFound`, `OnionKeyNotReady`,
    ///   `ReplicaFailure`, `Unavailable`, `ReconcileError`.
    /// - `Ready=False`, `Stalled=True`: stalled; needs a change. Reasons:
    ///   `OnionKeyStalled`, `TorrcTemplateInvalid`, `ApplyRejected`,
    ///   `ProgressDeadlineExceeded`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,

    /// The onion hostname being served.
    ///
    /// Set once the `OnionKey` is ready, and kept while it is not.
    pub hostname: Option<String>,

    /// The `metadata.generation` this status was computed from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// Number of `OnionServices`.
    pub onion_services: i32,
}

impl OnionBalance {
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
    pub fn onion_key_name(&self) -> ResourceName {
        ResourceName::from(&self.spec.onion_key.name)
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

    fn status(&self) -> Option<&Self::Status> {
        self.status.as_ref()
    }
}

impl Subset for OnionBalanceSpec {
    fn is_subset(&self, superset: &Self) -> bool {
        self == superset
    }
}

#[must_use]
pub fn generate_custom_resource_definition() -> CustomResourceDefinition {
    OnionBalance::crd()
}

/*
 * ============================================================================
 * Config
 * ============================================================================
 */
pub struct Config {
    pub onion_balance_image: ImageConfig,
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub struct ImageConfig {
    pub pull_policy: String,
    pub uri: String,
}

/*
 * ============================================================================
 * Outcome
 * ============================================================================
 */
/// What an owned `OnionBalance` means for the resource that owns it: the
/// `OnionBalance` when it is ready, otherwise the problem.
pub(crate) fn onion_balance_outcome(
    name: &ResourceName,
    onion_balance: Option<OnionBalance>,
) -> Result<OnionBalance, Problem> {
    let Some(onion_balance) = onion_balance else {
        return Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" is being created."),
        ));
    };

    let status = onion_balance.status.as_ref();

    match readiness(
        onion_balance.meta().generation,
        status.and_then(|status| status.observed_generation),
        status.map_or(&[], |status| &status.conditions),
    ) {
        Readiness::NotObserved => Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" has not observed the latest change yet."),
        )),
        Readiness::NotReady(message) => Err(Problem::new(
            Reason::OnionBalanceNotReady,
            format!("OnionBalance \"{name}\" is not ready: {message}"),
        )),
        Readiness::Progressing(message) => Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" is progressing: {message}"),
        )),
        Readiness::Ready => Ok(onion_balance),
        Readiness::Stalled(message) => Err(Problem::new(
            Reason::OnionBalanceStalled,
            format!("OnionBalance \"{name}\" is stalled: {message}"),
        )),
    }
}

/*
 * ============================================================================
 * Controller
 * ============================================================================
 */
pub async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    metrics.kubernetes_api_usage_count::<OnionBalance>("watch");
    metrics.kubernetes_api_usage_count::<ConfigMap>("watch");
    metrics.kubernetes_api_usage_count::<Deployment>("watch");
    metrics.kubernetes_api_usage_count::<OnionKey>("watch");

    let controller = Controller::new(
        kube::Api::<OnionBalance>::all(client.clone()),
        WatcherConfig::default(),
    );
    let store = controller.store();
    metrics.observe_conditions(controller.store());

    controller
        .owns(
            kube::Api::<ConfigMap>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<Deployment>::all(client.clone()),
            owned_watcher_config(),
        )
        .watches(
            kube::Api::<PartialObjectMeta<OnionKey>>::all(client.clone()),
            WatcherConfig::default(),
            move |onion_key| onion_balances_referencing(&onion_key, &store.state()),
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

fn onion_balances_referencing(
    onion_key: &PartialObjectMeta<OnionKey>,
    onion_balances: &[Arc<OnionBalance>],
) -> Vec<ObjectRef<OnionBalance>> {
    onion_balances
        .iter()
        .filter(|onion_balance| {
            onion_balance.namespace() == onion_key.namespace()
                && Some(&onion_balance.spec.onion_key.name) == onion_key.metadata.name.as_ref()
        })
        .map(|onion_balance| ObjectRef::from_obj(onion_balance.as_ref()))
        .collect()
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
    applied: Result<Applied, Failure>,
    torrc: Result<(), TorrcTemplateError>,
}

struct Applied {
    deployment: Option<Deployment>,
    onion_key: Result<OnionKey, Problem>,
}

impl State {
    fn action(&self) -> Action {
        if self
            .applied
            .as_ref()
            .is_ok_and(|applied| applied.onion_key.is_ok())
        {
            Action::requeue(Duration::from_hours(1))
        } else {
            Action::requeue(Duration::from_secs(5))
        }
    }

    fn conditions(&self, object: &OnionBalance, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;

        let applied = match &self.applied {
            Ok(applied) => applied,
            Err(failure) => {
                return conditions(std::slice::from_ref(&failure.problem), "", generation, now);
            }
        };

        let mut problems = vec![];

        if let Err(problem) = &applied.onion_key {
            problems.push(problem.clone());
        }

        if let Err(error) = &self.torrc {
            problems.push(Problem::new(
                Reason::TorrcTemplateInvalid,
                format!("The torrc template is invalid: {error}."),
            ));
        }

        let deployment_name = object.deployment_name();

        if !problems.is_empty() {
            let serving = applied
                .deployment
                .as_ref()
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

        match deployment_outcome(&deployment_name, applied.deployment.as_ref()) {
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
async fn reconciler(object: Arc<OnionBalance>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(OnionBalance::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let config_yaml = generate_config_yaml(&object);
    let torrc = generate_torrc(&object);

    let labels = object.try_labels()?;
    let selector_labels = object.try_selector_labels()?;

    let applied: Result<_, Failure> = async {
        // OnionKey
        let onion_key = reconcile_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            ),
            &object,
        )
        .await?;

        let deployment = if let Ok(onion_key) = &onion_key
            && let Ok(torrc) = &torrc
        {
            let annotations = Annotations::new()
                .add(&config_yaml)
                .add_opt(onion_key.hostname().as_ref())
                .add(torrc);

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
                &config_yaml,
            )
            .await?;

            // Deployment
            reconcile_deployment(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &ctx.config,
                &object,
                &annotations,
                &labels,
                &selector_labels,
                onion_key,
            )
            .await?
        } else {
            Api::<Deployment>::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            )
            .get_opt(&object.deployment_name())
            .await
            .inspect_err(|error| tracing::warn!(%error, "failed to read the deployment"))
            .ok()
            .flatten()
        };

        Ok(Applied {
            deployment,
            onion_key,
        })
    }
    .await;

    let applied = match applied {
        Ok(applied) => Ok(applied),
        Err(failure) => {
            if failure.is_transient() && !ctx.error_backoff.should_report(object.as_ref()) {
                return Err(failure.error);
            }

            Err(failure)
        }
    };

    // OnionBalance
    let state = State {
        applied,
        torrc: torrc.map(|_| ()),
    };

    let reported = state.applied.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_onion_balance(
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

    if let Err(failure) = state.applied {
        return Err(failure.error);
    }

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_onion_key(
    api: &Api<OnionKey>,
    object: &OnionBalance,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(&object.onion_key_name())
        .await
        .map_err(|error| Failure::new("OnionKey", &object.onion_key_name(), error))?;

    Ok(onion_key_outcome(&object.onion_key_name(), onion_key))
}

async fn reconcile_config_map(
    api: &Api<ConfigMap>,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("ConfigMap", &object.config_map_name(), error);
    let config_map =
        generate_config_map(object, annotations, labels, torrc, config_yaml).map_err(failed)?;
    api.sync(object, [((), config_map)].into())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
) -> Result<Option<Deployment>, Failure> {
    let failed = |error| Failure::new("Deployment", &object.deployment_name(), error);
    let deployment = generate_deployment(
        object,
        config,
        annotations,
        labels,
        selector_labels,
        onion_key,
    )
    .map_err(failed)?;
    let mut deployments = api
        .sync(object, [((), deployment)].into())
        .await
        .map_err(failed)?;
    Ok(deployments.remove(&()))
}

async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    recorder: &Recorder,
    object: &OnionBalance,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let status = OnionBalanceStatus {
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: if let Ok(Applied {
            onion_key: Ok(onion_key),
            ..
        }) = &state.applied
        {
            onion_key.hostname().as_ref().map(ToString::to_string)
        } else {
            object
                .status
                .as_ref()
                .and_then(|status| status.hostname.clone())
        },
        observed_generation: object.meta().generation,
        onion_services: i32::try_from(object.spec.onion_services.len())
            .expect("onion_services count cannot realistically exceed i32::MAX"),
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}

fn generate_torrc(object: &OnionBalance) -> Result<Torrc, TorrcTemplateError> {
    Torrc::builder()
        .data_dir("${TOR_TMP_DIR}/home/.tor")
        .control_socket("/run/tor/control/socket")
        .cookie_authentication(true)
        .cookie_auth_file("/run/tor/control/cookie")
        .default_socks_port("0")
        .render(object.torrc_template_engine(), object.torrc_template())
}

fn generate_config_yaml(object: &OnionBalance) -> ConfigYaml {
    ConfigYaml {
        services: vec![ConfigYamlService {
            instances: object
                .spec
                .onion_services
                .iter()
                .map(|service| ConfigYamlServiceInstance {
                    address: service.onion_key.hostname.clone(),
                    name: service.onion_key.hostname.clone(),
                })
                .collect(),
            key: "${TOR_TMP_DIR}/var/lib/tor/hidden_service/hs_ed25519_secret_key".into(),
        }],
    }
}

fn generate_config_map(
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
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
        data: Some(BTreeMap::from([
            ("torrc".into(), torrc.to_string()),
            ("config.yaml".into(), config_yaml.to_string()),
        ])),
        ..Default::default()
    })
}

fn generate_deployment(
    object: &OnionBalance,
    config: &Config,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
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
            replicas: Some(1),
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
                    volumes: Some(generate_deployment_volumes(object, onion_key)),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn generate_deployment_containers(object: &OnionBalance, config: &Config) -> Vec<Container> {
    let mut containers = object.deployment_containers();

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "onionbalance");
        container.name = "onionbalance".to_string();
        container.args= Some(vec![
            "-c".into(),
            [
                "mkdir -p -m 700 $TOR_TMP_DIR",
                // hidden_service
                "mkdir -p $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "chmod 700 $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "cp -L /etc/secrets/* $TOR_TMP_DIR/var/lib/tor/hidden_service",
                // config.yaml
                "mkdir -p $TOR_TMP_DIR/usr/local/etc/onionbalance",
                "envsubst < /etc/configs/config.yaml > $TOR_TMP_DIR/usr/local/etc/onionbalance/config.yaml",
                // tor has a consensus
                "/opt/tor-operator/tor-operator tor wait enough-dir-info",
                // executable
                "onionbalance -v info -c $TOR_TMP_DIR/usr/local/etc/onionbalance/config.yaml -s /run/tor/control/socket"]
            .join(" && "),
        ]);
        container.command = Some(vec!["/bin/bash".into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        container.image = Some(config.onion_balance_image.uri.clone());
        container.image_pull_policy = Some(config.onion_balance_image.pull_policy.clone());

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-secrets");
            volume_mount.name = "etc-secrets".to_string();
            volume_mount.mount_path = "/etc/secrets".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount =
                vec_get_or_insert(volume_mounts, |f| f.name == "etc-configs-onionbalance");
            volume_mount.name = "etc-configs-onionbalance".to_string();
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
            volume_mount.read_only = Some(true);
        }
    }

    {
        let container = vec_get_or_insert(&mut containers, |f| f.name == "tor");
        container.name = "tor".to_string();
        container.args = Some(vec![
            "-c".into(),
            [
                "mkdir -p -m 700 $TOR_TMP_DIR",
                // hidden_service
                "mkdir -p $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "chmod 700 $TOR_TMP_DIR/var/lib/tor/hidden_service",
                "cp -L /etc/secrets/* $TOR_TMP_DIR/var/lib/tor/hidden_service",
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
        container
            .readiness_probe
            .get_or_insert_with(tor_container_readiness_probe);

        let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-secrets");
            volume_mount.name = "etc-secrets".to_string();
            volume_mount.mount_path = "/etc/secrets".into();
            volume_mount.read_only = Some(true);
        }

        {
            let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == "etc-configs-tor");
            volume_mount.name = "etc-configs-tor".to_string();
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

fn generate_deployment_init_containers(object: &OnionBalance, config: &Config) -> Vec<Container> {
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

#[must_use]
pub fn generate_deployment_volumes(object: &OnionBalance, onion_key: &OnionKey) -> Vec<Volume> {
    let mut volumes = object.deployment_volumes();

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-secrets");
        volume.name = "etc-secrets".to_string();
        volume.secret = Some(SecretVolumeSource {
            default_mode: Some(0o400),
            items: Some(vec![
                KeyToPath {
                    key: "hostname".into(),
                    mode: Some(0o400),
                    path: "hostname".into(),
                },
                KeyToPath {
                    key: "hs_ed25519_public_key".into(),
                    mode: Some(0o400),
                    path: "hs_ed25519_public_key".into(),
                },
                KeyToPath {
                    key: "hs_ed25519_secret_key".into(),
                    mode: Some(0o400),
                    path: "hs_ed25519_secret_key".into(),
                },
            ]),
            optional: Some(false),
            secret_name: Some(onion_key.secret_name().into()),
        });
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs-onionbalance");
        volume.name = "etc-configs-onionbalance".to_string();
        volume.config_map = Some(ConfigMapVolumeSource {
            default_mode: Some(0o400),
            items: Some(vec![KeyToPath {
                key: "config.yaml".into(),
                mode: Some(0o400),
                path: "config.yaml".into(),
            }]),
            name: object.config_map_name().into(),
            optional: Some(false),
        });
    }

    {
        let volume = vec_get_or_insert(&mut volumes, |f| f.name == "etc-configs-tor");
        volume.name = "etc-configs-tor".to_string();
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
    use crate::onion_key::{OnionKeySpec, OnionKeySpecSecret};

    #[test]
    fn config_default() {
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                onion_services: vec![
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: "hostname1.onion".into(),
                        },
                    },
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: "hostname2.onion".into(),
                        },
                    },
                    OnionBalanceSpecOnionService {
                        onion_key: OnionBalanceSpecOnionServiceOnionKey {
                            hostname: "hostname3.onion".into(),
                        },
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };

        let config_yaml = generate_config_yaml(&object);

        assert_eq!(
            r"services:
- instances:
  - address: hostname1.onion
    name: hostname1.onion
  - address: hostname2.onion
    name: hostname2.onion
  - address: hostname3.onion
    name: hostname3.onion
  key: ${TOR_TMP_DIR}/var/lib/tor/hidden_service/hs_ed25519_secret_key
",
            config_yaml.to_string()
        );

        let torrc = generate_torrc(&object).unwrap();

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
    fn config_template_prepend() {
        let object = |template_engine| OnionBalance {
            spec: OnionBalanceSpec {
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
SocksPort 0";

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::default()))
                .unwrap()
                .to_string(),
        );

        assert_eq!(
            expected,
            generate_torrc(&object(TorrcTemplateEngine::Prepend))
                .unwrap()
                .to_string(),
        );
    }

    #[test]
    fn config_template_placeholder() {
        let object = OnionBalance {
            spec: OnionBalanceSpec {
                torrc: Some(KubernetesTorrc {
                    template: Some(
                        "MetricsPort ${TOR_METRIC_PORT}\n%{generated}\nSafeLogging 1\n".into(),
                    ),
                    template_engine: TorrcTemplateEngine::Placeholder,
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let torrc = generate_torrc(&object).unwrap();

        assert_eq!(
            r"MetricsPort ${TOR_METRIC_PORT}
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
SafeLogging 1
",
            torrc.to_string()
        );
    }

    fn config() -> Config {
        Config {
            onion_balance_image: ImageConfig {
                pull_policy: "onion-balance-pull-policy".into(),
                uri: "onion-balance:tag".into(),
            },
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
        let object = &OnionBalance {
            spec: OnionBalanceSpec {
                deployment: Some(OnionBalanceSpecDeployment {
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
    fn generate_deployment_containers_default_returns_run_tor_mounts() {
        // Arrange
        let object = &OnionBalance::default();

        // Act
        let containers = generate_deployment_containers(object, &config());
        let mount = |name: &str| {
            containers
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.volume_mounts.as_ref())
                .and_then(|f| f.iter().find(|f| f.name == "run-tor"))
                .cloned()
        };
        let actual = (mount("onionbalance"), mount("tor"));

        // Assert
        assert_eq!(
            actual,
            (
                Some(VolumeMount {
                    mount_path: "/run/tor".into(),
                    name: "run-tor".into(),
                    read_only: Some(true),
                    ..Default::default()
                }),
                Some(VolumeMount {
                    mount_path: "/run/tor".into(),
                    name: "run-tor".into(),
                    read_only: Some(false),
                    ..Default::default()
                })
            )
        );
    }

    #[test]
    fn generate_deployment_containers_default_returns_tor_check_probes() {
        // Arrange
        let object = &OnionBalance::default();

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
        let object = &OnionBalance {
            spec: OnionBalanceSpec {
                deployment: Some(OnionBalanceSpecDeployment {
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
        let object = &OnionBalance::default();

        // Act
        let actual = generate_deployment_init_containers(object, &config());

        // Assert
        assert_eq!(actual, vec![tor_operator_init_container(None)]);
    }

    #[test]
    fn generate_deployment_volumes_default_returns_run_tor() {
        // Arrange
        let metadata = ObjectMeta {
            name: Some("a".into()),
            ..Default::default()
        };
        let object = &OnionBalance {
            metadata: metadata.clone(),
            ..Default::default()
        };
        let onion_key = &OnionKey {
            metadata,
            ..Default::default()
        };

        // Act
        let volumes = generate_deployment_volumes(object, onion_key);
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

    #[test]
    fn onion_balances_referencing_same_namespace_and_name_returns_the_onion_balance() {
        // Arrange
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("balance-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_balances = vec![Arc::new(OnionBalance {
            metadata: ObjectMeta {
                name: Some("balance".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "balance-key".into(),
                },
                ..Default::default()
            },
            status: None,
        })];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("balance").within("shop")]);
    }

    #[test]
    fn onion_balances_referencing_other_namespace_returns_nothing() {
        // Arrange
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("balance-key".into()),
                namespace: Some("blog".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_balances = vec![Arc::new(OnionBalance {
            metadata: ObjectMeta {
                name: Some("balance".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "balance-key".into(),
                },
                ..Default::default()
            },
            status: None,
        })];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![]);
    }

    #[test]
    fn onion_balances_referencing_other_name_returns_nothing() {
        // Arrange
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("blog-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_balances = vec![Arc::new(OnionBalance {
            metadata: ObjectMeta {
                name: Some("balance".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "balance-key".into(),
                },
                ..Default::default()
            },
            status: None,
        })];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![]);
    }

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            applied: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile Deployment \"balance\": admission webhook \"policy.example.com\" denied the request.",
                ),
            }),
            torrc: Ok(()),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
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
                    message: "Failed to reconcile Deployment \"balance\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile Deployment \"balance\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_key_not_found_and_invalid_torrc_returns_ready_false_and_stalled_with_both_problems()
     {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                deployment: None,
                onion_key: Err(Problem::new(
                    Reason::OnionKeyNotFound,
                    "OnionKey \"balance-key\" was not found.",
                )),
            }),
            torrc: Err(TorrcTemplateError::PlaceholderNotFound),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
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
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey \"balance-key\" was not found.".into(),
                    observed_generation: Some(3),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey \"balance-key\" was not found.".into(),
                    observed_generation: Some(3),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_key_pending_with_available_deployment_returns_the_still_serving_sentence() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                deployment: Some(Deployment {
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
                }),
                onion_key: Err(Problem::new(
                    Reason::OnionKeyPending,
                    "OnionKey \"balance-key\" has not observed the latest change yet.",
                )),
            }),
            torrc: Ok(()),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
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
                    message: "OnionKey \"balance-key\" has not observed the latest change yet. Deployment \"balance\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyPending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionKey \"balance-key\" has not observed the latest change yet. Deployment \"balance\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyPending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_unavailable_deployment_returns_ready_false_and_reconciling() {
        // Arrange
        let onion_key = OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "balance-key".into(),
                },
            },
            status: None,
        };
        let state = State {
            applied: Ok(Applied {
                deployment: Some(Deployment {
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
                }),
                onion_key: Ok(onion_key),
            }),
            torrc: Ok(()),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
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
                    message: "Deployment \"balance\" has 0/1 available replicas.".into(),
                    observed_generation: Some(3),
                    reason: "Unavailable".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"balance\" has 0/1 available replicas.".into(),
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
        let onion_key = OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "balance-key".into(),
                },
            },
            status: None,
        };
        let state = State {
            applied: Ok(Applied {
                deployment: Some(Deployment {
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
                }),
                onion_key: Ok(onion_key),
            }),
            torrc: Ok(()),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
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
                message: "Deployment \"balance\" has 1/1 available replicas.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            },]
        );
    }

    #[test]
    fn onion_balance_outcome_missing_returns_onion_balance_pending() {
        // Arrange

        // Act
        let actual = onion_balance_outcome(&ResourceName::from("shop".to_string()), None);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" is being created."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_without_status_returns_onion_balance_pending() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: None,
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" has not observed the latest change yet."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_stalled_returns_onion_balance_stalled() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(1),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(1),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalanceStalled,
                "OnionBalance \"shop\" is stalled: The torrc template is invalid: template has no line consisting only of %{generated}."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_not_ready_returns_onion_balance_not_ready() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"shop\" has 0/1 available replicas.".into(),
                    observed_generation: Some(1),
                    reason: "Unavailable".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalanceNotReady,
                "OnionBalance \"shop\" is not ready: Deployment \"shop\" has 0/1 available replicas."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_ready_unknown_returns_onion_balance_pending() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"shop\" is rolling out: 0/1 replicas updated.".into(),
                    observed_generation: Some(1),
                    reason: "RolloutInProgress".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" is progressing: Deployment \"shop\" is rolling out: 0/1 replicas updated."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_ready_returns_the_onion_balance() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"shop\" has 1/1 available replicas.".into(),
                    observed_generation: Some(1),
                    reason: "Ready".into(),
                    status: "True".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = onion_balance_outcome(
            &ResourceName::from("shop".to_string()),
            Some(onion_balance.clone()),
        );

        // Assert
        assert_eq!(actual, Ok(onion_balance));
    }
}
