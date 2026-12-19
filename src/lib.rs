pub mod cli;
pub mod commands;
pub mod controllers;
mod kubernetes;
pub mod telemetry;
pub mod tor;

use controllers::onion_balance::MAX_ONION_SERVICES;

#[derive(Debug)]
pub enum Error {
    Kube(kube::Error),
    MissingConfiguration(&'static str),
    MissingObjectKey(&'static str),
    NameConflict(String),
    OtlpExporter(opentelemetry_otlp::ExporterBuildError),
    SyncInvariantViolated(usize),
    TooManyOnionServices(&'static str),
    UnsupportedOtlpProtocol(opentelemetry_otlp::Protocol),
}

impl std::error::Error for Error {}

impl From<kube::Error> for Error {
    fn from(e: kube::Error) -> Self {
        Self::Kube(e)
    }
}

impl From<opentelemetry_otlp::ExporterBuildError> for Error {
    fn from(e: opentelemetry_otlp::ExporterBuildError) -> Self {
        Self::OtlpExporter(e)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Kube(e) => write!(f, "kubernetes error: {e}"),
            Self::MissingConfiguration(msg) => write!(f, "missing configuration: {msg}"),
            Self::MissingObjectKey(key) => write!(f, "missing object key: {key}"),
            Self::NameConflict(name) => {
                write!(f, "\"{name}\" already exists and belongs to something else")
            }
            Self::OtlpExporter(e) => write!(f, "OTLP exporter error: {e}"),
            Self::SyncInvariantViolated(count) => {
                write!(
                    f,
                    "sync invariant violated: {count} resources were not patched"
                )
            }
            Self::TooManyOnionServices(field) => {
                write!(
                    f,
                    "{field} asks for more than {MAX_ONION_SERVICES} OnionServices, and tor clients reject an address with more"
                )
            }
            Self::UnsupportedOtlpProtocol(protocol) => {
                write!(f, "unsupported OTLP protocol: {protocol:?}")
            }
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
