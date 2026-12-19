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
            Ok(Err(error)) => conditions(&[error.problem(secret_name)], "", generation, now),
            Err(failure) => conditions(std::slice::from_ref(&failure.problem), "", generation, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    use super::*;
    use crate::controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret};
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
}
