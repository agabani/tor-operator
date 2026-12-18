use std::sync::Arc;

use futures::StreamExt;
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use kube::{
    Client,
    runtime::{Controller, events::Recorder, watcher::Config as WatcherConfig},
};

use super::{crd::TorIngress, reconciler::reconciler};
use crate::{
    controllers::{onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService},
    kubernetes::{self, ErrorBackoff, error_policy, owned_watcher_config},
    telemetry::metrics::Metrics,
};

pub struct Config {}

pub async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    metrics.kubernetes_api_usage_count::<TorIngress>("watch");
    metrics.kubernetes_api_usage_count::<HorizontalPodAutoscaler>("watch");
    metrics.kubernetes_api_usage_count::<OnionBalance>("watch");
    metrics.kubernetes_api_usage_count::<OnionKey>("watch");
    metrics.kubernetes_api_usage_count::<OnionService>("watch");
    let controller = Controller::new(
        kube::Api::<TorIngress>::all(client.clone()),
        WatcherConfig::default(),
    );
    metrics.observe_conditions(controller.store());

    controller
        .owns(
            kube::Api::<HorizontalPodAutoscaler>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<OnionBalance>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<OnionKey>::all(client.clone()),
            owned_watcher_config(),
        )
        .owns(
            kube::Api::<OnionService>::all(client.clone()),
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
    _config: Config,
    pub(super) error_backoff: ErrorBackoff,
    pub(super) metrics: Metrics,
    pub(super) recorder: Recorder,
}

impl Context {
    pub(super) fn new(client: Client, config: Config, metrics: Metrics) -> Self {
        Self {
            client: client.clone(),
            _config: config,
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
