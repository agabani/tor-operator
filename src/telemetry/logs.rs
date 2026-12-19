use std::{
    env,
    error::Error,
    fmt::{self, Debug},
};

use clap::ValueEnum;
use tracing::{
    Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    EnvFilter, Layer,
    field::{RecordFields, VisitOutput as _},
    fmt::{
        FormatFields, MakeWriter,
        format::{DefaultVisitor, Writer},
    },
    registry::LookupSpan,
};

/// What is logged unless `RUST_LOG` says otherwise.
///
/// The operator logs what goes wrong with Kubernetes itself. `kube_client` would also log whole
/// responses, which can hold Secrets.
const DEFAULT_DIRECTIVES: &str = "error,kube_client=off,kube_runtime=off";

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    #[value(name = "json")]
    Json,
    #[value(name = "text")]
    Text,
}

/// The logs to write, from `RUST_LOG`.
pub(super) fn filter_from_env() -> EnvFilter {
    filter(&env::var("RUST_LOG").unwrap_or_default())
}

fn filter(rust_log: &str) -> EnvFilter {
    EnvFilter::builder().parse_lossy(format!("{DEFAULT_DIRECTIVES},{rust_log}"))
}

/// Writes the logs to `writer`, which shows colors if it is a `terminal`.
pub(super) fn layer<S, W>(
    format: LogFormat,
    writer: W,
    terminal: bool,
) -> Box<dyn Layer<S> + Send + Sync>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let mut layer = tracing_subscriber::fmt::layer().with_writer(writer);
    if !terminal {
        layer.set_ansi(false);
    }

    match format {
        LogFormat::Json => layer.json().with_current_span(false).boxed(),
        LogFormat::Text => layer.fmt_fields(TextFields).boxed(),
    }
}

/// The default text format, without the fields that are only for traces.
struct TextFields;

impl<'w> FormatFields<'w> for TextFields {
    fn format_fields<R>(&self, writer: Writer<'w>, fields: R) -> fmt::Result
    where
        R: RecordFields,
    {
        let mut visitor = DefaultVisitor::new(writer, true);
        fields.record(&mut WithoutOtel(&mut visitor));
        visitor.finish()
    }
}

struct WithoutOtel<'a, V>(&'a mut V);

impl<V> Visit for WithoutOtel<'_, V>
where
    V: Visit,
{
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if !is_otel(field) {
            self.0.record_debug(field, value);
        }
    }

    fn record_error(&mut self, field: &Field, value: &(dyn Error + 'static)) {
        if !is_otel(field) {
            self.0.record_error(field, value);
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if !is_otel(field) {
            self.0.record_str(field, value);
        }
    }
}

fn is_otel(field: &Field) -> bool {
    field.name().starts_with("otel.")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        io::{self, Write},
        sync::{Arc, Mutex},
    };

    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;
    use crate::telemetry::span::tests::with_subscriber;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }

        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }
    }

    /// The lines that `future` logs at `info` and above, as text.
    pub(crate) async fn logged(future: impl Future) -> Vec<String> {
        let written = Buffer::default();
        let writer = written.clone();
        let layer = tracing_subscriber::fmt::layer()
            .fmt_fields(TextFields)
            .with_ansi(false)
            .with_target(false)
            .with_writer(move || writer.clone())
            .without_time()
            .with_filter(filter("info"));

        with_subscriber(tracing_subscriber::registry().with(layer), future).await;

        let written = written.0.lock().unwrap();
        String::from_utf8_lossy(&written)
            .lines()
            .map(|line| line.trim().to_owned())
            .collect()
    }

    #[test]
    fn filter_kubernetes_library_level_returns_it_over_the_default() {
        // Act
        let actual = filter("info,kube_client=debug").to_string();

        // Assert
        assert!(actual.contains("kube_client=debug"), "{actual}");
    }

    #[test]
    fn filter_level_returns_kubernetes_libraries_off() {
        // Act
        let actual = filter("info").to_string();

        // Assert
        assert!(actual.contains("kube_client=off"), "{actual}");
    }

    #[tokio::test]
    async fn layer_json_returns_an_object_per_line() {
        // Arrange
        let written = Buffer::default();
        let writer = written.clone();
        let layer = layer(LogFormat::Json, move || writer.clone(), false);

        // Act
        with_subscriber(tracing_subscriber::registry().with(layer), async {
            tracing::info!(reason = "Ready", "event");
        })
        .await;

        // Assert
        let actual =
            serde_json::from_slice::<serde_json::Value>(&written.0.lock().unwrap()).unwrap();
        assert_eq!(
            actual["fields"],
            serde_json::json!({ "message": "event", "reason": "Ready" })
        );
    }

    #[tokio::test]
    async fn layer_text_without_a_terminal_returns_no_color_codes() {
        // Arrange
        let written = Buffer::default();
        let writer = written.clone();
        let layer = layer(LogFormat::Text, move || writer.clone(), false);

        // Act
        with_subscriber(tracing_subscriber::registry().with(layer), async {
            tracing::info!("event");
        })
        .await;

        // Assert
        let actual = String::from_utf8(written.0.lock().unwrap().clone()).unwrap();
        assert!(actual.ends_with("event\n"), "{actual}");
        assert!(!actual.contains('\u{1b}'), "{actual}");
    }

    #[tokio::test]
    async fn text_fields_span_returns_it_without_otel_fields() {
        // Act
        let actual = logged(async {
            tracing::info_span!(
                "reconcile",
                otel.name = "reconcile OnionKey",
                kind = "OnionKey"
            )
            .in_scope(|| tracing::info!("updated"));
        })
        .await;

        // Assert
        assert_eq!(actual, [r#"INFO reconcile{kind="OnionKey"}: updated"#]);
    }
}
