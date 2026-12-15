use k8s_openapi::api::apps::v1::Deployment;

use super::{Problem, Reason, ResourceName, sanitize::sanitize};

const DEFAULT_PROGRESS_DEADLINE_SECONDS: i32 = 600;
const NEW_RS_AVAILABLE_REASON: &str = "NewReplicaSetAvailable";
const TIMED_OUT_REASON: &str = "ProgressDeadlineExceeded";

/// Returns the `Ready` message, or the problem, for a workload's Deployment.
///
/// The rules are evaluated in order and the first match wins.
pub fn deployment_outcome(
    name: &ResourceName,
    deployment: Option<&Deployment>,
) -> Result<String, Problem> {
    let Some(deployment) = deployment else {
        return Err(Problem::new(
            Reason::RolloutInProgress,
            format!("Deployment \"{name}\" is being created."),
        ));
    };

    let spec = deployment.spec.as_ref();
    let status = deployment.status.as_ref();

    let condition = |type_: &str| {
        status
            .and_then(|status| status.conditions.as_ref())
            .and_then(|conditions| conditions.iter().find(|condition| condition.type_ == type_))
    };

    let progressing = condition("Progressing");

    let cannot_roll_out = progressing.filter(|condition| {
        condition.status == "False" && condition.reason.as_deref() != Some(TIMED_OUT_REASON)
    });

    if let Some(cannot_roll_out) = cannot_roll_out {
        let message = match &cannot_roll_out.message {
            Some(message) => format!(
                "Deployment \"{name}\" cannot roll out: {}.",
                sanitize(message).trim_end_matches('.')
            ),
            None => format!("Deployment \"{name}\" cannot roll out."),
        };

        return Err(Problem::new(Reason::ReplicaFailure, message));
    }

    let generation = deployment.metadata.generation.unwrap_or(0);
    let observed_generation = status
        .and_then(|status| status.observed_generation)
        .unwrap_or(0);

    if observed_generation < generation {
        return Err(Problem::new(
            Reason::RolloutInProgress,
            format!("Deployment \"{name}\" has not observed the latest change yet."),
        ));
    }

    let desired = spec.and_then(|spec| spec.replicas).unwrap_or(1);
    let available = status
        .and_then(|status| status.available_replicas)
        .unwrap_or(0);

    let deadline_exceeded = progressing.is_some_and(|condition| {
        condition.status == "False" && condition.reason.as_deref() == Some(TIMED_OUT_REASON)
    });

    if deadline_exceeded {
        let deadline = spec
            .and_then(|spec| spec.progress_deadline_seconds)
            .unwrap_or(DEFAULT_PROGRESS_DEADLINE_SECONDS);

        return Err(Problem::new(
            Reason::ProgressDeadlineExceeded,
            format!(
                "Deployment \"{name}\" did not finish rolling out within {deadline}s: {available}/{desired} replicas available."
            ),
        ));
    }

    let replica_failure =
        condition("ReplicaFailure").filter(|condition| condition.status == "True");

    if let Some(replica_failure) = replica_failure {
        let message = match &replica_failure.message {
            Some(message) => format!(
                "Deployment \"{name}\" cannot create pods: {}.",
                sanitize(message).trim_end_matches('.')
            ),
            None => format!("Deployment \"{name}\" cannot create pods."),
        };

        return Err(Problem::new(Reason::ReplicaFailure, message));
    }

    let replicas = status.and_then(|status| status.replicas).unwrap_or(0);
    let updated = status
        .and_then(|status| status.updated_replicas)
        .unwrap_or(0);

    let complete = updated == desired && replicas == desired && available == desired;
    let rolled_out = complete
        || progressing
            .is_some_and(|condition| condition.reason.as_deref() == Some(NEW_RS_AVAILABLE_REASON));

    if !rolled_out {
        return Err(Problem::new(
            Reason::RolloutInProgress,
            format!(
                "Deployment \"{name}\": {updated}/{desired} replicas updated, {available} available."
            ),
        ));
    }

    if desired > 0 && available == 0 {
        return Err(Problem::new(
            Reason::Unavailable,
            format!("Deployment \"{name}\" has {available}/{desired} available replicas."),
        ));
    }

    if available < desired {
        return Err(Problem::new(
            Reason::WaitingForReplicas,
            format!("Deployment \"{name}\" has {available}/{desired} available replicas."),
        ));
    }

    Ok(format!(
        "Deployment \"{name}\" has {available}/{desired} available replicas."
    ))
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::apps::v1::{DeploymentCondition, DeploymentSpec, DeploymentStatus},
        apimachinery::pkg::apis::meta::v1::ObjectMeta,
    };

    use super::*;

    #[test]
    fn deployment_outcome_missing_returns_rollout_in_progress() {
        // Arrange
        let deployment = None;

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), deployment);

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" is being created.".into(),
                reason: Reason::RolloutInProgress,
            })
        );
    }

    #[test]
    fn deployment_outcome_without_status_returns_rollout_in_progress() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(1),
                ..Default::default()
            }),
            status: None,
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" has not observed the latest change yet.".into(),
                reason: Reason::RolloutInProgress,
            })
        );
    }

    #[test]
    fn deployment_outcome_unobserved_generation_with_progress_deadline_exceeded_returns_rollout_in_progress()
     {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(2),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(1),
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                conditions: Some(vec![DeploymentCondition {
                    message: Some("ReplicaSet \"web-5d8f7c\" has timed out progressing.".into()),
                    reason: Some("ProgressDeadlineExceeded".into()),
                    status: "False".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" has not observed the latest change yet.".into(),
                reason: Reason::RolloutInProgress,
            })
        );
    }

    #[test]
    fn deployment_outcome_progress_deadline_exceeded_with_replica_failure_returns_progress_deadline_exceeded()
     {
        // Arrange
        let deployment = Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    progress_deadline_seconds: Some(10),
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    conditions: Some(vec![
                        DeploymentCondition {
                            message: Some("ReplicaSet \"web-5d8f7c\" has timed out progressing.".into()),
                            reason: Some("ProgressDeadlineExceeded".into()),
                            status: "False".into(),
                            type_: "Progressing".into(),
                            ..Default::default()
                        },
                        DeploymentCondition {
                            message: Some("pods \"web-5d8f7c-x2v9q\" is forbidden: exceeded quota: no-pods, requested: pods=1, used: pods=0, limited: pods=0".into()),
                            reason: Some("FailedCreate".into()),
                            status: "True".into(),
                            type_: "ReplicaFailure".into(),
                            ..Default::default()
                        },
                    ]),
                    observed_generation: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
            message: "Deployment \"web\" did not finish rolling out within 10s: 0/1 replicas available.".into(),
            reason: Reason::ProgressDeadlineExceeded,
        })
        );
    }

    #[test]
    fn deployment_outcome_progress_deadline_exceeded_without_deadline_returns_the_default_deadline()
    {
        // Arrange
        let deployment = Deployment {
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
                    message: Some("ReplicaSet \"web-5d8f7c\" has timed out progressing.".into()),
                    reason: Some("ProgressDeadlineExceeded".into()),
                    status: "False".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
            message: "Deployment \"web\" did not finish rolling out within 600s: 0/1 replicas available.".into(),
            reason: Reason::ProgressDeadlineExceeded,
        })
        );
    }

    #[test]
    fn deployment_outcome_replica_failure_with_no_replicas_available_returns_replica_failure() {
        // Arrange
        let deployment = Deployment {
                metadata: ObjectMeta {
                    generation: Some(1),
                    ..Default::default()
                },
                spec: Some(DeploymentSpec {
                    replicas: Some(1),
                    ..Default::default()
                }),
                status: Some(DeploymentStatus {
                    conditions: Some(vec![
                        DeploymentCondition {
                            message: Some("ReplicaSet \"web-5d8f7c\" has successfully progressed.".into()),
                            reason: Some("NewReplicaSetAvailable".into()),
                            status: "True".into(),
                            type_: "Progressing".into(),
                            ..Default::default()
                        },
                        DeploymentCondition {
                            message: Some("pods \"web-5d8f7c-x2v9q\" is forbidden: exceeded quota: no-pods, requested: pods=1, used: pods=0, limited: pods=0".into()),
                            reason: Some("FailedCreate".into()),
                            status: "True".into(),
                            type_: "ReplicaFailure".into(),
                            ..Default::default()
                        },
                    ]),
                    observed_generation: Some(1),
                    updated_replicas: Some(1),
                    ..Default::default()
                }),
            };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
            message: "Deployment \"web\" cannot create pods: pods \"web-5d8f7c-x2v9q\" is forbidden: exceeded quota: no-pods, requested: pods=1, used: pods=0, limited: pods=0.".into(),
            reason: Reason::ReplicaFailure,
        })
        );
    }

    #[test]
    fn deployment_outcome_replica_failure_without_message_returns_replica_failure() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(1),
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                conditions: Some(vec![
                    DeploymentCondition {
                        message: Some("Created new replica set \"web-5d8f7c\"".into()),
                        reason: Some("NewReplicaSetCreated".into()),
                        status: "True".into(),
                        type_: "Progressing".into(),
                        ..Default::default()
                    },
                    DeploymentCondition {
                        message: None,
                        reason: Some("FailedCreate".into()),
                        status: "True".into(),
                        type_: "ReplicaFailure".into(),
                        ..Default::default()
                    },
                ]),
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" cannot create pods.".into(),
                reason: Reason::ReplicaFailure,
            })
        );
    }

    #[test]
    fn deployment_outcome_rollout_not_complete_returns_rollout_in_progress() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(2),
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                available_replicas: Some(2),
                conditions: Some(vec![DeploymentCondition {
                    message: Some("Created new replica set \"web-5d8f7c\"".into()),
                    reason: Some("NewReplicaSetCreated".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\": 1/2 replicas updated, 2 available.".into(),
                reason: Reason::RolloutInProgress,
            })
        );
    }

    #[test]
    fn deployment_outcome_without_progressing_condition_returns_rollout_in_progress() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(1),
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                observed_generation: Some(1),
                replicas: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\": 1/1 replicas updated, 0 available.".into(),
                reason: Reason::RolloutInProgress,
            })
        );
    }

    #[test]
    fn deployment_outcome_complete_without_progressing_condition_returns_the_ready_message() {
        // Arrange
        let deployment = Deployment {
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
                observed_generation: Some(1),
                replicas: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Ok("Deployment \"web\" has 1/1 available replicas.".into())
        );
    }

    #[test]
    fn deployment_outcome_cannot_roll_out_returns_replica_failure() {
        // Arrange
        let deployment = Deployment {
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
                    message: Some("Failed to create new replica set \"web-5d8f7c\": replicasets.apps \"web-5d8f7c\" is forbidden: exceeded quota: no-replicasets".into()),
                    reason: Some("ReplicaSetCreateError".into()),
                    status: "False".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" cannot roll out: Failed to create new replica set \"web-5d8f7c\": replicasets.apps \"web-5d8f7c\" is forbidden: exceeded quota: no-replicasets.".into(),
                reason: Reason::ReplicaFailure,
            })
        );
    }

    #[test]
    fn deployment_outcome_cannot_roll_out_without_message_returns_replica_failure() {
        // Arrange
        let deployment = Deployment {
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
                    reason: Some("ReplicaSetCreateError".into()),
                    status: "False".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" cannot roll out.".into(),
                reason: Reason::ReplicaFailure,
            })
        );
    }

    #[test]
    fn deployment_outcome_no_replicas_available_returns_unavailable() {
        // Arrange
        let deployment = Deployment {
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
                    message: Some("ReplicaSet \"web-5d8f7c\" has successfully progressed.".into()),
                    reason: Some("NewReplicaSetAvailable".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" has 0/1 available replicas.".into(),
                reason: Reason::Unavailable,
            })
        );
    }

    #[test]
    fn deployment_outcome_some_replicas_available_returns_waiting_for_replicas() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(4),
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                available_replicas: Some(3),
                conditions: Some(vec![DeploymentCondition {
                    message: Some("ReplicaSet \"web-5d8f7c\" has successfully progressed.".into()),
                    reason: Some("NewReplicaSetAvailable".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(4),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\" has 3/4 available replicas.".into(),
                reason: Reason::WaitingForReplicas,
            })
        );
    }

    #[test]
    fn deployment_outcome_all_replicas_available_returns_the_ready_message() {
        // Arrange
        let deployment = Deployment {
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
                    message: Some("ReplicaSet \"web-5d8f7c\" has successfully progressed.".into()),
                    reason: Some("NewReplicaSetAvailable".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Ok("Deployment \"web\" has 1/1 available replicas.".into())
        );
    }

    #[test]
    fn deployment_outcome_without_replicas_returns_one_desired_replica() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                available_replicas: Some(1),
                conditions: Some(vec![DeploymentCondition {
                    message: Some("ReplicaSet \"web-5d8f7c\" has successfully progressed.".into()),
                    reason: Some("NewReplicaSetAvailable".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Ok("Deployment \"web\" has 1/1 available replicas.".into())
        );
    }

    #[test]
    fn deployment_outcome_zero_replicas_returns_the_ready_message() {
        // Arrange
        let deployment = Deployment {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: Some(DeploymentSpec {
                replicas: Some(0),
                ..Default::default()
            }),
            status: Some(DeploymentStatus {
                conditions: Some(vec![DeploymentCondition {
                    message: Some("ReplicaSet \"web-5d8f7c\" has successfully progressed.".into()),
                    reason: Some("NewReplicaSetAvailable".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Ok("Deployment \"web\" has 0/0 available replicas.".into())
        );
    }

    #[test]
    fn deployment_outcome_unknown_progressing_reason_mid_rollout_returns_rollout_in_progress() {
        // Arrange
        let deployment = Deployment {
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
                    reason: Some("SomeFutureReason".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                replicas: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Err(Problem {
                message: "Deployment \"web\": 1/1 replicas updated, 0 available.".into(),
                reason: Reason::RolloutInProgress,
            })
        );
    }

    #[test]
    fn deployment_outcome_unknown_progressing_reason_when_complete_returns_the_ready_message() {
        // Arrange
        let deployment = Deployment {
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
                    reason: Some("SomeFutureReason".into()),
                    status: "True".into(),
                    type_: "Progressing".into(),
                    ..Default::default()
                }]),
                observed_generation: Some(1),
                replicas: Some(1),
                updated_replicas: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual = deployment_outcome(&ResourceName::from("web".to_string()), Some(&deployment));

        // Assert
        assert_eq!(
            actual,
            Ok("Deployment \"web\" has 1/1 available replicas.".into())
        );
    }
}
