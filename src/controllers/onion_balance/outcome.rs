use super::crd::{MAX_ONION_SERVICES, OnionBalance};
use crate::{
    Result,
    kubernetes::{Object, Problem, Readiness, Reason, ResourceName},
};

/// What an owned `OnionBalance` means for the resource that owns it: the
/// `OnionBalance` when it is ready, otherwise the problem.
pub(crate) fn onion_balance_outcome<'a>(
    name: ResourceName<'_>,
    onion_balance: Option<&'a OnionBalance>,
) -> Result<&'a OnionBalance, Problem> {
    let Some(onion_balance) = onion_balance else {
        return Err(Problem::new(
            Reason::OnionBalancePending,
            format!("OnionBalance \"{name}\" is being created."),
        ));
    };
    match onion_balance.readiness() {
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

/// The problem with a spec whose `field` asks for more `OnionServices` than one address can have.
pub(crate) fn too_many_onion_services(field: &str) -> Problem {
    Problem::new(
        Reason::TooManyOnionServices,
        format!(
            "{field} asks for more than {MAX_ONION_SERVICES} OnionServices, and tor clients reject an address with more."
        ),
    )
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
    use kube::core::ObjectMeta;

    use super::*;
    use crate::{controllers::onion_balance::OnionBalanceStatus, kubernetes::condition};

    fn onion_balance(conditions: Vec<Condition>) -> OnionBalance {
        OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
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

    #[test]
    fn onion_balance_outcome_missing_returns_onion_balance_pending() {
        // Arrange

        // Act
        let actual = onion_balance_outcome(ResourceName::new("shop"), None);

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
    fn onion_balance_outcome_not_ready_returns_onion_balance_not_ready() {
        // Arrange
        let onion_balance = onion_balance(vec![condition(
            "Ready",
            "False",
            "Unavailable",
            "Deployment \"shop\" has 0/1 available replicas.",
        )]);

        // Act
        let actual = onion_balance_outcome(ResourceName::new("shop"), Some(&onion_balance));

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
    fn onion_balance_outcome_ready_returns_the_onion_balance() {
        // Arrange
        let onion_balance = onion_balance(vec![condition(
            "Ready",
            "True",
            "Ready",
            "Deployment \"shop\" has 1/1 available replicas.",
        )]);

        // Act
        let actual = onion_balance_outcome(ResourceName::new("shop"), Some(&onion_balance));

        // Assert
        assert_eq!(actual, Ok(&onion_balance));
    }

    #[test]
    fn onion_balance_outcome_ready_unknown_returns_onion_balance_pending() {
        // Arrange
        let onion_balance = onion_balance(vec![condition(
            "Ready",
            "Unknown",
            "RolloutInProgress",
            "Deployment \"shop\" is rolling out: 0/1 replicas updated.",
        )]);

        // Act
        let actual = onion_balance_outcome(ResourceName::new("shop"), Some(&onion_balance));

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
    fn onion_balance_outcome_stalled_returns_onion_balance_stalled() {
        // Arrange
        let onion_balance = onion_balance(vec![
            condition(
                "Ready",
                "False",
                "TorrcTemplateInvalid",
                "The torrc template is invalid: template has no line consisting only of %{generated}.",
            ),
            condition(
                "Stalled",
                "True",
                "TorrcTemplateInvalid",
                "The torrc template is invalid: template has no line consisting only of %{generated}.",
            ),
        ]);

        // Act
        let actual = onion_balance_outcome(ResourceName::new("shop"), Some(&onion_balance));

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
    fn onion_balance_outcome_without_status_returns_onion_balance_pending() {
        // Arrange
        let onion_balance = OnionBalance::default();

        // Act
        let actual = onion_balance_outcome(ResourceName::new("shop"), Some(&onion_balance));

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionBalancePending,
                "OnionBalance \"shop\" has not observed the latest change yet."
            ))
        );
    }
}
