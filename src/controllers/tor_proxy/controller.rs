use k8s_openapi::api::{
    apps::v1::Deployment,
    autoscaling::v2::HorizontalPodAutoscaler,
    core::v1::{ConfigMap, Service},
};
use kube::{
    Client,
    runtime::{Controller, watcher::Config as WatcherConfig},
};

use super::{crd::TorProxy, reconciler::reconciler};
use crate::{
    kubernetes::{Context, ImageConfig, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) struct Config {
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub(crate) async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    let controller = Controller::new(
        kube::Api::<TorProxy>::all(client.clone()),
        WatcherConfig::default(),
    )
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
    );

    run(
        controller,
        reconciler,
        Context::new(client, config, metrics),
    )
    .await;
}
