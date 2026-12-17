use kube::Resource;

use super::crd::OnionBalance;
use crate::{
    Result,
    kubernetes::{Problem, Readiness, Reason, ResourceName, readiness},
};

/// What an owned `OnionBalance` means for the resource that owns it: the
/// `OnionBalance` when it is ready, otherwise the problem.
pub(crate) fn onion_balance_outcome(
    name: &ResourceName,
    onion_balance: Option<OnionBalance>,
) -> Result<OnionBalance, Problem> {
    let Some(onion_balance) = onion_balance else {
        return Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" is being created."),
        ));
    };

    let status = onion_balance.status.as_ref();

    match readiness(
        onion_balance.meta().generation,
        status.and_then(|status| status.observed_generation),
        status.map_or(&[], |status| &status.conditions),
    ) {
        Readiness::NotObserved => Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" has not observed the latest change yet."),
        )),
        Readiness::NotReady(message) => Err(Problem::new(
            Reason::OnionBalanceNotReady,
            format!("OnionBalance \"{name}\" is not ready: {message}"),
        )),
        Readiness::Progressing(message) => Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" is progressing: {message}"),
        )),
        Readiness::Ready => Ok(onion_balance),
        Readiness::Stalled(message) => Err(Problem::new(
            Reason::OnionBalanceStalled,
            format!("OnionBalance \"{name}\" is stalled: {message}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    use super::*;
    use crate::controllers::onion_balance::{OnionBalanceSpec, OnionBalanceStatus};
    use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
    use kube::core::ObjectMeta;

    #[test]
    fn onion_balance_outcome_missing_returns_onion_balance_pending() {
        // Arrange

        // Act
        let actual = onion_balance_outcome(&ResourceName::from("shop".to_string()), None);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" is being created."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_without_status_returns_onion_balance_pending() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: None,
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" has not observed the latest change yet."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_stalled_returns_onion_balance_stalled() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(1),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                    observed_generation: Some(1),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalanceStalled,
                "OnionBalance \"shop\" is stalled: The torrc template is invalid: template has no line consisting only of %{generated}."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_not_ready_returns_onion_balance_not_ready() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"shop\" has 0/1 available replicas.".into(),
                    observed_generation: Some(1),
                    reason: "Unavailable".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalanceNotReady,
                "OnionBalance \"shop\" is not ready: Deployment \"shop\" has 0/1 available replicas."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_ready_unknown_returns_onion_balance_pending() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            spec: OnionBalanceSpec::default(),
            status: Some(OnionBalanceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"shop\" is rolling out: 0/1 replicas updated.".into(),
                    observed_generation: Some(1),
                    reason: "RolloutInProgress".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        };

        // Act
        let actual =
            onion_balance_outcome(&ResourceName::from("shop".to_string()), Some(onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" is progressing: Deployment \"shop\" is rolling out: 0/1 replicas updated."
            ))
        );
    }

    #[test]
    fn onion_balance_outcome_ready_returns_the_onion_balance() {
        // Arrange
        let onion_balance = OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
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
        };

        // Act
        let actual = onion_balance_outcome(
            &ResourceName::from("shop".to_string()),
            Some(onion_balance.clone()),
        );

        // Assert
        assert_eq!(actual, Ok(onion_balance));
    }
}
