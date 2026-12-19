use k8s_openapi::{
    api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp,
};
use kube::runtime::controller::Action;

use crate::{
    Result,
    controllers::onion_key::OnionKey,
    kubernetes::{
        Failure, Problem, REQUEUE_APPLIED, REQUEUE_WAITING, ResourceName, conditions,
        deployment_conditions,
    },
    tor::TorrcTemplateError,
};

/// How reconciling a kind that serves an `OnionKey` from a Deployment went.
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
            Action::requeue(REQUEUE_APPLIED)
        } else {
            Action::requeue(REQUEUE_WAITING)
        }
    }

    pub(super) fn conditions(
        &self,
        deployment: ResourceName<'_>,
        generation: Option<i64>,
        now: Timestamp,
    ) -> Vec<Condition> {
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
            deployment,
            applied.deployment.as_ref(),
            &problems,
            generation,
            now,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kubernetes::{Reason, condition};

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            applied: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile Deployment \"web\": admission webhook \"policy.example.com\" denied the request.",
                ),
            }),
            torrc: Ok(()),
        };

        // Act
        let actual = state.conditions(
            ResourceName::new("web"),
            Some(1),
            Timestamp::from_second(1).unwrap(),
        );

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "ApplyRejected",
                    "Failed to reconcile Deployment \"web\": admission webhook \"policy.example.com\" denied the request."
                ),
                condition(
                    "Stalled",
                    "True",
                    "ApplyRejected",
                    "Failed to reconcile Deployment \"web\": admission webhook \"policy.example.com\" denied the request."
                ),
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
                    "OnionKey \"web-key\" was not found.",
                )),
            }),
            torrc: Err(TorrcTemplateError::PlaceholderNotFound),
        };

        // Act
        let actual = state.conditions(
            ResourceName::new("web"),
            Some(1),
            Timestamp::from_second(1).unwrap(),
        );

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "TorrcTemplateInvalid",
                    "The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey \"web-key\" was not found."
                ),
                condition(
                    "Stalled",
                    "True",
                    "TorrcTemplateInvalid",
                    "The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey \"web-key\" was not found."
                ),
            ]
        );
    }
}
