use opentelemetry::trace::Status;
use opentelemetry_sdk::trace::SdkTracer;
use tracing::{Instrument as _, Span, Subscriber};
use tracing_opentelemetry::{OpenTelemetryLayer, OpenTelemetrySpanExt as _};
use tracing_subscriber::{
    EnvFilter, Layer,
    filter::{FilterExt as _, filter_fn},
    registry::LookupSpan,
};

use super::attribute;
use crate::{Error, Result};

/// Runs `future` in `span`, which shows its error.
pub(crate) async fn in_span<T>(span: Span, future: impl Future<Output = Result<T>>) -> Result<T> {
    future
        .instrument(span.clone())
        .await
        .inspect_err(|error| record_error(&span, error))
}

pub(crate) fn record_error(span: &Span, error: &Error) {
    span.set_attribute(attribute::ERROR_TYPE, error.error_type());
    span.set_status(Status::error(error.to_string()));
}

/// Exports spans with only the attributes they declare, and without the logs in them, which are
/// exported on their own.
pub(super) fn layer<S>(tracer: SdkTracer, filter: EnvFilter) -> impl Layer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    OpenTelemetryLayer::new(tracer)
        .with_location(false)
        .with_target(false)
        .with_threads(false)
        .with_tracked_inactivity(false)
        .with_filter(filter.and(filter_fn(|metadata| !metadata.is_event())))
}

#[cfg(test)]
pub(crate) mod tests {
    use opentelemetry::{KeyValue, trace::TracerProvider as _};
    use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
    use tracing::Dispatch;
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    /// The output of `future`, and the spans it exported, in the order they ended.
    pub(crate) async fn exported_spans<F: Future>(future: F) -> (F::Output, Vec<SpanData>) {
        let exporter = InMemorySpanExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        let subscriber = tracing_subscriber::registry()
            .with(layer(provider.tracer("test"), EnvFilter::new("info")));

        let output = with_subscriber(subscriber, future).await;

        (output, exporter.get_finished_spans().unwrap())
    }

    pub(crate) async fn with_subscriber<F: Future>(
        subscriber: impl Into<Dispatch>,
        future: F,
    ) -> F::Output {
        // Without a global subscriber, a span first reached by another test stays disabled here too.
        let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry());
        let _guard = tracing::dispatcher::set_default(&subscriber.into());
        future.await
    }

    pub(crate) fn span_attribute(span: &SpanData, key: &str) -> Option<String> {
        span.attributes
            .iter()
            .find(|attribute| attribute.key.as_str() == key)
            .map(|attribute| attribute.value.to_string())
    }

    async fn span_of(result: Result<()>) -> SpanData {
        let (_, mut spans) =
            exported_spans(async { in_span(tracing::info_span!("span"), async { result }).await })
                .await;
        spans.remove(0)
    }

    #[tokio::test]
    async fn in_span_error_returns_span_with_error_status() {
        // Act
        let actual = span_of(Err(Error::SyncInvariantViolated(1))).await;

        // Assert
        assert_eq!(
            actual.status,
            Status::error("sync invariant violated: 1 resources were not patched")
        );
    }

    #[tokio::test]
    async fn in_span_error_returns_span_with_error_type() {
        // Act
        let actual = span_of(Err(Error::SyncInvariantViolated(1))).await;

        // Assert
        assert_eq!(
            span_attribute(&actual, attribute::ERROR_TYPE),
            Some("sync_invariant_violated".into())
        );
    }

    #[tokio::test]
    async fn in_span_ok_returns_span_with_unset_status() {
        // Act
        let actual = span_of(Ok(())).await;

        // Assert
        assert_eq!(actual.status, Status::Unset);
    }

    #[tokio::test]
    async fn layer_log_returns_span_without_events() {
        // Arrange
        let span = async { tracing::info_span!("span").in_scope(|| tracing::info!("created")) };

        // Act
        let ((), actual) = exported_spans(span).await;

        // Assert
        assert!(actual[0].events.is_empty());
    }

    #[tokio::test]
    async fn layer_span_returns_only_the_attributes_it_declares() {
        // Arrange
        let span = async { tracing::info_span!("span", name = "web").in_scope(|| {}) };

        // Act
        let ((), actual) = exported_spans(span).await;

        // Assert
        assert_eq!(actual[0].attributes, [KeyValue::new("name", "web")]);
    }
}
