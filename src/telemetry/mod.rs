pub(crate) mod attribute;
mod logs;
pub mod metrics;
pub mod otel;
mod otel_args;
mod span;

use opentelemetry::InstrumentationScope;

pub use logs::LogFormat;
pub use otel_args::{OtelArgs, OtelExporter, OtlpCompression, OtlpProtocol};
pub(crate) use span::{in_span, record_error};
#[cfg(test)]
pub(crate) use {
    logs::tests::logged,
    metrics::tests::TestMetrics,
    span::tests::{exported_spans, span_attribute},
};

/// What the operator's own metrics and spans are recorded by.
fn scope() -> InstrumentationScope {
    InstrumentationScope::builder("tor-operator")
        .with_version(env!("CARGO_PKG_VERSION"))
        .build()
}
