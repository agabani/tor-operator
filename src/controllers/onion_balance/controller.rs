use std::sync::Arc;

use futures::StreamExt;
use k8s_openapi::api::{apps::v1::Deployment, core::v1::ConfigMap};
use kube::{
    Client, ResourceExt,
    core::PartialObjectMeta,
    runtime::{
        Controller, events::Recorder, reflector::ObjectRef, watcher::Config as WatcherConfig,
    },
};

use super::{crd::OnionBalance, reconciler::reconciler};
use crate::{
    controllers::onion_key::OnionKey,
    kubernetes::{self, ErrorBackoff, error_policy, owned_watcher_config},
    telemetry::metrics::Metrics,
};

pub struct Config {
    pub onion_balance_image: ImageConfig,
    pub tor_image: ImageConfig,
    pub tor_operator_image: ImageConfig,
}

pub struct ImageConfig {
    pub pull_policy: String,
    pub uri: String,
}

pub async fn run_controller(client: Client, config: Config, metrics: Metrics) {
    metrics.kubernetes_api_usage_count::<OnionBalance>("watch");
    metrics.kubernetes_api_usage_count::<ConfigMap>("watch");
    metrics.kubernetes_api_usage_count::<Deployment>("watch");
    metrics.kubernetes_api_usage_count::<OnionKey>("watch");

    let controller = Controller::new(
        kube::Api::<OnionBalance>::all(client.clone()),
        WatcherConfig::default(),
    );
    let store = controller.store();
    metrics.observe_conditions(controller.store());

    controller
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
            move |onion_key| onion_balances_referencing(&onion_key, &store.state()),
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

fn onion_balances_referencing(
    onion_key: &PartialObjectMeta<OnionKey>,
    onion_balances: &[Arc<OnionBalance>],
) -> Vec<ObjectRef<OnionBalance>> {
    onion_balances
        .iter()
        .filter(|onion_balance| {
            onion_balance.namespace() == onion_key.namespace()
                && Some(&onion_balance.spec.onion_key.name) == onion_key.metadata.name.as_ref()
        })
        .map(|onion_balance| ObjectRef::from_obj(onion_balance.as_ref()))
        .collect()
}

pub(super) struct Context {
    pub(super) client: Client,
    pub(super) config: Config,
    pub(super) error_backoff: ErrorBackoff,
    pub(super) metrics: Metrics,
    pub(super) recorder: Recorder,
}

impl Context {
    pub(super) fn new(client: Client, config: Config, metrics: Metrics) -> Self {
        Self {
            client: client.clone(),
            config,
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

#[cfg(test)]
mod tests {

    use super::*;
    use crate::controllers::onion_balance::{OnionBalanceSpec, OnionBalanceSpecOnionKey};
    use kube::core::ObjectMeta;

    #[test]
    fn onion_balances_referencing_same_namespace_and_name_returns_the_onion_balance() {
        // Arrange
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("balance-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_balances = vec![Arc::new(OnionBalance {
            metadata: ObjectMeta {
                name: Some("balance".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "balance-key".into(),
                },
                ..Default::default()
            },
            status: None,
        })];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("balance").within("shop")]);
    }

    #[test]
    fn onion_balances_referencing_other_namespace_returns_nothing() {
        // Arrange
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("balance-key".into()),
                namespace: Some("blog".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_balances = vec![Arc::new(OnionBalance {
            metadata: ObjectMeta {
                name: Some("balance".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "balance-key".into(),
                },
                ..Default::default()
            },
            status: None,
        })];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![]);
    }

    #[test]
    fn onion_balances_referencing_other_name_returns_nothing() {
        // Arrange
        let onion_key = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("blog-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_balances = vec![Arc::new(OnionBalance {
            metadata: ObjectMeta {
                name: Some("balance".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "balance-key".into(),
                },
                ..Default::default()
            },
            status: None,
        })];

        // Act
        let actual = onion_balances_referencing(&onion_key, &onion_balances);

        // Assert
        assert_eq!(actual, vec![]);
    }
}
