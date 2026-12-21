use super::crd::OnionKey;
use crate::{
    Result,
    kubernetes::{Object, Problem, Readiness, Reason, ResourceName},
};

/// What a referenced `OnionKey` means for the resource that uses it: the key
/// when it is ready and has a key id, otherwise the problem.
pub(crate) fn onion_key_outcome(
    name: ResourceName<'_>,
    onion_key: Option<OnionKey>,
) -> Result<OnionKey, Problem> {
    let Some(onion_key) = onion_key else {
        return Err(Problem::new(
            Reason::OnionKeyNotFound,
            format!("OnionKey \"{name}\" was not found."),
        ));
    };
    match onion_key.readiness() {
        Readiness::Ready if onion_key.key_id().is_some() => Ok(onion_key),
        // Ready, as an older operator left it, until this one adds the key id.
        Readiness::NotObserved | Readiness::Ready => Err(Problem::new(
            Reason::OnionKeyPending,
            format!("OnionKey \"{name}\" has not observed the latest change yet."),
        )),
        Readiness::NotReady(message) => Err(Problem::new(
            Reason::OnionKeyNotReady,
            format!("OnionKey \"{name}\" is not ready: {message}"),
        )),
        Readiness::Progressing(message) => Err(Problem::new(
            Reason::OnionKeyPending,
            format!("OnionKey \"{name}\" is progressing: {message}"),
        )),
        Readiness::Stalled(message) => Err(Problem::new(
            Reason::OnionKeyStalled,
            format!("OnionKey \"{name}\" is stalled: {message}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
    use kube::core::ObjectMeta;

    use super::*;
    use crate::{
        controllers::onion_key::OnionKeyStatus,
        kubernetes::condition,
        tor::{ExpandedSecretKey, KeyId},
    };

    fn onion_key(conditions: Vec<Condition>) -> OnionKey {
        OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            status: Some(OnionKeyStatus {
                conditions,
                key_id: Some(KeyId::from(&ExpandedSecretKey::generate())),
                observed_generation: Some(1),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn onion_key_outcome_missing_returns_onion_key_not_found() {
        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), None);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionKeyNotFound,
                "OnionKey \"web-key\" was not found.",
            ))
        );
    }

    #[test]
    fn onion_key_outcome_not_ready_returns_onion_key_not_ready() {
        // Arrange
        let onion_key = onion_key(vec![
            condition(
                "Ready",
                "False",
                "SecretNotFound",
                "Secret \"web-key\" was not found.",
            ),
            condition(
                "Reconciling",
                "True",
                "SecretNotFound",
                "Secret \"web-key\" was not found.",
            ),
        ]);

        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), Some(onion_key));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionKeyNotReady,
                "OnionKey \"web-key\" is not ready: Secret \"web-key\" was not found.",
            ))
        );
    }

    #[test]
    fn onion_key_outcome_ready_returns_the_onion_key() {
        // Arrange
        let onion_key = onion_key(vec![condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key.",
        )]);

        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), Some(onion_key.clone()));

        // Assert
        assert_eq!(actual, Ok(onion_key));
    }

    #[test]
    fn onion_key_outcome_ready_unknown_returns_onion_key_pending() {
        // Arrange
        let onion_key = onion_key(vec![condition(
            "Ready",
            "Unknown",
            "SomeFutureReason",
            "Working on it.",
        )]);

        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), Some(onion_key));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionKeyPending,
                "OnionKey \"web-key\" is progressing: Working on it.",
            ))
        );
    }

    #[test]
    fn onion_key_outcome_ready_without_key_id_returns_onion_key_pending() {
        // Arrange
        let mut onion_key = onion_key(vec![condition(
            "Ready",
            "True",
            "Ready",
            "Secret \"web-key\" holds a valid key for example.onion.",
        )]);
        if let Some(status) = &mut onion_key.status {
            status.key_id = None;
        }

        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), Some(onion_key));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionKeyPending,
                "OnionKey \"web-key\" has not observed the latest change yet.",
            ))
        );
    }

    #[test]
    fn onion_key_outcome_stalled_returns_onion_key_stalled() {
        // Arrange
        let onion_key = onion_key(vec![
            condition(
                "Ready",
                "False",
                "SecretKeyMissing",
                "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.",
            ),
            condition(
                "Stalled",
                "True",
                "SecretKeyMissing",
                "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.",
            ),
        ]);

        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), Some(onion_key));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionKeyStalled,
                "OnionKey \"web-key\" is stalled: Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.",
            ))
        );
    }

    #[test]
    fn onion_key_outcome_without_status_returns_onion_key_pending() {
        // Arrange
        let onion_key = OnionKey::default();

        // Act
        let actual = onion_key_outcome(ResourceName::new("web-key"), Some(onion_key));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionKeyPending,
                "OnionKey \"web-key\" has not observed the latest change yet.",
            ))
        );
    }
}
