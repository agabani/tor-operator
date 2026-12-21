use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
use kube::{Resource, runtime::controller::Action};

use super::{crd::OnionKey, error::SecretError, generate::Key};
use crate::{
    Result,
    kubernetes::{Failure, REQUEUE_APPLIED, REQUEUE_WAITING, conditions},
};

pub(super) struct State {
    pub(super) key: Result<Result<Key, SecretError>, Failure>,
}

impl State {
    pub(super) fn action(&self) -> Action {
        match self.key {
            Ok(Ok(_)) => Action::requeue(REQUEUE_APPLIED),
            Ok(Err(_)) | Err(_) => Action::requeue(REQUEUE_WAITING),
        }
    }

    pub(super) fn conditions(&self, object: &OnionKey, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;
        let secret_name = object.secret_name();

        match &self.key {
            Ok(Ok(_)) => conditions(
                &[],
                &format!("Secret \"{secret_name}\" holds a valid key."),
                generation,
                now,
            ),
            Ok(Err(error)) => conditions(&[error.problem(secret_name)], "", generation, now),
            Err(failure) => conditions(std::slice::from_ref(&failure.problem), "", generation, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret},
        kubernetes::condition,
        tor::{ExpandedSecretKey, Hostname, KeyId},
    };

    #[test]
    fn conditions_valid_key_returns_ready_true() {
        // Arrange
        let state = State {
            key: Ok(Ok(Key {
                hostname: Hostname::new("example.onion".into()),
                id: KeyId::from(&ExpandedSecretKey::generate()),
            })),
        };
        let object = OnionKey {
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
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![condition(
                "Ready",
                "True",
                "Ready",
                "Secret \"web-key\" holds a valid key."
            )]
        );
    }
}
