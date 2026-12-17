use crate::{
    kubernetes::{Problem, Reason, ResourceName},
    tor,
};

pub(super) enum SecretError {
    HostnameMissing,
    HostnameMalformed(tor::Error),
    HostnameMismatch,
    NotFound,
    PublicKeyMissing,
    PublicKeyMalformed(tor::Error),
    PublicKeyMismatch,
    SecretKeyMissing,
    SecretKeyMalformed(tor::Error),
}

impl SecretError {
    /// What was wrong with the Secret, phrased to follow "because".
    pub(super) fn cause(&self) -> &'static str {
        match self {
            SecretError::NotFound => "the Secret was not found",
            SecretError::SecretKeyMissing => "its \"hs_ed25519_secret_key\" entry was missing",
            SecretError::SecretKeyMalformed(_) => {
                "its \"hs_ed25519_secret_key\" entry was malformed"
            }
            SecretError::PublicKeyMissing => "its \"hs_ed25519_public_key\" entry was missing",
            SecretError::PublicKeyMalformed(_) => {
                "its \"hs_ed25519_public_key\" entry was malformed"
            }
            SecretError::PublicKeyMismatch => {
                "its \"hs_ed25519_public_key\" entry did not match \"hs_ed25519_secret_key\""
            }
            SecretError::HostnameMissing => "its \"hostname\" entry was missing",
            SecretError::HostnameMalformed(_) => "its \"hostname\" entry was malformed",
            SecretError::HostnameMismatch => {
                "its \"hostname\" entry did not match \"hs_ed25519_public_key\""
            }
        }
    }

    pub(super) fn problem(&self, secret_name: &ResourceName) -> Problem {
        match self {
            SecretError::NotFound => Problem::new(
                Reason::SecretNotFound,
                format!("Secret \"{secret_name}\" was not found."),
            ),
            SecretError::SecretKeyMissing => Problem::new(
                Reason::SecretKeyMissing,
                format!("Secret \"{secret_name}\" has no \"hs_ed25519_secret_key\" entry."),
            ),
            SecretError::SecretKeyMalformed(error) => Problem::new(
                Reason::SecretKeyMalformed,
                format!(
                    "Secret \"{secret_name}\" has a malformed \"hs_ed25519_secret_key\" entry: {error}."
                ),
            ),
            SecretError::PublicKeyMissing => Problem::new(
                Reason::PublicKeyMissing,
                format!("Secret \"{secret_name}\" has no \"hs_ed25519_public_key\" entry."),
            ),
            SecretError::PublicKeyMalformed(error) => Problem::new(
                Reason::PublicKeyMalformed,
                format!(
                    "Secret \"{secret_name}\" has a malformed \"hs_ed25519_public_key\" entry: {error}."
                ),
            ),
            SecretError::PublicKeyMismatch => Problem::new(
                Reason::PublicKeyMismatch,
                format!(
                    "Secret \"{secret_name}\": \"hs_ed25519_public_key\" does not match \"hs_ed25519_secret_key\"."
                ),
            ),
            SecretError::HostnameMissing => Problem::new(
                Reason::HostnameMissing,
                format!("Secret \"{secret_name}\" has no \"hostname\" entry."),
            ),
            SecretError::HostnameMalformed(error) => Problem::new(
                Reason::HostnameMalformed,
                format!("Secret \"{secret_name}\" has a malformed \"hostname\" entry: {error}."),
            ),
            SecretError::HostnameMismatch => Problem::new(
                Reason::HostnameMismatch,
                format!(
                    "Secret \"{secret_name}\": \"hostname\" does not match \"hs_ed25519_public_key\"."
                ),
            ),
        }
    }
}
