use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
use kube::Resource;

use super::crd::TorIngress;
use crate::{
    Result,
    controllers::{
        onion_balance::{OnionBalance, onion_balance_outcome},
        onion_key::OnionKey,
        onion_service::{OnionService, onion_services_outcome},
    },
    kubernetes::{Failure, Object, Problem, Readiness, conditions},
};

pub(super) struct State {
    pub(super) applied: Result<Applied, Failure>,
    pub(super) spec: Result<(), Problem>,
}

#[expect(
    clippy::struct_field_names,
    reason = "each field is named after the kind it holds"
)]
pub(super) struct Applied {
    pub(super) onion_balance: Option<OnionBalance>,
    pub(super) onion_balance_onion_key: Result<OnionKey, Problem>,
    pub(super) onion_service_onion_keys: Result<(), Problem>,
    pub(super) onion_services: Vec<OnionService>,
}

impl Applied {
    pub(super) fn available_onion_services(&self) -> usize {
        self.onion_services
            .iter()
            .filter(|onion_service| onion_service.readiness() == Readiness::Ready)
            .count()
    }
}

impl State {
    pub(super) fn conditions(&self, object: &TorIngress, now: Timestamp) -> Vec<Condition> {
        let generation = object.meta().generation;

        let applied = match &self.applied {
            Ok(applied) => applied,
            Err(failure) => {
                return conditions(std::slice::from_ref(&failure.problem), "", generation, now);
            }
        };

        if let Err(problem) = &self.spec {
            let current = onion_services_outcome(&applied.onion_services).unwrap_or_default();
            return conditions(std::slice::from_ref(problem), &current, generation, now);
        }

        let mut problems = vec![];

        if let Err(problem) = &applied.onion_balance_onion_key {
            problems.push(problem.clone());
        }

        if let Err(problem) = &applied.onion_service_onion_keys {
            problems.push(problem.clone());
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
    use kube::core::ObjectMeta;

    use super::*;
    use crate::{
        controllers::{
            onion_balance::{OnionBalanceStatus, too_many_onion_services},
            onion_service::OnionServiceStatus,
        },
        kubernetes::{Reason, condition},
    };

    fn onion_balance(name: &str, conditions: Vec<Condition>) -> OnionBalance {
        OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some(name.into()),
                ..Default::default()
            },
            status: Some(OnionBalanceStatus {
                conditions,
                observed_generation: Some(1),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn onion_service(name: &str, conditions: Vec<Condition>) -> OnionService {
        OnionService {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some(name.into()),
                ..Default::default()
            },
            status: Some(OnionServiceStatus {
                conditions,
                observed_generation: Some(1),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn tor_ingress() -> TorIngress {
        TorIngress {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn available_onion_services_returns_the_ready_ones() {
        // Arrange
        let applied = Applied {
            onion_balance: None,
            onion_balance_onion_key: Ok(OnionKey::default()),
            onion_service_onion_keys: Ok(()),
            onion_services: vec![
                onion_service("shop-0", vec![condition("Ready", "True", "Ready", "")]),
                onion_service(
                    "shop-1",
                    vec![condition("Ready", "False", "Unavailable", "")],
                ),
            ],
        };

        // Act
        let actual = applied.available_onion_services();

        // Assert
        assert_eq!(actual, 1);
    }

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
            spec: Ok(()),
        };
        let object = tor_ingress();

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
                    "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop."
                ),
                condition(
                    "Stalled",
                    "True",
                    "ApplyRejected",
                    "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop."
                ),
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
                onion_service_onion_keys: Ok(()),
                onion_services: vec![onion_service(
                    "shop-0",
                    vec![condition(
                        "Ready",
                        "True",
                        "Ready",
                        "Deployment \"shop-0\" has 1/1 available replicas.",
                    )],
                )],
            }),
            spec: Ok(()),
        };
        let object = tor_ingress();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "Unknown",
                    "OnionBalancePending",
                    "OnionBalance \"shop\" is being created. 1 OnionService: 1 Ready."
                ),
                condition(
                    "Reconciling",
                    "True",
                    "OnionBalancePending",
                    "OnionBalance \"shop\" is being created. 1 OnionService: 1 Ready."
                ),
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
                    Reason::OnionKeyPending,
                    "Waiting for OnionKey \"shop-0\" to be generated.",
                )),
                onion_services: vec![],
            }),
            spec: Ok(()),
        };
        let object = tor_ingress();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "OnionKeyNotFound",
                    "OnionKey \"shop-key\" was not found. Also: Waiting for OnionKey \"shop-0\" to be generated. OnionBalance \"shop\" is being created. 0 OnionServices: 0 Ready."
                ),
                condition(
                    "Reconciling",
                    "True",
                    "OnionKeyNotFound",
                    "OnionKey \"shop-key\" was not found. Also: Waiting for OnionKey \"shop-0\" to be generated. OnionBalance \"shop\" is being created. 0 OnionServices: 0 Ready."
                ),
            ]
        );
    }

    #[test]
    fn conditions_onion_keys_pending_with_ready_onion_services_returns_their_count() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: Some(onion_balance(
                    "shop",
                    vec![condition(
                        "Ready",
                        "True",
                        "Ready",
                        "Deployment \"shop\" has 1/1 available replicas.",
                    )],
                )),
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Err(Problem::new(
                    Reason::OnionKeyPending,
                    "Waiting for OnionKey \"shop-1\" to be generated.",
                )),
                onion_services: vec![onion_service(
                    "shop-0",
                    vec![condition(
                        "Ready",
                        "True",
                        "Ready",
                        "Deployment \"shop-0\" has 1/1 available replicas.",
                    )],
                )],
            }),
            spec: Ok(()),
        };
        let object = tor_ingress();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "Unknown",
                    "OnionKeyPending",
                    "Waiting for OnionKey \"shop-1\" to be generated. 1 OnionService: 1 Ready."
                ),
                condition(
                    "Reconciling",
                    "True",
                    "OnionKeyPending",
                    "Waiting for OnionKey \"shop-1\" to be generated. 1 OnionService: 1 Ready."
                ),
            ]
        );
    }

    #[test]
    fn conditions_ready_onion_balance_and_onion_services_returns_ready_true() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: Some(onion_balance(
                    "shop",
                    vec![condition(
                        "Ready",
                        "True",
                        "Ready",
                        "Deployment \"shop\" has 1/1 available replicas.",
                    )],
                )),
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(()),
                onion_services: vec![onion_service(
                    "shop-0",
                    vec![condition(
                        "Ready",
                        "True",
                        "Ready",
                        "Deployment \"shop-0\" has 1/1 available replicas.",
                    )],
                )],
            }),
            spec: Ok(()),
        };
        let object = tor_ingress();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![condition(
                "Ready",
                "True",
                "Ready",
                "1 OnionService: 1 Ready."
            ),]
        );
    }

    #[test]
    fn conditions_stalled_onion_service_returns_ready_false_with_onion_services_stalled() {
        // Arrange
        let message = "Deployment \"shop-0\" is rejected.";
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(()),
                onion_services: vec![onion_service(
                    "shop-0",
                    vec![
                        condition("Ready", "False", "ApplyRejected", message),
                        condition("Stalled", "True", "ApplyRejected", message),
                    ],
                )],
            }),
            spec: Ok(()),
        };

        let object = tor_ingress();

        // Act
        let conditions = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        let actual = conditions
            .iter()
            .find(|condition| condition.type_ == "Ready")
            .map(|condition| (condition.status.as_str(), condition.reason.as_str()));
        assert_eq!(actual, Some(("False", "OnionServicesStalled")));
    }

    #[test]
    fn conditions_too_many_onion_services_returns_stalled_with_their_count() {
        // Arrange
        let state = State {
            applied: Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key: Ok(OnionKey::default()),
                onion_service_onion_keys: Ok(()),
                onion_services: vec![onion_service(
                    "shop-0",
                    vec![condition(
                        "Ready",
                        "True",
                        "Ready",
                        "Deployment \"shop-0\" has 1/1 available replicas.",
                    )],
                )],
            }),
            spec: Err(too_many_onion_services("spec.onionService.replicas")),
        };
        let object = tor_ingress();

        // Act
        let actual = state.conditions(&object, Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "TooManyOnionServices",
                    "spec.onionService.replicas asks for more than 10 OnionServices, and tor clients reject an address with more. 1 OnionService: 1 Ready."
                ),
                condition(
                    "Stalled",
                    "True",
                    "TooManyOnionServices",
                    "spec.onionService.replicas asks for more than 10 OnionServices, and tor clients reject an address with more. 1 OnionService: 1 Ready."
                ),
            ]
        );
    }
}
