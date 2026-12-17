use std::time::Duration;

use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
use kube::{Resource, runtime::controller::Action};

use super::{crd::OnionKey, error::SecretError};
use crate::{
    Result,
    kubernetes::{Failure, conditions},
    tor::Hostname,
};

pub(super) struct State {
    pub(super) hostname: Result<Result<Hostname, SecretError>, Failure>,
}

impl State {
    pub(super) fn action(&self) -> Action {
        match self.hostname {
            Ok(Ok(_)) => Action::requeue(Duration::from_hours(1)),
            Ok(Err(_)) | Err(_) => Action::requeue(Duration::from_secs(5)),
        }
    }

    pub(super) fn conditions(&self, object: &OnionKey, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;
        let secret_name = object.secret_name();

        match &self.hostname {
            Ok(Ok(hostname)) => conditions(
                &[],
                &format!("Secret \"{secret_name}\" holds a valid key for {hostname}."),
                generation,
                now,
            ),
            Ok(Err(error)) => conditions(&[error.problem(&secret_name)], "", generation, now),
            Err(failure) => conditions(std::slice::from_ref(&failure.problem), "", generation, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret},
        tor,
    };
    use kube::core::ObjectMeta;

    #[test]
    fn conditions_valid_key_returns_ready_true() {
        // Arrange
        let state = State {
            hostname: Ok(Ok(Hostname::new("example.onion".into()))),
        };
        let object = OnionKey {
            metadata: ObjectMeta {
                generation: Some(3),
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
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Secret \"web-key\" holds a valid key for example.onion.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            }]
        );
    }

    #[test]
    fn conditions_secret_not_found_returns_ready_false_and_reconciling() {
        // Arrange
        let state = State {
            hostname: Ok(Err(SecretError::NotFound)),
        };
        let object = OnionKey {
            metadata: ObjectMeta {
                generation: Some(3),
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
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" was not found.".into(),
                    observed_generation: Some(3),
                    reason: "SecretNotFound".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" was not found.".into(),
                    observed_generation: Some(3),
                    reason: "SecretNotFound".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_secret_key_missing_returns_ready_false_and_stalled() {
        // Arrange
        let state = State {
            hostname: Ok(Err(SecretError::SecretKeyMissing)),
        };
        let object = OnionKey {
            metadata: ObjectMeta {
                generation: Some(3),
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
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.".into(),
                    observed_generation: Some(3),
                    reason: "SecretKeyMissing".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" has no \"hs_ed25519_secret_key\" entry.".into(),
                    observed_generation: Some(3),
                    reason: "SecretKeyMissing".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_public_key_malformed_returns_ready_false_and_stalled_with_the_error() {
        // Arrange
        let state = State {
            hostname: Ok(Err(SecretError::PublicKeyMalformed(
                tor::Error::ParseError("invalid length".into()),
            ))),
        };
        let object = OnionKey {
            metadata: ObjectMeta {
                generation: Some(3),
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
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" has a malformed \"hs_ed25519_public_key\" entry: parse error: invalid length.".into(),
                    observed_generation: Some(3),
                    reason: "PublicKeyMalformed".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Secret \"web-key\" has a malformed \"hs_ed25519_public_key\" entry: parse error: invalid length.".into(),
                    observed_generation: Some(3),
                    reason: "PublicKeyMalformed".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }
}
