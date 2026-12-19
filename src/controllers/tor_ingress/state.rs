use std::{collections::HashMap, time::Duration};

use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
use kube::{Resource, runtime::controller::Action};

use super::crd::TorIngress;
use crate::{
    Result,
    controllers::{
        onion_balance::{OnionBalance, onion_balance_outcome},
        onion_key::OnionKey,
        onion_service::{OnionService, onion_services_outcome},
    },
    kubernetes::{Failure, Problem, Readiness, conditions, readiness},
};

pub(super) struct State {
    pub(super) applied: Result<Applied, Failure>,
}

#[expect(
    clippy::struct_field_names,
    reason = "each field is named after the kind it holds"
)]
pub(super) struct Applied {
    pub(super) onion_balance: Option<OnionBalance>,
    pub(super) onion_balance_onion_key: Result<OnionKey, Problem>,
    pub(super) onion_service_onion_keys: Result<HashMap<i32, OnionKey>, Problem>,
    pub(super) onion_services: Vec<OnionService>,
}

impl Applied {
    pub(super) fn available_onion_services(&self) -> usize {
        self.onion_services
            .iter()
            .filter(|onion_service| {
                let status = onion_service.status.as_ref();

                readiness(
                    onion_service.meta().generation,
                    status.and_then(|status| status.observed_generation),
                    status.map_or(&[], |status| &status.conditions),
                ) == Readiness::Ready
            })
            .count()
    }
}

impl State {
    pub(super) fn action(&self) -> Action {
        if self.applied.as_ref().is_ok_and(|applied| {
            applied.onion_balance_onion_key.is_ok() && applied.onion_service_onion_keys.is_ok()
        }) {
            Action::requeue(Duration::from_hours(1))
        } else {
            Action::requeue(Duration::from_secs(5))
        }
    }

    pub(super) fn conditions(&self, object: &TorIngress, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;

        let applied = match &self.applied {
            Ok(applied) => applied,
            Err(failure) => {
                return conditions(std::slice::from_ref(&failure.problem), "", generation, now);
            }
        };

        let mut problems = vec![];

        if let Err(problem) = &applied.onion_balance_onion_key {
            problems.push(problem.clone());
        }

        if let Err(problem) = &applied.onion_service_onion_keys {
            problems.push(problem.clone());
        }

        if !problems.is_empty() {
            let current = match applied.available_onion_services() {
                0 => String::new(),
                1 => "1 OnionService is still serving the previous configuration.".into(),
                serving => {
                    format!("{serving} OnionServices are still serving the previous configuration.")
                }
            };
            return conditions(&problems, &current, generation, now);
        }

        if let Err(problem) =
            onion_balance_outcome(object.onion_balance_name(), applied.onion_balance.as_ref())
        {
            problems.push(problem);
        }

        match onion_services_outcome(&applied.onion_services) {
            Ok(message) => conditions(&problems, &message, generation, now),
            Err(problem) => {
                problems.push(problem);
                conditions(&problems, "", generation, now)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        apimachinery::pkg::apis::meta::v1::{Condition, Time},
        jiff::Timestamp,
    };
    use kube::core::ObjectMeta;

    use super::*;
    use crate::{
        controllers::{
            onion_balance::{OnionBalanceSpec, OnionBalanceStatus},
            onion_service::{OnionServiceSpec, OnionServiceStatus},
        },
        kubernetes::Reason,
    };

    #[test]
    fn conditions_failure_returns_only_the_failure() {
        // Arrange
        let state = State {
            applied: Err(Failure {
                error: crate::Error::MissingObjectKey("uid"),
                problem: Problem::new(
                    Reason::ApplyRejected,
                    "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.",
                ),
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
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
                    message: "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.".into(),
                    observed_generation: Some(3),
                    reason: "ApplyRejected".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_key_not_found_and_onion_keys_pending_returns_ready_false_with_both_problems()
     {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Err(Problem::new(
                    Reason::OnionKeyNotFound,
                    "OnionKey \"shop-key\" was not found.",
                )),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionServicesPending,
                    "Waiting for OnionKey \"shop-0\" to be generated.",
                )),
                onion_services: vec![],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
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
                    message: "OnionKey \"shop-key\" was not found. Also: Waiting for OnionKey \"shop-0\" to be generated.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyNotFound".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionKey \"shop-key\" was not found. Also: Waiting for OnionKey \"shop-0\" to be generated.".into(),
                    observed_generation: Some(3),
                    reason: "OnionKeyNotFound".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_balance_pending_with_ready_onion_services_returns_ready_unknown_with_both()
    {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(HashMap::new()),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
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
                    message: "OnionBalance \"shop\" is being created. 1 OnionService: 1 Ready."
                        .into(),
                    observed_generation: Some(3),
                    reason: "OnionBalancePending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "OnionBalance \"shop\" is being created. 1 OnionService: 1 Ready."
                        .into(),
                    observed_generation: Some(3),
                    reason: "OnionBalancePending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_keys_pending_with_one_ready_onion_service_returns_the_still_serving_sentence_in_the_singular()
     {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionServicesPending,
                    "Waiting for OnionKey \"shop-2\" to be generated.",
                )),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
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
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 1 OnionService is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 1 OnionService is still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_onion_keys_pending_with_ready_onion_services_returns_the_still_serving_sentence()
    {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionServicesPending,
                    "Waiting for OnionKey \"shop-2\" to be generated.",
                )),
                onion_services: vec![
                    OnionService {
                        metadata: ObjectMeta {
                            generation: Some(1),
                            name: Some("shop-0".into()),
                            ..Default::default()
                        },
                        spec: OnionServiceSpec::default(),
                        status: Some(OnionServiceStatus {
                            conditions: vec![Condition {
                                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                                message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                                observed_generation: Some(1),
                                reason: "Ready".into(),
                                status: "True".into(),
                                type_: "Ready".into(),
                            }],
                            observed_generation: Some(1),
                            ..Default::default()
                        }),
                    },
                    OnionService {
                        metadata: ObjectMeta {
                            generation: Some(1),
                            name: Some("shop-1".into()),
                            ..Default::default()
                        },
                        spec: OnionServiceSpec::default(),
                        status: Some(OnionServiceStatus {
                            conditions: vec![Condition {
                                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                                message: "Deployment \"shop-1\" has 1/1 available replicas.".into(),
                                observed_generation: Some(1),
                                reason: "Ready".into(),
                                status: "True".into(),
                                type_: "Ready".into(),
                            }],
                            observed_generation: Some(1),
                            ..Default::default()
                        }),
                    },
                ],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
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
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 2 OnionServices are still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Waiting for OnionKey \"shop-2\" to be generated. 2 OnionServices are still serving the previous configuration.".into(),
                    observed_generation: Some(3),
                    reason: "OnionServicesPending".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_ready_onion_balance_and_onion_services_returns_ready_true() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: Some(OnionBalance {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop".into()),
                        ..Default::default()
                    },
                    spec: OnionBalanceSpec::default(),
                    status: Some(OnionBalanceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }),
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(HashMap::new()),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![Condition {
                            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                            message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                            observed_generation: Some(1),
                            reason: "Ready".into(),
                            status: "True".into(),
                            type_: "Ready".into(),
                        }],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };
        let object = TorIngress {
            metadata: ObjectMeta {
                generation: Some(3),
                name: Some("shop".into()),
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
                message: "1 OnionService: 1 Ready.".into(),
                observed_generation: Some(3),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            },]
        );
    }

    #[test]
    fn conditions_stalled_onion_service_returns_ready_false_with_onion_services_stalled() {
        // Arrange
        let condition = |type_: &str, status: &str| Condition {
            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
            message: "Deployment \"shop-0\" is rejected.".into(),
            observed_generation: Some(1),
            reason: "ApplyRejected".into(),
            status: status.into(),
            type_: type_.into(),
        };
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(HashMap::new()),
                onion_services: vec![OnionService {
                    metadata: ObjectMeta {
                        generation: Some(1),
                        name: Some("shop-0".into()),
                        ..Default::default()
                    },
                    spec: OnionServiceSpec::default(),
                    status: Some(OnionServiceStatus {
                        conditions: vec![condition("Ready", "False"), condition("Stalled", "True")],
                        observed_generation: Some(1),
                        ..Default::default()
                    }),
                }],
            }),
        };

        let object = TorIngress {
            metadata: ObjectMeta {
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let conditions = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        let actual = conditions
            .iter()
            .find(|condition| condition.type_ == "Ready")
            .map(|condition| (condition.status.as_str(), condition.reason.as_str()));
        assert_eq!(actual, Some(("False", "OnionServicesStalled")));
    }
}
