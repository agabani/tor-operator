pub mod metrics;
pub mod otel;
mod otel_args;

pub use otel_args::{OtelArgs, OtelExporter, OtlpCompression, OtlpProtocol};
