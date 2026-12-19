use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use kube::{
    Client,
    runtime::{Controller, watcher::Config as WatcherConfig},
};

use super::{crd::TorIngress, reconciler::reconciler};
use crate::{
    controllers::{onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService},
    kubernetes::{Context, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) async fn run_controller(client: Client, metrics: Metrics) {
    let controller = Controller::new(
        kube::Api::<TorIngress>::all(client.clone()),
        WatcherConfig::default(),
    )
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
    );

    run(controller, reconciler, Context::new(client, (), metrics)).await;
}
