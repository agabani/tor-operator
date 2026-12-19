use std::sync::Arc;

use kube::runtime::controller::Action;
use tracing::Span;

use super::Context;
use crate::{
    Result,
    kubernetes::{KubernetesResource, Object},
    telemetry::{in_span, record_error},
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
    // kube's own span, the root of the trace.
    let root = Span::current();
    let span = tracing::info_span!(
        "reconcile",
        otel.name = format!("reconcile {}", O::kind(&())),
        tor_operator.resource.kind = %O::kind(&()),
        tor_operator.resource.namespace = object.namespace(),
        tor_operator.resource.name = object.name_any(),
    );

    let _timer = ctx
        .metrics
        .count_and_measure(O::APP_KUBERNETES_IO_COMPONENT_VALUE);

    in_span(span, async {
        tracing::debug!("reconciling");
        let action = reconciler(object, Arc::clone(&ctx)).await?;
        tracing::debug!(?action, "reconciled");
        Ok(action)
    })
    .await
    .inspect_err(|error| record_error(&root, error))
}

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;
    use opentelemetry::trace::Status;
    use opentelemetry_sdk::metrics::SdkMeterProvider;
    use tracing::Instrument as _;

    use super::*;
    use crate::{
        Error,
        controllers::onion_key::{OnionKey, OnionKeySpec},
        kubernetes::ApiServer,
        telemetry::{exported_spans, metrics::Metrics, span_attribute},
    };

    fn context() -> Arc<Context> {
        let (client, _api_server) = ApiServer::new();
        Arc::new(Context::new(
            client,
            (),
            Metrics::new(&SdkMeterProvider::default()),
        ))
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
    async fn observe_failure_returns_span_with_error() {
        // Arrange
        let reconcile = observe(
            async |_, _| Err(Error::SyncInvariantViolated(1)),
            onion_key(),
            context(),
        );

        // Act
        let (_, spans) = exported_spans(reconcile).await;

        // Assert
        assert_eq!(
            spans[0].status,
            Status::error("sync invariant violated: 1 resources were not patched")
        );
    }

    #[tokio::test]
    async fn observe_failure_returns_root_span_with_error() {
        // Arrange
        let reconcile = observe(
            async |_, _| Err(Error::SyncInvariantViolated(1)),
            onion_key(),
            context(),
        );

        // Act
        let (_, spans) =
            exported_spans(async { reconcile.instrument(tracing::info_span!("root")).await }).await;

        // Assert
        assert_eq!(
            spans[1].status,
            Status::error("sync invariant violated: 1 resources were not patched")
        );
    }

    #[tokio::test]
    async fn observe_reconcile_returns_span_naming_the_resource() {
        // Arrange
        let reconcile = observe(
            async |_, _| Ok(Action::await_change()),
            onion_key(),
            context(),
        );

        // Act
        let (_, spans) = exported_spans(reconcile).await;

        // Assert
        let actual = ["kind", "namespace", "name"]
            .map(|key| span_attribute(&spans[0], &format!("tor_operator.resource.{key}")));
        assert_eq!(
            (spans[0].name.as_ref(), actual),
            (
                "reconcile OnionKey",
                ["OnionKey", "shop", "web"].map(|value| Some(value.into()))
            )
        );
    }
}
