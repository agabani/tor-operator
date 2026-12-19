use std::time::Duration;

use k8s_openapi::{
    api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp,
};
use kube::{Resource, runtime::controller::Action};

use super::crd::TorProxy;
use crate::{
    Result,
    kubernetes::{Failure, Problem, Reason, deployment_conditions},
    tor::TorrcTemplateError,
};

pub(super) struct State {
    pub(super) deployment: Result<Option<Deployment>, Failure>,
    pub(super) port: Result<(), PortError>,
    pub(super) torrc: Result<(), TorrcTemplateError>,
}

pub(super) enum PortError {
    NotFound,
}

impl State {
    #[expect(
        clippy::unused_self,
        reason = "same shape as the other controllers' `State::action`, which read the state"
    )]
    pub(super) fn action(&self) -> Action {
        Action::requeue(Duration::from_hours(1))
    }

    pub(super) fn conditions(&self, object: &TorProxy, now: Timestamp) -> Vec<Condition> {
        let mut problems = vec![];

        if let Err(PortError::NotFound) = self.port {
            problems.push(Problem::new(
                Reason::NoPortsConfigured,
                "spec.service.ports has no SOCKS or HTTP_TUNNEL port.",
            ));
        }

        if let Err(error) = &self.torrc {
            problems.push(error.into());
        }

        let deployment = match &self.deployment {
            Ok(deployment) => deployment.as_ref(),
            Err(failure) => {
                problems.push(failure.problem.clone());
                None
            }
        };

        deployment_conditions(
            object.deployment_name(),
            deployment,
            &problems,
            object.meta().generation,
            now,
        )
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
    use kube::core::ObjectMeta;

    use super::*;

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            deployment: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request.",
                ),
            }),
            port: Ok(()),
            torrc: Ok(()),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_no_ports_and_invalid_torrc_returns_ready_false_and_stalled_with_both_problems() {
        // Arrange
        let state = State {
            deployment: Ok(None),
            port: Err(PortError::NotFound),
            torrc: Err(TorrcTemplateError::PlaceholderNotFound),
        };
        let object = TorProxy {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("proxy".into()),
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
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Also: The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Also: The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }
}
