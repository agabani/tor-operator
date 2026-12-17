use kube::Resource;

use super::crd::OnionKey;
use crate::{
    Result,
    kubernetes::{Problem, Readiness, Reason, ResourceName, readiness},
};

/// What a referenced `OnionKey` means for the resource that uses it: the key
/// when it is ready, otherwise the problem.
pub(crate) fn onion_key_outcome(
    name: &ResourceName,
    onion_key: Option<OnionKey>,
) -> Result<OnionKey, Problem> {
    let Some(onion_key) = onion_key else {
        return Err(Problem::new(
            Reason::OnionKeyNotFound,
            format!("OnionKey \"{name}\" was not found."),
        ));
    };

    let status = onion_key.status.as_ref();

    match readiness(
        onion_key.meta().generation,
        status.and_then(|status| status.observed_generation),
        status.map_or(&[], |status| &status.conditions),
    ) {
        Readiness::NotObserved => Err(Problem::new(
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
        Readiness::Ready => Ok(onion_key),
        Readiness::Stalled(message) => Err(Problem::new(
            Reason::OnionKeyStalled,
            format!("OnionKey \"{name}\" is stalled: {message}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    use super::*;
    use crate::controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret, OnionKeyStatus};
    use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
    use kube::core::ObjectMeta;

    #[test]
    fn onion_key_outcome_missing_returns_onion_key_not_found() {
        // Act
        let actual = onion_key_outcome(&ResourceName::from("web-key".to_string()), None);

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
    fn onion_key_outcome_without_status_returns_onion_key_pending() {
        // Arrange
        let onion_key = OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        };

        // Act
        let actual = onion_key_outcome(&ResourceName::from("web-key".to_string()), Some(onion_key));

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
        let onion_key = OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: Some(OnionKeyStatus {
                conditions: vec![
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry."
                            .into(),
                        observed_generation: Some(1),
                        reason: "SecretKeyMissing".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    },
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry."
                            .into(),
                        observed_generation: Some(1),
                        reason: "SecretKeyMissing".into(),
                        status: "True".into(),
                        type_: "Stalled".into(),
                    },
                ],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = onion_key_outcome(&ResourceName::from("web-key".to_string()), Some(onion_key));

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
    fn onion_key_outcome_not_ready_returns_onion_key_not_ready() {
        // Arrange
        let onion_key = OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: Some(OnionKeyStatus {
                conditions: vec![
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"web-key\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    },
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"web-key\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "True".into(),
                        type_: "Reconciling".into(),
                    },
                ],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = onion_key_outcome(&ResourceName::from("web-key".to_string()), Some(onion_key));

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
    fn onion_key_outcome_ready_unknown_returns_onion_key_pending() {
        // Arrange
        let onion_key = OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: Some(OnionKeyStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Working on it.".into(),
                    observed_generation: Some(1),
                    reason: "SomeFutureReason".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = onion_key_outcome(&ResourceName::from("web-key".to_string()), Some(onion_key));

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
    fn onion_key_outcome_ready_returns_the_onion_key() {
        // Arrange
        let onion_key = OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: Some(OnionKeyStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" holds a valid key for example.onion.".into(),
                    observed_generation: Some(1),
                    reason: "Ready".into(),
                    status: "True".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = onion_key_outcome(
            &ResourceName::from("web-key".to_string()),
            Some(onion_key.clone()),
        );

        // Assert
        assert_eq!(actual, Ok(onion_key));
    }
}
