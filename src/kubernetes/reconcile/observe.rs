use std::{sync::Arc, time::Instant};

use kube::runtime::controller::Action;
use tracing::Span;

use super::{Context, REQUEUE_APPLIED, jitter::jitter_for};
use crate::{
    Error, Result,
    kubernetes::{KubernetesResource, Object},
    telemetry::{attribute, in_span, record_error},
};

/// Runs `reconciler` with the span, logs and metrics that every reconcile has.
pub(crate) async fn observe<O, C, F>(
    reconciler: impl FnOnce(Arc<O>, Arc<Context<C>>) -> F,
    object: Arc<O>,
    ctx: Arc<Context<C>>,
) -> Result<Action>
where
    O: Object + KubernetesResource,
    F: Future<Output = Result<Action>>,
{
    // Its objects are being deleted too, and applying them again would undo that.
    if object.meta().deletion_timestamp.is_some() {
        return Ok(Action::await_change());
    }

    // kube's own span, the root of the trace.
    let root = Span::current();
    // At the error level, so that every log line has the resource, whatever `RUST_LOG` is.
    let span = tracing::error_span!(
        "reconcile",
        otel.name = format!("reconcile {}", O::kind(&())),
        { attribute::RESOURCE_KIND } = %O::kind(&()),
        { attribute::RESOURCE_NAMESPACE } = object.namespace(),
        { attribute::RESOURCE_NAME } = object.name_any(),
    );

    let started = Instant::now();
    let uid = object.uid().unwrap_or_default();
    let result = in_span(span, async {
        tracing::debug!(name: "tor_operator.reconcile.started", "reconciling");
        let result = match reconciler(object, Arc::clone(&ctx)).await {
            Err(error @ Error::ResourceDeleted) => {
                tracing::debug!(name: "tor_operator.reconcile.abandoned", "stopped reconciling: {error}");
                Ok(Action::await_change())
            }
            // Objects reconciled together, as after a restart, would otherwise stay in step.
            Ok(action) if action == Action::requeue(REQUEUE_APPLIED) => {
                Ok(Action::requeue(jitter_for(&uid, REQUEUE_APPLIED)))
            }
            result => result,
        };
        match &result {
            Ok(action) => tracing::debug!(
                name: "tor_operator.reconcile.finished",
                ?action,
                "reconciled"
            ),
            Err(error) => tracing::warn!(
                name: "tor_operator.reconcile.failed",
                { { attribute::ERROR_TYPE } = %error.error_type() },
                "failed to reconcile: {error}"
            ),
        }
        result
    })
    .await
    .inspect_err(|error| record_error(&root, error));
    ctx.metrics
        .record_reconcile::<O>(started.elapsed(), result.as_ref().err());

    result
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Time, jiff::Timestamp};
    use kube::core::ObjectMeta;
    use opentelemetry::trace::Status;
    use tracing::Instrument as _;

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKey, OnionKeySpec},
        kubernetes::ApiServer,
        telemetry::{TestMetrics, exported_spans, logged, metrics::Metrics, span_attribute},
    };

    fn context(metrics: Metrics) -> Arc<Context> {
        let (client, _api_server) = ApiServer::new();
        Arc::new(Context::new(client, (), metrics))
    }

    fn onion_key() -> Arc<OnionKey> {
        Arc::new(OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionKeySpec::default(),
            status: None,
        })
    }

    #[tokio::test]
    async fn observe_applied_returns_requeue_jittered_by_object() {
        // Arrange
        let reconciler = async |_, _| Ok(Action::requeue(REQUEUE_APPLIED));
        let mut object = onion_key();
        Arc::make_mut(&mut object).metadata.uid = Some("uid".into());

        // Act
        let actual = observe(reconciler, object, context(TestMetrics::new().metrics)).await;

        // Assert
        assert_eq!(
            actual.unwrap(),
            Action::requeue(jitter_for("uid", REQUEUE_APPLIED))
        );
    }

    #[tokio::test]
    async fn observe_deleted_resource_returns_await_change() {
        // Arrange
        let reconciler = async |_, _| Err(Error::ResourceDeleted);

        // Act
        let actual = observe(reconciler, onion_key(), context(TestMetrics::new().metrics)).await;

        // Assert
        assert_eq!(actual.unwrap(), Action::await_change());
    }

    #[tokio::test]
    async fn observe_deleting_resource_returns_await_change_without_reconciling() {
        // Arrange
        let reconciler = async |_, _| panic!("reconciled");
        let mut object = onion_key();
        Arc::make_mut(&mut object).metadata.deletion_timestamp = Some(Time(Timestamp::UNIX_EPOCH));

        // Act
        let actual = observe(reconciler, object, context(TestMetrics::new().metrics)).await;

        // Assert
        assert_eq!(actual.unwrap(), Action::await_change());
    }

    #[tokio::test]
    async fn observe_failure_returns_duration_with_error_type() {
        // Arrange
        let test = TestMetrics::new();

        // Act
        let _ = observe(
            async |_, _| Err(Error::MissingObjectKey("uid")),
            onion_key(),
            context(test.metrics.clone()),
        )
        .await;
        let actual = test.series("tor_operator.reconcile.duration");

        // Assert
        assert_eq!(
            actual,
            ["error.type=missing_object_key tor_operator.resource.kind=OnionKey 1"]
        );
    }

    #[tokio::test]
    async fn observe_failure_returns_it_logged_with_the_resource() {
        // Arrange
        let reconcile = observe(
            async |_, _| Err(Error::NameConflict("web-key".into())),
            onion_key(),
            context(TestMetrics::new().metrics),
        );

        // Act
        let actual = logged(reconcile).await;

        // Assert
        assert_eq!(
            actual,
            [
                r#"WARN reconcile{tor_operator.resource.kind=OnionKey tor_operator.resource.namespace="shop" tor_operator.resource.name="web"}: failed to reconcile: "web-key" already exists and belongs to something else error.type=name_conflict"#
            ]
        );
    }

    #[tokio::test]
    async fn observe_failure_returns_root_span_with_error() {
        // Arrange
        let reconcile = observe(
            async |_, _| Err(Error::MissingObjectKey("uid")),
            onion_key(),
            context(TestMetrics::new().metrics),
        );

        // Act
        let (_, spans) =
            exported_spans(async { reconcile.instrument(tracing::info_span!("root")).await }).await;

        // Assert
        assert_eq!(spans[1].status, Status::error("missing object key: uid"));
    }

    #[tokio::test]
    async fn observe_failure_returns_span_with_error() {
        // Arrange
        let reconcile = observe(
            async |_, _| Err(Error::MissingObjectKey("uid")),
            onion_key(),
            context(TestMetrics::new().metrics),
        );

        // Act
        let (_, spans) = exported_spans(reconcile).await;

        // Assert
        assert_eq!(spans[0].status, Status::error("missing object key: uid"));
    }

    #[tokio::test]
    async fn observe_reconcile_returns_span_naming_the_resource() {
        // Arrange
        let reconcile = observe(
            async |_, _| Ok(Action::await_change()),
            onion_key(),
            context(TestMetrics::new().metrics),
        );

        // Act
        let (_, spans) = exported_spans(reconcile).await;

        // Assert
        let actual = [
            attribute::RESOURCE_KIND,
            attribute::RESOURCE_NAMESPACE,
            attribute::RESOURCE_NAME,
        ]
        .map(|key| span_attribute(&spans[0], key));
        assert_eq!(
            (spans[0].name.as_ref(), actual),
            (
                "reconcile OnionKey",
                ["OnionKey", "shop", "web"].map(|value| Some(value.into()))
            )
        );
    }
}
