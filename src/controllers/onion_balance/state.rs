use std::time::Duration;

use k8s_openapi::{
    api::apps::v1::Deployment, apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp,
};
use kube::{Resource, runtime::controller::Action};

use super::crd::OnionBalance;
use crate::{
    Result,
    controllers::onion_key::OnionKey,
    kubernetes::{Failure, Problem, Reason, conditions, deployment_outcome},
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
            problems.push(Problem::new(
                Reason::TorrcTemplateInvalid,
                format!("The torrc template is invalid: {error}."),
            ));
        }

        let deployment_name = object.deployment_name();

        if !problems.is_empty() {
            let serving = applied
                .deployment
                .as_ref()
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

        match deployment_outcome(&deployment_name, applied.deployment.as_ref()) {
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
    use crate::controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret};
    use k8s_openapi::api::apps::v1::DeploymentSpec;
    use kube::core::ObjectMeta;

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

    #[test]
    fn conditions_onion_key_pending_with_available_deployment_returns_the_still_serving_sentence() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                deployment: Some(Deployment {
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
                }),
                onion_key: Err(Problem::new(
                    Reason::OnionKeyPending,
                    "OnionKey \"balance-key\" has not observed the latest change yet.",
                )),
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
                    message: "OnionKey \"balance-key\" has not observed the latest change yet. Deployment \"balance\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyPending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionKey \"balance-key\" has not observed the latest change yet. Deployment \"balance\" is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyPending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_unavailable_deployment_returns_ready_false_and_reconciling() {
        // Arrange
        let onion_key = OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "balance-key".into(),
                },
            },
            status: None,
        };
        let state = State {
            applied: Ok(Applied {
                deployment: Some(Deployment {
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
                }),
                onion_key: Ok(onion_key),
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
                    message: "Deployment \"balance\" has 0/1 available replicas.".into(),
                    observed_generation: Some(3),
                    reason: "Unavailable".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"balance\" has 0/1 available replicas.".into(),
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
        let onion_key = OnionKey {
            metadata: ObjectMeta::default(),
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "balance-key".into(),
                },
            },
            status: None,
        };
        let state = State {
            applied: Ok(Applied {
                deployment: Some(Deployment {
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
                }),
                onion_key: Ok(onion_key),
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
            vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Deployment \"balance\" has 1/1 available replicas.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            },]
        );
    }
}
