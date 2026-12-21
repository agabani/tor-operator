use k8s_openapi::api::{
    apps::v1::Deployment,
    autoscaling::v2::HorizontalPodAutoscaler,
    core::v1::{Secret, Service},
};
use kube::{
    Client,
    core::PartialObjectMeta,
    runtime::{Controller, watcher::Config as WatcherConfig},
};

use super::{crd::TorProxy, reconciler::reconciler};
use crate::{
    kubernetes::{Context, ImageConfig, IpFamily, Scope, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) struct Config {
    pub pod_network_ip_families: Vec<IpFamily>,
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub(crate) async fn run_controller(
    client: Client,
    scope: &Scope,
    config: Config,
    metrics: Metrics,
) {
    let controller = Controller::new(scope.api::<TorProxy>(&client), WatcherConfig::default())
        .owns(
            scope.api::<HorizontalPodAutoscaler>(&client),
            owned_watcher_config(),
        )
        .owns(scope.api::<Deployment>(&client), owned_watcher_config())
        .owns(
            scope.api::<PartialObjectMeta<Secret>>(&client),
            owned_watcher_config(),
        )
        .owns(scope.api::<Service>(&client), owned_watcher_config());

    run(
        controller,
        reconciler,
        Context::new(client, config, metrics),
        scope,
    )
    .await;
}
