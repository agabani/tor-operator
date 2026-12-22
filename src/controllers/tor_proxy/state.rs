use k8s_openapi::{
    api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp,
};
use kube::Resource;

use super::crd::TorProxy;
use crate::{
    Result,
    kubernetes::{Failure, Problem, deployment_conditions},
    tor::TorrcTemplateError,
};

pub(super) struct State {
    pub(super) deployment: Result<Option<Deployment>, Failure>,
    pub(super) spec: Result<(), Problem>,
    pub(super) torrc: Result<(), TorrcTemplateError>,
}

impl State {
    pub(super) fn conditions(&self, object: &TorProxy, now: Timestamp) -> Vec<Condition> {
        let mut problems = vec![];

        if let Err(problem) = &self.spec {
            problems.push(problem.clone());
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
    use kube::core::ObjectMeta;

    use super::*;
    use crate::kubernetes::{Reason, condition};

    fn tor_proxy() -> TorProxy {
        TorProxy {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("proxy".into()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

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
            spec: Ok(()),
            torrc: Ok(()),
        };
        let object = tor_proxy();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "ApplyRejected",
                    "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request."
                ),
                condition(
                    "Stalled",
                    "True",
                    "ApplyRejected",
                    "Failed to reconcile Service \"proxy\": admission webhook \"policy.example.com\" denied the request."
                ),
            ]
        );
    }

    #[test]
    fn conditions_no_ports_and_invalid_torrc_returns_ready_false_and_stalled_with_both_problems() {
        // Arrange
        let state = State {
            deployment: Ok(None),
            spec: Err(Problem::new(
                Reason::NoPortsConfigured,
                "spec.service.ports has no SOCKS or HTTP_TUNNEL port.",
            )),
            torrc: Err(TorrcTemplateError::PlaceholderNotFound),
        };
        let object = tor_proxy();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "NoPortsConfigured",
                    "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Also: The torrc template is invalid: template has no line consisting only of %{generated}."
                ),
                condition(
                    "Stalled",
                    "True",
                    "NoPortsConfigured",
                    "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Also: The torrc template is invalid: template has no line consisting only of %{generated}."
                ),
            ]
        );
    }
}
