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

#[cfg(test)]
mod tests {
    use super::*;

    fn errors() -> Vec<SecretError> {
        vec![
            SecretError::HostnameMissing,
            SecretError::HostnameMalformed(tor::Error::ParseError("bad hostname".into())),
            SecretError::HostnameMismatch,
            SecretError::NotFound,
            SecretError::PublicKeyMissing,
            SecretError::PublicKeyMalformed(tor::Error::ParseError("bad public key".into())),
            SecretError::PublicKeyMismatch,
            SecretError::SecretKeyMissing,
            SecretError::SecretKeyMalformed(tor::Error::ParseError("bad secret key".into())),
        ]
    }

    #[test]
    fn secret_error_cause_each_error_returns_its_cause() {
        // Arrange
        let errors = errors();

        // Act
        let actual: Vec<_> = errors.iter().map(SecretError::cause).collect();

        // Assert
        assert_eq!(
            actual,
            [
                "its \"hostname\" entry was missing",
                "its \"hostname\" entry was malformed",
                "its \"hostname\" entry did not match \"hs_ed25519_public_key\"",
                "the Secret was not found",
                "its \"hs_ed25519_public_key\" entry was missing",
                "its \"hs_ed25519_public_key\" entry was malformed",
                "its \"hs_ed25519_public_key\" entry did not match \"hs_ed25519_secret_key\"",
                "its \"hs_ed25519_secret_key\" entry was missing",
                "its \"hs_ed25519_secret_key\" entry was malformed",
            ]
        );
    }

    #[test]
    fn secret_error_problem_each_error_returns_its_reason_and_message() {
        // Arrange
        let errors = errors();
        let secret_name = ResourceName::from("web-key".to_string());

        // Act
        let actual: Vec<_> = errors
            .iter()
            .map(|error| error.problem(&secret_name))
            .collect();

        // Assert
        assert_eq!(
            actual,
            [
                Problem::new(
                    Reason::HostnameMissing,
                    "Secret \"web-key\" has no \"hostname\" entry.",
                ),
                Problem::new(
                    Reason::HostnameMalformed,
                    "Secret \"web-key\" has a malformed \"hostname\" entry: parse error: bad hostname.",
                ),
                Problem::new(
                    Reason::HostnameMismatch,
                    "Secret \"web-key\": \"hostname\" does not match \"hs_ed25519_public_key\".",
                ),
                Problem::new(Reason::SecretNotFound, "Secret \"web-key\" was not found."),
                Problem::new(
                    Reason::PublicKeyMissing,
                    "Secret \"web-key\" has no \"hs_ed25519_public_key\" entry.",
                ),
                Problem::new(
                    Reason::PublicKeyMalformed,
                    "Secret \"web-key\" has a malformed \"hs_ed25519_public_key\" entry: parse error: bad public key.",
                ),
                Problem::new(
                    Reason::PublicKeyMismatch,
                    "Secret \"web-key\": \"hs_ed25519_public_key\" does not match \"hs_ed25519_secret_key\".",
                ),
                Problem::new(
                    Reason::SecretKeyMissing,
                    "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.",
                ),
                Problem::new(
                    Reason::SecretKeyMalformed,
                    "Secret \"web-key\" has a malformed \"hs_ed25519_secret_key\" entry: parse error: bad secret key.",
                ),
            ]
        );
    }
}
