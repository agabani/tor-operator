use kube::runtime::events::{Event, EventType};

use super::{crd::OnionKey, error::SecretError};
use crate::kubernetes::ResourceName;

/// The Event to emit when an `OnionKey` generates a key.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct KeyEvent {
    type_: EventType,
    reason: &'static str,
    message: String,
}

impl KeyEvent {
    /// The first key for an `OnionKey`.
    fn generated(secret_name: &ResourceName) -> Self {
        Self {
            type_: EventType::Normal,
            reason: "KeyGenerated",
            message: format!("Generated a new key in Secret \"{secret_name}\"."),
        }
    }

    /// A key is the first only while the `OnionKey` has no status: a later one
    /// may replace a published key, and `status.hostname` is cleared whenever
    /// `Ready` isn't `True`.
    pub(super) fn new(object: &OnionKey, cause: &SecretError) -> Self {
        if object.status.is_none() {
            return Self::generated(&object.secret_name());
        }

        Self::replaced(&object.secret_name(), cause)
    }

    /// A key that may replace one already published, so the onion address has
    /// changed.
    fn replaced(secret_name: &ResourceName, cause: &SecretError) -> Self {
        Self {
            type_: EventType::Warning,
            reason: "KeyReplaced",
            message: format!(
                "Replaced the key in Secret \"{secret_name}\" because {}; the onion address has changed.",
                cause.cause()
            ),
        }
    }
}

impl From<KeyEvent> for Event {
    fn from(event: KeyEvent) -> Self {
        Event {
            type_: event.type_,
            reason: event.reason.into(),
            note: Some(event.message),
            action: "GenerateKey".into(),
            secondary: None,
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret, OnionKeyStatus},
        tor,
    };
    use kube::core::ObjectMeta;

    #[test]
    fn key_event_generated_returns_normal_key_generated() {
        // Arrange
        let secret_name = ResourceName::from("web-key".to_string());

        // Act
        let actual = KeyEvent::generated(&secret_name);

        // Assert
        assert_eq!(
            actual,
            KeyEvent {
                type_: EventType::Normal,
                reason: "KeyGenerated",
                message: "Generated a new key in Secret \"web-key\".".into(),
            }
        );
    }

    #[test]
    fn key_event_new_status_without_hostname_returns_warning_key_replaced() {
        // Arrange
        let object = OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec {
                auto_generate: true,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: Some(OnionKeyStatus {
                auto_generated: false,
                conditions: vec![],
                hostname: None,
                observed_generation: Some(1),
            }),
        };

        // Act
        let actual = KeyEvent::new(&object, &SecretError::NotFound);

        // Assert
        assert_eq!(
            actual,
            KeyEvent {
                type_: EventType::Warning,
                reason: "KeyReplaced",
                message: "Replaced the key in Secret \"web-key\" because the Secret was not found; the onion address has changed.".into(),
            }
        );
    }

    #[test]
    fn key_event_new_without_status_returns_normal_key_generated() {
        // Arrange
        let object = OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec {
                auto_generate: true,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        };

        // Act
        let actual = KeyEvent::new(&object, &SecretError::NotFound);

        // Assert
        assert_eq!(
            actual,
            KeyEvent {
                type_: EventType::Normal,
                reason: "KeyGenerated",
                message: "Generated a new key in Secret \"web-key\".".into(),
            }
        );
    }

    #[test]
    fn key_event_replaced_secret_not_found_returns_warning_key_replaced_with_the_cause() {
        // Arrange
        let secret_name = ResourceName::from("web-key".to_string());

        // Act
        let actual = KeyEvent::replaced(&secret_name, &SecretError::NotFound);

        // Assert
        assert_eq!(
            actual,
            KeyEvent {
                type_: EventType::Warning,
                reason: "KeyReplaced",
                message: "Replaced the key in Secret \"web-key\" because the Secret was not found; the onion address has changed.".into(),
            }
        );
    }

    #[test]
    fn key_event_replaced_malformed_secret_key_returns_warning_key_replaced_with_the_cause() {
        // Arrange
        let secret_name = ResourceName::from("web-key".to_string());

        // Act
        let actual = KeyEvent::replaced(
            &secret_name,
            &SecretError::SecretKeyMalformed(tor::Error::ParseError("invalid length".into())),
        );

        // Assert
        assert_eq!(
            actual,
            KeyEvent {
                type_: EventType::Warning,
                reason: "KeyReplaced",
                message: "Replaced the key in Secret \"web-key\" because its \"hs_ed25519_secret_key\" entry was malformed; the onion address has changed.".into(),
            }
        );
    }
}
