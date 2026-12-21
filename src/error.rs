use std::borrow::Cow;

use crate::{controllers::onion_balance::MAX_ONION_SERVICES, kubernetes::REQUEST_TIMEOUT};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a resource could not be reconciled.
#[derive(Debug)]
pub enum Error {
    /// The spec's field, at this path, is not an onion address.
    HostnameMalformed(String),
    Kube(kube::Error),
    MissingObjectKey(&'static str),
    NameConflict(String),
    RequestTimeout,
    /// The resource was deleted while it reconciled, so nothing is left to do.
    ResourceDeleted,
    TooManyOnionServices(&'static str),
}

impl Error {
    /// The `error.type` of metrics and spans: the status code, when the Kubernetes API answered.
    pub(crate) fn error_type(&self) -> Cow<'static, str> {
        match self {
            Self::HostnameMalformed(_) => "hostname_malformed".into(),
            Self::Kube(kube::Error::Api(status)) => status.code.to_string().into(),
            Self::Kube(_) => "kubernetes_client".into(),
            Self::MissingObjectKey(_) => "missing_object_key".into(),
            Self::NameConflict(_) => "name_conflict".into(),
            Self::RequestTimeout => "timeout".into(),
            Self::ResourceDeleted => "resource_deleted".into(),
            Self::TooManyOnionServices(_) => "too_many_onion_services".into(),
        }
    }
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
            Self::HostnameMalformed(field) => write!(f, "{field} is not an onion address"),
            Self::Kube(kube::Error::Api(status)) if !status.message.is_empty() => {
                write!(f, "kubernetes error: {} ({})", status.message, status.code)
            }
            Self::Kube(e) => write!(f, "kubernetes error: {e}"),
            Self::MissingObjectKey(key) => write!(f, "missing object key: {key}"),
            Self::NameConflict(name) => {
                write!(f, "\"{name}\" already exists and belongs to something else")
            }
            Self::RequestTimeout => {
                write!(
                    f,
                    "kubernetes did not answer within {} seconds",
                    REQUEST_TIMEOUT.as_secs()
                )
            }
            Self::ResourceDeleted => write!(f, "the resource was deleted"),
            Self::TooManyOnionServices(field) => {
                write!(
                    f,
                    "{field} asks for more than {MAX_ONION_SERVICES} OnionServices, and tor clients reject an address with more"
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use kube::core::Status;

    use super::*;

    #[test]
    fn display_rejected_request_returns_message_and_status_code() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 403,
            message: "configmaps \"web\" is forbidden".into(),
            ..Default::default()
        })));

        // Act
        let actual = error.to_string();

        // Assert
        assert_eq!(
            actual,
            "kubernetes error: configmaps \"web\" is forbidden (403)"
        );
    }
}
