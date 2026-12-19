use std::sync::Arc;

use kube::runtime::controller::Action;

use crate::Error;

use super::{Context, Object, Resource};

#[expect(
    clippy::needless_pass_by_value,
    reason = "kube's `Controller::run` calls it with owned `Arc`s"
)]
pub(crate) fn error_policy<O, C>(object: Arc<O>, error: &Error, ctx: Arc<C>) -> Action
where
    O: Object + Resource,
    C: Context,
{
    tracing::warn!(error =% error, "failed to reconcile");
    ctx.metrics()
        .reconcile_failure(O::APP_KUBERNETES_IO_COMPONENT_VALUE, error);
    Action::requeue(ctx.error_backoff().next_delay(object.as_ref()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use kube::core::ObjectMeta;
    use opentelemetry_sdk::metrics::SdkMeterProvider;

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret},
        kubernetes::ErrorBackoff,
        telemetry::metrics::Metrics,
    };

    struct TestContext {
        error_backoff: ErrorBackoff,
        metrics: Metrics,
    }

    impl Context for TestContext {
        fn error_backoff(&self) -> &ErrorBackoff {
            &self.error_backoff
        }

        fn metrics(&self) -> &Metrics {
            &self.metrics
        }
    }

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

    #[test]
    fn error_policy_repeated_failures_returns_backed_off_requeue_per_object() {
        // Arrange
        let ctx = Arc::new(TestContext {
            error_backoff: ErrorBackoff::default(),
            metrics: Metrics::new(&SdkMeterProvider::default()),
        });
        let error = Error::SyncInvariantViolated(1);
        let first = onion_key("6a1f0c2e-3b4d-4e5f-8a9b-0c1d2e3f4a5b");
        let second = onion_key("7b2e1d3f-4c5e-4f6a-9b0c-1d2e3f4a5b6c");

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
                Action::requeue(Duration::from_secs(5)),
                Action::requeue(Duration::from_secs(10)),
                Action::requeue(Duration::from_secs(5)),
            ]
        );
    }
}
