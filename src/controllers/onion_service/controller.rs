use std::sync::Arc;

use k8s_openapi::api::{apps::v1::Deployment, core::v1::ConfigMap};
use kube::{
    Client, ResourceExt,
    core::PartialObjectMeta,
    runtime::{Controller, reflector::ObjectRef, watcher::Config as WatcherConfig},
};

use super::{crd::OnionService, reconciler::reconciler};
use crate::{
    controllers::onion_key::OnionKey,
    kubernetes::{Context, ImageConfig, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) struct Config {
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub(crate) async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    let controller = Controller::new(
        kube::Api::<OnionService>::all(client.clone()),
        WatcherConfig::default(),
    );
    let store = controller.store();

    let controller = controller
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
            move |onion_key| onion_services_referencing(&onion_key, &store.state()),
        );

    run(
        controller,
        reconciler,
        Context::new(client, config, metrics),
    )
    .await;
}

fn onion_services_referencing(
    onion_key: &PartialObjectMeta<OnionKey>,
    onion_services: &[Arc<OnionService>],
) -> Vec<ObjectRef<OnionService>> {
    onion_services
        .iter()
        .filter(|onion_service| {
            onion_service.namespace() == onion_key.namespace()
                && Some(&onion_service.spec.onion_key.name) == onion_key.metadata.name.as_ref()
        })
        .map(|onion_service| ObjectRef::from_obj(onion_service.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::onion_service::{OnionServiceSpec, OnionServiceSpecOnionKey};

    #[test]
    fn onion_services_referencing_several_returns_the_one_with_the_namespace_and_name() {
        // Arrange
        let object = |name: &str, namespace: &str, reference: &str| {
            Arc::new(OnionService {
                metadata: ObjectMeta {
                    name: Some(name.into()),
                    namespace: Some(namespace.into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec {
                    onion_key: OnionServiceSpecOnionKey {
                        name: reference.into(),
                    },
                    ..Default::default()
                },
                status: None,
            })
        };
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("web-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_services = vec![
            object("web", "shop", "web-key"),
            object("other-name", "shop", "blog-key"),
            object("other-namespace", "blog", "web-key"),
        ];

        // Act
        let actual = onion_services_referencing(&onion_key, &onion_services);

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("web").within("shop")]);
    }
}
