use std::sync::Arc;

use futures::StreamExt;
use k8s_openapi::api::core::v1::Secret;
use kube::{
    Client, ResourceExt,
    core::PartialObjectMeta,
    runtime::{
        Controller, events::Recorder, reflector::ObjectRef, watcher::Config as WatcherConfig,
    },
};

use super::{crd::OnionKey, reconciler::reconciler};
use crate::{
    kubernetes::{self, ErrorBackoff, error_policy},
    telemetry::metrics::Metrics,
};

pub struct Config {}

pub async fn run_controller(client: Client, config: Config, metrics: Metrics) {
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
            reconciler,
            error_policy,
            Arc::new(Context::new(client, config, metrics)),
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

pub(super) struct Context {
    pub(super) client: Client,
    _config: Config,
    pub(super) error_backoff: ErrorBackoff,
    pub(super) metrics: Metrics,
    pub(super) recorder: Recorder,
}

impl Context {
    pub(super) fn new(client: Client, config: Config, metrics: Metrics) -> Self {
        Self {
            client: client.clone(),
            _config: config,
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
    use crate::controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret};
    use kube::core::ObjectMeta;

    #[test]
    fn onion_keys_referencing_same_namespace_and_name_returns_the_onion_key() {
        // Arrange
        let secret = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("web-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_keys = vec![Arc::new(OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        })];

        // Act
        let actual = onion_keys_referencing(&secret, &onion_keys);

        // Assert
        assert_eq!(actual, vec![ObjectRef::new("web").within("shop")]);
    }

    #[test]
    fn onion_keys_referencing_other_namespace_returns_nothing() {
        // Arrange
        let secret = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("web-key".into()),
                namespace: Some("blog".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_keys = vec![Arc::new(OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        })];

        // Act
        let actual = onion_keys_referencing(&secret, &onion_keys);

        // Assert
        assert_eq!(actual, vec![]);
    }

    #[test]
    fn onion_keys_referencing_other_name_returns_nothing() {
        // Arrange
        let secret = PartialObjectMeta {
            metadata: ObjectMeta {
                name: Some("blog-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let onion_keys = vec![Arc::new(OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        })];

        // Act
        let actual = onion_keys_referencing(&secret, &onion_keys);

        // Assert
        assert_eq!(actual, vec![]);
    }
}
