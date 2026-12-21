use std::sync::Arc;

use k8s_openapi::api::{apps::v1::Deployment, core::v1::Secret};
use kube::{
    Client, ResourceExt,
    core::PartialObjectMeta,
    runtime::{Controller, reflector::ObjectRef, watcher::Config as WatcherConfig},
};

use super::{crd::OnionBalance, reconciler::reconciler};
use crate::{
    controllers::onion_key::OnionKey,
    kubernetes::{Context, ImageConfig, IpFamily, Scope, owned_watcher_config, run},
    telemetry::metrics::Metrics,
};

pub(crate) struct Config {
    pub onion_balance_image: ImageConfig,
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
    let controller = Controller::new(scope.api::<OnionBalance>(&client), WatcherConfig::default());
    let store = controller.store();

    let controller = controller
        .owns(scope.api::<Deployment>(&client), owned_watcher_config())
        .owns(
            scope.api::<PartialObjectMeta<Secret>>(&client),
            owned_watcher_config(),
        )
        .watches(
            scope.api::<PartialObjectMeta<OnionKey>>(&client),
            WatcherConfig::default(),
            move |onion_key| onion_balances_referencing(&onion_key, &store.state()),
        );

    run(
        controller,
        reconciler,
        Context::new(client, config, metrics),
        scope,
    )
    .await;
}

fn onion_balances_referencing(
    onion_key: &PartialObjectMeta<OnionKey>,
    onion_balances: &[Arc<OnionBalance>],
) -> Vec<ObjectRef<OnionBalance>> {
    onion_balances
        .iter()
        .filter(|onion_balance| {
            onion_balance.namespace() == onion_key.namespace()
                && Some(onion_balance.spec.onion_key.name.as_str())
                    == onion_key.metadata.name.as_deref()
        })
        .map(|onion_balance| ObjectRef::from_obj(onion_balance.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::onion_balance::{OnionBalanceSpec, OnionBalanceSpecOnionKey};

    #[test]
    fn onion_balances_referencing_several_returns_the_one_with_the_namespace_and_name() {
        // Arrange
        let object = |name: &str, namespace: &str, reference: &str| {
            Arc::new(OnionBalance {
                metadata: ObjectMeta {
                    name: Some(name.into()),
                    namespace: Some(namespace.into()),
                    ..Default::default()
                },
                spec: OnionBalanceSpec {
                    onion_key: OnionBalanceSpecOnionKey {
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
        let onion_balances = vec![
            object("web", "shop", "web-key"),
            object("other-name", "shop", "blog-key"),
            object("other-namespace", "blog", "web-key"),
        ];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("web").within("shop")]);
    }
}
