use std::sync::Arc;

use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use kube::{
    Client, ResourceExt,
    core::PartialObjectMeta,
    runtime::{Controller, reflector::ObjectRef, watcher::Config as WatcherConfig},
};

use super::{crd::TorIngress, reconciler::reconciler};
use crate::{
    controllers::{onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService},
    kubernetes::{Context, Scope, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) async fn run_controller(client: Client, scope: &Scope, metrics: Metrics) {
    let controller = Controller::new(scope.api::<TorIngress>(&client), WatcherConfig::default());
    let store = controller.store();

    let controller = controller
        .owns(
            scope.api::<HorizontalPodAutoscaler>(&client),
            owned_watcher_config(),
        )
        .owns(scope.api::<OnionBalance>(&client), owned_watcher_config())
        .owns(scope.api::<OnionService>(&client), owned_watcher_config())
        .watches(
            scope.api::<PartialObjectMeta<OnionKey>>(&client),
            WatcherConfig::default(),
            move |onion_key| tor_ingresses_using(&onion_key, &store.state()),
        );

    run(
        controller,
        reconciler,
        Context::new(client, (), metrics),
        scope,
    )
    .await;
}

/// The `TorIngresses` that own `onion_key` for an `OnionService`, or reference it for their
/// `OnionBalance`.
fn tor_ingresses_using(
    onion_key: &PartialObjectMeta<OnionKey>,
    tor_ingresses: &[Arc<TorIngress>],
) -> Vec<ObjectRef<TorIngress>> {
    tor_ingresses
        .iter()
        .filter(|tor_ingress| {
            tor_ingress.namespace() == onion_key.namespace()
                && (Some(tor_ingress.spec.onion_balance.onion_key.name.as_str())
                    == onion_key.metadata.name.as_deref()
                    || onion_key
                        .owner_references()
                        .iter()
                        .any(|owner| tor_ingress.uid().as_ref() == Some(&owner.uid)))
        })
        .map(|tor_ingress| ObjectRef::from_obj(tor_ingress.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::tor_ingress::crd::{
        TorIngressSpec, TorIngressSpecOnionBalance, TorIngressSpecOnionBalanceOnionKey,
    };

    fn onion_key(name: &str, owner_uid: Option<&str>) -> PartialObjectMeta<OnionKey> {
        PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some(name.into()),
                namespace: Some("shop".into()),
                owner_references: owner_uid.map(|uid| {
                    vec![OwnerReference {
                        uid: uid.into(),
                        ..Default::default()
                    }]
                }),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn tor_ingresses() -> Vec<Arc<TorIngress>> {
        let object = |name: &str, namespace: &str, reference: &str| {
            Arc::new(TorIngress {
                metadata: ObjectMeta {
                    name: Some(name.into()),
                    namespace: Some(namespace.into()),
                    uid: Some(format!("{namespace}-{name}")),
                    ..Default::default()
                },
                spec: TorIngressSpec {
                    onion_balance: TorIngressSpecOnionBalance {
                        onion_key: TorIngressSpecOnionBalanceOnionKey {
                            name: reference.into(),
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                },
                status: None,
            })
        };
        vec![
            object("web", "shop", "web-balance"),
            object("blog", "shop", "blog-balance"),
            object("web", "blog", "web-balance"),
        ]
    }

    #[test]
    fn tor_ingresses_using_owned_onion_key_returns_its_owner() {
        // Arrange
        let onion_key = onion_key("blog-0", Some("shop-blog"));

        // Act
        let actual = tor_ingresses_using(&onion_key, &tor_ingresses());

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("blog").within("shop")]);
    }

    #[test]
    fn tor_ingresses_using_referenced_onion_key_returns_the_one_with_the_namespace_and_name() {
        // Arrange
        let onion_key = onion_key("web-balance", None);

        // Act
        let actual = tor_ingresses_using(&onion_key, &tor_ingresses());

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("web").within("shop")]);
    }
}
