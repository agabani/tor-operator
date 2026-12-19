use std::time::Duration;

use k8s_openapi::{
    api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp,
};
use kube::{Resource, runtime::controller::Action};

use super::crd::TorProxy;
use crate::{
    Result,
    kubernetes::{Failure, Problem, Reason, conditions, deployment_outcome},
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
            problems.push(Problem::new(
                Reason::TorrcTemplateInvalid,
                format!("The torrc template is invalid: {error}."),
            ));
        }

        let deployment = match &self.deployment {
            Ok(deployment) => deployment.as_ref(),
            Err(failure) => {
                problems.push(failure.problem.clone());
                None
            }
        };

        let deployment_name = object.deployment_name();
        let generation = object.meta().generation;

        if !problems.is_empty() {
            let serving = deployment
                .and_then(|deployment| deployment.status.as_ref())
                .and_then(|status| status.available_replicas)
                .is_some_and(|available| available > 0);
            let current = if serving {
                format!(
                    "Deployment \"{deployment_name}\" is still serving the previous configuration."
                )
            } else {
                String::new()
            };
            return conditions(&problems, &current, generation, now);
        }

        match deployment_outcome(deployment_name, deployment) {
            Ok(ready_message) => conditions(&[], &ready_message, generation, now),
            Err(problem) => conditions(&[problem], "", generation, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::apps::v1::{DeploymentCondition, DeploymentStatus},
        apimachinery::pkg::apis::meta::v1::Time,
    };

    use super::*;
    use k8s_openapi::api::apps::v1::DeploymentSpec;
    use kube::core::ObjectMeta;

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

    #[test]
    fn conditions_no_ports_with_unavailable_deployment_returns_only_the_spec_problem() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    conditions: Some(vec![DeploymentCondition {
                        reason: Some("NewReplicaSetAvailable".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    }]),
                    observed_generation: Some(1),
                    replicas: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            })),
            port: Err(PortError::NotFound),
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
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_no_ports_with_available_deployment_returns_the_still_serving_sentence() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                status: Some(DeploymentStatus {
                    available_replicas: Some(1),
                    ..Default::default()
                }),
                ..Default::default()
            })),
            port: Err(PortError::NotFound),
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
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Deployment \"proxy\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "spec.service.ports has no SOCKS or HTTP_TUNNEL port. Deployment \"proxy\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "NoPortsConfigured".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_unavailable_deployment_returns_ready_false_and_reconciling() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    conditions: Some(vec![DeploymentCondition {
                        reason: Some("NewReplicaSetAvailable".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    }]),
                    observed_generation: Some(1),
                    replicas: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            })),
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
                    message: "Deployment \"proxy\" has 0/1 available replicas.".into(),
                    observed_generation: Some(3),
                    reason: "Unavailable".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"proxy\" has 0/1 available replicas.".into(),
                    observed_generation: Some(3),
                    reason: "Unavailable".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_available_deployment_returns_ready_true_with_its_message() {
        // Arrange
        let state = State {
            deployment: Ok(Some(Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    available_replicas: Some(1),
                    conditions: Some(vec![DeploymentCondition {
                        reason: Some("NewReplicaSetAvailable".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    }]),
                    observed_generation: Some(1),
                    replicas: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            })),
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
            vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Deployment \"proxy\" has 1/1 available replicas.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            },]
        );
    }
}
