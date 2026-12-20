use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use kube::{
    Client,
    runtime::{Controller, watcher::Config as WatcherConfig},
};

use super::{crd::TorIngress, reconciler::reconciler};
use crate::{
    controllers::{onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService},
    kubernetes::{Context, Scope, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) async fn run_controller(client: Client, scope: &Scope, metrics: Metrics) {
    let controller = Controller::new(scope.api::<TorIngress>(&client), WatcherConfig::default())
        .owns(
            scope.api::<HorizontalPodAutoscaler>(&client),
            owned_watcher_config(),
        )
        .owns(scope.api::<OnionBalance>(&client), owned_watcher_config())
        .owns(scope.api::<OnionKey>(&client), owned_watcher_config())
        .owns(scope.api::<OnionService>(&client), owned_watcher_config());

    run(
        controller,
        reconciler,
        Context::new(client, (), metrics),
        scope,
    )
    .await;
}
