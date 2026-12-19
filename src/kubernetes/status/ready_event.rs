use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::runtime::events::{Event, EventType};

use super::{READY, truncate::truncate};

/// The longest Event note Kubernetes accepts, in bytes.
const MAX_NOTE_BYTES: usize = 1024;

/// The Event to emit when a resource's `Ready` condition changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyEvent {
    pub type_: EventType,
    pub reason: String,
    pub message: String,
}

impl ReadyEvent {
    /// Returns the Event for a change of `Ready` from `previous` to `current`.
    ///
    /// An Event is returned only when `Ready`'s status or reason changes:
    /// `Normal` `Ready` when it becomes `True`, and a `Warning` with the reason
    /// when it becomes `False` or its reason changes while `False`. Nothing is
    /// returned for `Unknown`, so rollouts and scaling don't add noise.
    #[must_use]
    pub fn between(previous: &[Condition], current: &[Condition]) -> Option<Self> {
        let current = ready(current)?;
        let previous = ready(previous);

        if previous.is_some_and(|previous| {
            previous.status == current.status && previous.reason == current.reason
        }) {
            return None;
        }

        match current.status.as_str() {
            "True" => Some(Self {
                type_: EventType::Normal,
                reason: READY.into(),
                message: current.message.clone(),
            }),
            "False" => Some(Self {
                type_: EventType::Warning,
                reason: current.reason.clone(),
                message: current.message.clone(),
            }),
            _ => None,
        }
    }
}

impl From<ReadyEvent> for Event {
    fn from(event: ReadyEvent) -> Self {
        Self {
            type_: event.type_,
            reason: event.reason,
            note: Some(truncate(&event.message, MAX_NOTE_BYTES)),
            action: "Reconcile".into(),
            secondary: None,
        }
    }
}

fn ready(conditions: &[Condition]) -> Option<&Condition> {
    conditions.iter().find(|condition| condition.type_ == READY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kubernetes::condition;

    #[test]
    fn between_first_ready_true_returns_normal_ready() {
        // Arrange
        let previous = [];
        let current = [condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for example.onion.",
        )];

        // Act
        let actual = ReadyEvent::between(&previous, &current);

        // Assert
        assert_eq!(
            actual,
            Some(ReadyEvent {
                type_: EventType::Normal,
                reason: "Ready".into(),
                message: "Secret \"web-key\" holds a valid key for example.onion.".into(),
            })
        );
    }

    #[test]
    fn between_false_to_true_returns_normal_ready() {
        // Arrange
        let previous = [condition(
            "Ready",
            "False",
            "SecretNotFound",
            "Secret \"web-key\" was not found.",
        )];
        let current = [condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for example.onion.",
        )];

        // Act
        let actual = ReadyEvent::between(&previous, &current);

        // Assert
        assert_eq!(
            actual,
            Some(ReadyEvent {
                type_: EventType::Normal,
                reason: "Ready".into(),
                message: "Secret \"web-key\" holds a valid key for example.onion.".into(),
            })
        );
    }

    #[test]
    fn between_true_to_false_returns_warning_with_the_reason() {
        // Arrange
        let previous = [condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for example.onion.",
        )];
        let current = [condition(
            "Ready",
            "False",
            "SecretNotFound",
            "Secret \"web-key\" was not found.",
        )];

        // Act
        let actual = ReadyEvent::between(&previous, &current);

        // Assert
        assert_eq!(
            actual,
            Some(ReadyEvent {
                type_: EventType::Warning,
                reason: "SecretNotFound".into(),
                message: "Secret \"web-key\" was not found.".into(),
            })
        );
    }

    #[test]
    fn between_new_reason_while_false_returns_warning_with_the_reason() {
        // Arrange
        let previous = [condition(
            "Ready",
            "False",
            "SecretNotFound",
            "Secret \"web-key\" was not found.",
        )];
        let current = [condition(
            "Ready",
            "False",
            "SecretKeyMissing",
            "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.",
        )];

        // Act
        let actual = ReadyEvent::between(&previous, &current);

        // Assert
        assert_eq!(
            actual,
            Some(ReadyEvent {
                type_: EventType::Warning,
                reason: "SecretKeyMissing".into(),
                message: "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.".into(),
            })
        );
    }

    #[test]
    fn between_only_message_changed_returns_none() {
        // Arrange
        let previous = [condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for old.onion.",
        )];
        let current = [condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for example.onion.",
        )];

        // Act
        let actual = ReadyEvent::between(&previous, &current);

        // Assert
        assert_eq!(actual, None);
    }

    #[test]
    fn between_true_to_unknown_returns_none() {
        // Arrange
        let previous = [condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for example.onion.",
        )];
        let current = [condition(
            "Ready",
            "Unknown",
            "OnionKeyPending",
            "OnionKey \"web-key\" has not caught up yet.",
        )];

        // Act
        let actual = ReadyEvent::between(&previous, &current);

        // Assert
        assert_eq!(actual, None);
    }

    #[test]
    fn event_from_long_message_returns_the_note_truncated() {
        // Arrange
        let event = ReadyEvent {
            type_: EventType::Warning,
            reason: "ApplyRejected".into(),
            message: "a".repeat(2000),
        };

        // Act
        let actual = Event::from(event).note;

        // Assert
        assert_eq!(actual, Some(format!("{}…", "a".repeat(1021))));
    }
}
