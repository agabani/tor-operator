use std::sync::Arc;

use kube::runtime::controller::Action;

use super::{Context, jitter::jitter_for};
use crate::{
    Error,
    kubernetes::{KubernetesResource, Object},
};

#[expect(
    clippy::needless_pass_by_value,
    reason = "kube's `Controller::run` calls it with owned `Arc`s"
)]
pub(crate) fn error_policy<O, C>(object: Arc<O>, _: &Error, ctx: Arc<Context<C>>) -> Action
where
    O: Object + KubernetesResource,
{
    let delay = ctx.error_backoff.next_delay(object.as_ref());
    // Objects that failed together, as in an outage, would otherwise retry together.
    Action::requeue(jitter_for(&object.uid().unwrap_or_default(), delay))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use kube::core::ObjectMeta;

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret},
        kubernetes::ApiServer,
        telemetry::TestMetrics,
    };

    fn onion_key(uid: &str) -> Arc<OnionKey> {
        Arc::new(OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                uid: Some(uid.into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: true,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        })
    }

    #[tokio::test]
    async fn error_policy_repeated_failures_returns_backed_off_requeue_per_object() {
        // Arrange
        let (client, _api_server) = ApiServer::new();
        let metrics = TestMetrics::new().metrics;
        let ctx = Arc::new(Context::new(client, (), metrics));
        let error = Error::MissingObjectKey("uid");
        let first_uid = "6a1f0c2e-3b4d-4e5f-8a9b-0c1d2e3f4a5b";
        let second_uid = "7b2e1d3f-4c5e-4f6a-9b0c-1d2e3f4a5b6c";
        let first = onion_key(first_uid);
        let second = onion_key(second_uid);

        // Act
        let actual = [
            error_policy(Arc::clone(&first), &error, Arc::clone(&ctx)),
            error_policy(first, &error, Arc::clone(&ctx)),
            error_policy(second, &error, ctx),
        ];

        // Assert
        assert_eq!(
            actual,
            [
                Action::requeue(jitter_for(first_uid, Duration::from_secs(5))),
                Action::requeue(jitter_for(first_uid, Duration::from_secs(10))),
                Action::requeue(jitter_for(second_uid, Duration::from_secs(5))),
            ]
        );
    }
}
