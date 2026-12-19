use crate::controllers::onion_balance::MAX_ONION_SERVICES;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a resource could not be reconciled.
#[derive(Debug)]
pub enum Error {
    Kube(kube::Error),
    MissingObjectKey(&'static str),
    NameConflict(String),
    SyncInvariantViolated(usize),
    TooManyOnionServices(&'static str),
}

impl std::error::Error for Error {}

impl From<kube::Error> for Error {
    fn from(e: kube::Error) -> Self {
        Self::Kube(e)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Kube(e) => write!(f, "kubernetes error: {e}"),
            Self::MissingObjectKey(key) => write!(f, "missing object key: {key}"),
            Self::NameConflict(name) => {
                write!(f, "\"{name}\" already exists and belongs to something else")
            }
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
        }
    }
}
