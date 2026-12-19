use std::sync::Arc;

use futures::StreamExt;
use k8s_openapi::api::core::v1::Secret;
use kube::{
    Client, ResourceExt,
    core::PartialObjectMeta,
    runtime::{Controller, reflector::ObjectRef, watcher::Config as WatcherConfig},
};

use super::{crd::OnionKey, reconciler::reconciler};
use crate::{
    kubernetes::{Context, error_policy, observe},
    telemetry::metrics::Metrics,
};

pub(crate) async fn run_controller(client: Client, metrics: Metrics) {
    metrics.kubernetes_api_usage_count::<OnionKey>("watch");
    metrics.kubernetes_api_usage_count::<Secret>("watch");

    let controller = Controller::new(
        kube::Api::<OnionKey>::all(client.clone()),
        WatcherConfig::default(),
    );
    let store = controller.store();
    metrics.observe_conditions(controller.store());

    controller
        .watches(
            kube::Api::<PartialObjectMeta<Secret>>::all(client.clone()),
            WatcherConfig::default(),
            move |secret| onion_keys_referencing(&secret, &store.state()),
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

fn onion_keys_referencing(
    secret: &PartialObjectMeta<Secret>,
    onion_keys: &[Arc<OnionKey>],
) -> Vec<ObjectRef<OnionKey>> {
    onion_keys
        .iter()
        .filter(|onion_key| {
            onion_key.namespace() == secret.namespace()
                && Some(&onion_key.spec.secret.name) == secret.metadata.name.as_ref()
        })
        .map(|onion_key| ObjectRef::from_obj(onion_key.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret};

    #[test]
    fn onion_keys_referencing_several_returns_the_one_with_the_namespace_and_name() {
        // Arrange
        let object = |name: &str, namespace: &str, reference: &str| {
            Arc::new(OnionKey {
                metadata: ObjectMeta {
                    name: Some(name.into()),
                    namespace: Some(namespace.into()),
                    ..Default::default()
                },
                spec: OnionKeySpec {
                    auto_generate: false,
                    secret: OnionKeySpecSecret {
                        annotations: None,
                        labels: None,
                        name: reference.into(),
                    },
                },
                status: None,
            })
        };
        let secret = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("web-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_keys = vec![
            object("web", "shop", "web-key"),
            object("other-name", "shop", "blog-key"),
            object("other-namespace", "blog", "web-key"),
        ];

        // Act
        let actual = onion_keys_referencing(&secret, &onion_keys);

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("web").within("shop")]);
    }
}
