use std::sync::Arc;

use futures::StreamExt;
use k8s_openapi::api::{
    apps::v1::Deployment,
    autoscaling::v2::HorizontalPodAutoscaler,
    core::v1::{ConfigMap, Service},
};
use kube::{
    Client,
    runtime::{Controller, events::Recorder, watcher::Config as WatcherConfig},
};

use super::{crd::TorProxy, reconciler::reconciler};
use crate::{
    kubernetes::{self, ErrorBackoff, error_policy, owned_watcher_config},
    telemetry::metrics::Metrics,
};

pub struct Config {
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub struct ImageConfig {
    pub pull_policy: String,
    pub uri: String,
}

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
            Arc::new(Context::new(client, config, metrics)),
        )
        .for_each(|_| async {})
        .await;
}

pub(super) struct Context {
    pub(super) client: Client,
    pub(super) config: Config,
    pub(super) error_backoff: ErrorBackoff,
    pub(super) metrics: Metrics,
    pub(super) recorder: Recorder,
}

impl Context {
    pub(super) fn new(client: Client, config: Config, metrics: Metrics) -> Self {
        Self {
            client: client.clone(),
            config,
            error_backoff: ErrorBackoff::default(),
            metrics,
            recorder: Recorder::new(client, "tor-operator".into()),
        }
    }
}

impl kubernetes::Context for Context {
    fn error_backoff(&self) -> &ErrorBackoff {
        &self.error_backoff
    }

    fn metrics(&self) -> &Metrics {
        &self.metrics
    }
}
