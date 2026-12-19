use std::sync::Arc;

use futures::StreamExt;
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use kube::{
    Client,
    runtime::{Controller, watcher::Config as WatcherConfig},
};

use super::{crd::TorIngress, reconciler::reconciler};
use crate::{
    controllers::{onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService},
    kubernetes::{Context, error_policy, observe, owned_watcher_config},
    telemetry::metrics::Metrics,
};

pub(crate) async fn run_controller(client: Client, metrics: Metrics) {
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
            |object, ctx| observe(reconciler, object, ctx),
            error_policy,
            Arc::new(Context::new(client, (), metrics)),
        )
        .for_each(|_| async {})
        .await;
}
