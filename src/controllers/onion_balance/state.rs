use std::time::Duration;

use k8s_openapi::{
    api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp,
};
use kube::{Resource, runtime::controller::Action};

use super::crd::OnionBalance;
use crate::{
    Result,
    controllers::onion_key::OnionKey,
    kubernetes::{Failure, Problem, conditions, deployment_conditions},
    tor::TorrcTemplateError,
};

pub(super) struct State {
    pub(super) applied: Result<Applied, Failure>,
    pub(super) torrc: Result<(), TorrcTemplateError>,
}

pub(super) struct Applied {
    pub(super) deployment: Option<Deployment>,
    pub(super) onion_key: Result<OnionKey, Problem>,
}

impl State {
    pub(super) fn action(&self) -> Action {
        if self
            .applied
            .as_ref()
            .is_ok_and(|applied| applied.onion_key.is_ok())
        {
            Action::requeue(Duration::from_hours(1))
        } else {
            Action::requeue(Duration::from_secs(5))
        }
    }

    pub(super) fn conditions(&self, object: &OnionBalance, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;

        let applied = match &self.applied {
            Ok(applied) => applied,
            Err(failure) => {
                return conditions(std::slice::from_ref(&failure.problem), "", generation, now);
            }
        };

        let mut problems = vec![];

        if let Err(problem) = &applied.onion_key {
            problems.push(problem.clone());
        }

        if let Err(error) = &self.torrc {
            problems.push(error.into());
        }

        deployment_conditions(
            object.deployment_name(),
            applied.deployment.as_ref(),
            &problems,
            generation,
            now,
        )
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
    use kube::core::ObjectMeta;

    use super::*;
    use crate::kubernetes::Reason;

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            applied: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile Deployment \"balance\": admission webhook \"policy.example.com\" denied the request.",
                ),
            }),
            torrc: Ok(()),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile Deployment \"balance\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile Deployment \"balance\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_key_not_found_and_invalid_torrc_returns_ready_false_and_stalled_with_both_problems()
     {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                deployment: None,
                onion_key: Err(Problem::new(
                    Reason::OnionKeyNotFound,
                    "OnionKey \"balance-key\" was not found.",
                )),
            }),
            torrc: Err(TorrcTemplateError::PlaceholderNotFound),
        };
        let object = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("balance".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey \"balance-key\" was not found.".into(),
                    observed_generation: Some(3),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey \"balance-key\" was not found.".into(),
                    observed_generation: Some(3),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }
}
