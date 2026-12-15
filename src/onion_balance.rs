use std::{collections::BTreeMap, sync::Arc, time::Duration};

use futures::StreamExt;
use k8s_openapi::{
    api::{
        apps::v1::{Deployment, DeploymentSpec},
        core::v1::{
            Affinity, Capabilities, ConfigMap, ConfigMapVolumeSource, Container, ExecAction,
            KeyToPath, LocalObjectReference, PodSecurityContext, PodSpec, PodTemplateSpec, Probe,
            SecretVolumeSource, SecurityContext, Toleration, TopologySpreadConstraint, Volume,
        },
    },
    apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
    apimachinery::pkg::apis::meta::v1::{Condition, LabelSelector, Time},
    jiff::Timestamp,
};
use kube::{
    Client, CustomResource, CustomResourceExt, Resource,
    core::ObjectMeta,
    runtime::{Controller, controller::Action, watcher::Config as WatcherConfig},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    collections::vec_get_or_insert,
    kubernetes::{
        self, Annotations, Api, ConditionsExt, ErrorBackoff, Labels, Object,
        Resource as KubernetesResource, ResourceName, SelectorLabels, Subset,
        Torrc as KubernetesTorrc, TorrcTemplateEngine, error_policy, owned_watcher_config,
        pod_security_context, tor_env,
    },
    metrics::Metrics,
    onion_key::OnionKey,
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
    printcolumn = r#"{"name":"State", "type":"string", "description":"Human readable description of state", "jsonPath":".status.summary.Initialized"}"#,
    printcolumn = r#"{"name":"Age", "type":"date", "jsonPath":".metadata.creationTimestamp"}"#,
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
    /// Represents the latest available observations of a deployment's current state.
    ///
    /// ### Initialized
    ///
    /// `OnionKeyNotFound`, `OnionKeyHostnameNotFound`, `TorrcTemplateInvalid`, `Initialized`
    ///
    /// ### `OnionKey`
    ///
    /// `NotFound`, `HostnameNotFound`, `Ready`
    ///
    /// ### Torrc
    ///
    /// `TemplateInvalid`, `Ready`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,

    /// `OnionKey` hostname.
    ///
    /// The hostname is only populated once the `OnionKey` is ready.
    pub hostname: Option<String>,

    /// Number of `OnionServices`.
    pub onion_services: i32,

    /// Represents the latest available observations of a deployment's current state.
    #[serde(default)]
    pub summary: BTreeMap<String, String>,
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
    pub fn status_conditions(&self) -> Option<&Vec<Condition>> {
        self.status.as_ref().map(|f| f.conditions.as_ref())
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
    metrics.kubernetes_api_usage_count::<OnionBalance>("watch");
    metrics.kubernetes_api_usage_count::<ConfigMap>("watch");
    metrics.kubernetes_api_usage_count::<Deployment>("watch");
    Controller::new(
        kube::Api::<OnionBalance>::all(client.clone()),
        WatcherConfig::default(),
    )
    .owns(
        kube::Api::<ConfigMap>::all(client.clone()),
        owned_watcher_config(),
    )
    .owns(
        kube::Api::<Deployment>::all(client.clone()),
        owned_watcher_config(),
    )
    .shutdown_on_signal()
    .run(
        reconciler,
        error_policy,
        Arc::new(Context {
            client,
            config,
            error_backoff: ErrorBackoff::default(),
            metrics,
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
    onion_key: Result<Box<OnionKey>, OnionKeyError>,
    torrc: Result<Torrc, TorrcTemplateError>,
}

enum OnionKeyError {
    HostnameNotFound,
    NotFound,
}

impl State {
    fn action(&self) -> Action {
        match self.onion_key {
            Err(_) => Action::requeue(Duration::from_secs(5)),
            Ok(_) => Action::requeue(Duration::from_hours(1)),
        }
    }

    fn conditions(&self, generation: Option<i64>) -> Vec<Condition> {
        let mut conditions = vec![];
        let now = Timestamp::now();

        match &self.onion_key {
            Err(OnionKeyError::HostnameNotFound) => {
                conditions.push(Condition {
                    last_transition_time: Time(now),
                    message: "The OnionKey does not have a hostname.".into(),
                    observed_generation: generation,
                    reason: "HostnameNotFound".into(),
                    status: "False".into(),
                    type_: "OnionKey".into(),
                });
            }
            Err(OnionKeyError::NotFound) => {
                conditions.push(Condition {
                    last_transition_time: Time(now),
                    message: "The OnionKey was not found.".into(),
                    observed_generation: generation,
                    reason: "NotFound".into(),
                    status: "False".into(),
                    type_: "OnionKey".into(),
                });
            }
            Ok(_) => {
                conditions.push(Condition {
                    last_transition_time: Time(now),
                    message: "The OnionKey is ready.".into(),
                    observed_generation: generation,
                    reason: "Ready".into(),
                    status: "True".into(),
                    type_: "OnionKey".into(),
                });
            }
        }

        match &self.torrc {
            Err(error) => {
                conditions.push(Condition {
                    last_transition_time: Time(now),
                    message: format!("The torrc template is invalid: {error}."),
                    observed_generation: generation,
                    reason: "TemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Torrc".into(),
                });
            }
            Ok(_) => {
                conditions.push(Condition {
                    last_transition_time: Time(now),
                    message: "The torrc is ready.".into(),
                    observed_generation: generation,
                    reason: "Ready".into(),
                    status: "True".into(),
                    type_: "Torrc".into(),
                });
            }
        }

        conditions.push(match conditions.iter().find(|f| f.status == "False") {
            Some(condition) => Condition {
                last_transition_time: Time(now),
                message: condition.message.clone(),
                observed_generation: generation,
                reason: format!("{}{}", condition.type_, condition.reason),
                status: "False".into(),
                type_: "Initialized".into(),
            },
            None => Condition {
                last_transition_time: Time(now),
                message: "The OnionBalance is initialized.".into(),
                observed_generation: generation,
                reason: "Initialized".into(),
                status: "True".into(),
                type_: "Initialized".into(),
            },
        });

        conditions
    }
}

/*
 * ============================================================================
 * Reconciler
 * ============================================================================
 */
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

    // OnionKey
    let onion_key = reconcile_onion_key(
        &Api::new(
            kube::Api::namespaced(ctx.client.clone(), &namespace),
            ctx.metrics.clone(),
        ),
        &object,
    )
    .await?;

    if let Ok(onion_key) = &onion_key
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
        .await?;
    }

    // OnionBalance
    let state = State { onion_key, torrc };

    reconcile_onion_balance(
        &Api::new(
            kube::Api::namespaced(ctx.client.clone(), &namespace),
            ctx.metrics.clone(),
        ),
        &object,
        &state,
    )
    .await?;

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_onion_key(
    api: &Api<OnionKey>,
    object: &OnionBalance,
) -> Result<Result<Box<OnionKey>, OnionKeyError>> {
    let Some(onion_key) = api.get_opt(&object.onion_key_name()).await? else {
        return Ok(Err(OnionKeyError::NotFound));
    };

    if onion_key.hostname().is_none() {
        return Ok(Err(OnionKeyError::HostnameNotFound));
    }

    Ok(Ok(Box::new(onion_key)))
}

async fn reconcile_config_map(
    api: &Api<ConfigMap>,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
) -> Result<()> {
    api.sync(
        object,
        [(
            (),
            generate_config_map(object, annotations, labels, torrc, config_yaml)?,
        )]
        .into(),
    )
    .await
    .map(|_| ())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
) -> Result<()> {
    api.sync(
        object,
        [(
            (),
            generate_deployment(
                object,
                config,
                annotations,
                labels,
                selector_labels,
                onion_key,
            )?,
        )]
        .into(),
    )
    .await
    .map(|_| ())
}

async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    object: &OnionBalance,
    state: &State,
) -> Result<()> {
    let conditions = object
        .status_conditions()
        .unwrap_or(&Vec::new())
        .merge_from(&state.conditions(object.meta().generation));

    let summary = conditions
        .iter()
        .fold(BTreeMap::new(), |mut summary, condition| {
            summary.insert(condition.type_.clone(), condition.reason.clone());
            summary
        });

    api.update_status(
        object,
        &OnionBalanceStatus {
            conditions,
            hostname: if let Ok(onion_key) = &state.onion_key {
                onion_key.hostname().as_ref().map(ToString::to_string)
            } else {
                None
            },
            onion_services: i32::try_from(object.spec.onion_services.len())
                .expect("onion_services count cannot realistically exceed i32::MAX"),
            summary,
        },
    )
    .await
}

fn generate_torrc(object: &OnionBalance) -> Result<Torrc, TorrcTemplateError> {
    Torrc::builder()
        .data_dir("${TOR_TMP_DIR}/home/.tor")
        .control_port("127.0.0.1:6666")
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
                    init_containers: Some(generate_deployment_init_containers(object)),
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
                // executable
                "onionbalance -v info -c $TOR_TMP_DIR/usr/local/etc/onionbalance/config.yaml -p 6666"]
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
                // executable
                "tor -f $TOR_TMP_DIR/usr/local/etc/tor/torrc",
            ]
            .join(" && "),
        ]);
        container.command = Some(vec!["/bin/bash".into()]);
        container.env = Some(tor_env(container.env.take().unwrap_or_default()));
        container.image = Some(config.tor_image.uri.clone());
        container.image_pull_policy = Some(config.tor_image.pull_policy.clone());
        container.liveness_probe = Some(Probe {
            exec: Some(ExecAction {
                command: Some(vec![
                    "/bin/bash".to_string(),
                    "-c".to_string(),
                    "echo > /dev/tcp/127.0.0.1/9050".to_string(),
                ]),
            }),
            failure_threshold: Some(3),
            period_seconds: Some(10),
            success_threshold: Some(1),
            timeout_seconds: Some(1),
            ..Default::default()
        });
        container.readiness_probe = Some(Probe {
            exec: Some(ExecAction {
                command: Some(vec![
                    "/bin/bash".to_string(),
                    "-c".to_string(),
                    "echo > /dev/tcp/127.0.0.1/9050".to_string(),
                ]),
            }),
            failure_threshold: Some(3),
            period_seconds: Some(10),
            success_threshold: Some(1),
            timeout_seconds: Some(1),
            ..Default::default()
        });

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

fn generate_deployment_init_containers(object: &OnionBalance) -> Vec<Container> {
    let mut containers = object.deployment_init_containers();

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

    volumes
}

#[cfg(test)]
mod tests {
    use super::*;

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
ControlPort 127.0.0.1:6666",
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
ControlPort 127.0.0.1:6666";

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
ControlPort 127.0.0.1:6666
SafeLogging 1
",
            torrc.to_string()
        );
    }
}
