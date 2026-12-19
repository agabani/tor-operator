pub mod metrics;
pub mod otel;
mod otel_args;
mod span;

use opentelemetry::InstrumentationScope;

pub use otel_args::{OtelArgs, OtelExporter, OtlpCompression, OtlpProtocol};
#[cfg(test)]
pub(crate) use span::tests::{exported_spans, span_attribute};
pub(crate) use span::{in_span, record_error};

/// What the operator's own metrics and spans are recorded by.
fn scope() -> InstrumentationScope {
    InstrumentationScope::builder("tor-operator")
        .with_version(env!("CARGO_PKG_VERSION"))
        .build()
}
