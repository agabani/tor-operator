use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;

use super::{READY, STALLED, sanitize::sanitize};

/// How ready one of our own objects is, read from its conditions the way kstatus does.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Readiness {
    /// It has no status, has not caught up with its generation, or has no `Ready` condition.
    NotObserved,

    /// `Ready` is `False`. Holds the sanitized `Ready` message.
    NotReady(String),

    /// `Ready` is neither `True` nor `False`. Holds the sanitized `Ready` message.
    Progressing(String),

    /// `Ready` is `True`.
    Ready,

    /// `Stalled` is `True`. Holds the sanitized `Ready` message.
    Stalled(String),
}

/// Returns how ready an object is.
///
/// The rules are evaluated in order and the first match wins.
pub(crate) fn readiness(
    generation: Option<i64>,
    observed_generation: Option<i64>,
    conditions: &[Condition],
) -> Readiness {
    if observed_generation.unwrap_or(0) < generation.unwrap_or(0) {
        return Readiness::NotObserved;
    }

    let condition = |type_| conditions.iter().find(|condition| condition.type_ == type_);

    let Some(ready) = condition(READY) else {
        return Readiness::NotObserved;
    };

    let message = sanitize(&ready.message);

    if condition(STALLED).is_some_and(|stalled| stalled.status == "True") {
        return Readiness::Stalled(message);
    }

    match ready.status.as_str() {
        "True" => Readiness::Ready,
        "False" => Readiness::NotReady(message),
        _ => Readiness::Progressing(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kubernetes::condition;

    #[test]
    fn readiness_ready_false_returns_not_ready() {
        // Arrange
        let conditions = vec![condition(
            "Ready",
            "False",
            "Unavailable",
            "Deployment \"web\" has 0/1 available replicas.",
        )];

        // Act
        let actual = readiness(Some(1), Some(1), &conditions);

        // Assert
        assert_eq!(
            actual,
            Readiness::NotReady("Deployment \"web\" has 0/1 available replicas.".into())
        );
    }

    #[test]
    fn readiness_ready_true_returns_ready() {
        // Arrange
        let conditions = vec![condition(
            "Ready",
            "True",
            "Ready",
            "Deployment \"web\" has 1/1 available replicas.",
        )];

        // Act
        let actual = readiness(Some(1), Some(1), &conditions);

        // Assert
        assert_eq!(actual, Readiness::Ready);
    }

    #[test]
    fn readiness_ready_unknown_returns_progressing() {
        // Arrange
        let conditions = vec![condition(
            "Ready",
            "Unknown",
            "RolloutInProgress",
            "Deployment \"web\" is rolling out: 0/1 replicas updated.",
        )];

        // Act
        let actual = readiness(Some(1), Some(1), &conditions);

        // Assert
        assert_eq!(
            actual,
            Readiness::Progressing(
                "Deployment \"web\" is rolling out: 0/1 replicas updated.".into()
            )
        );
    }

    #[test]
    fn readiness_stalled_returns_stalled() {
        // Arrange
        let conditions = vec![
            condition(
                "Ready",
                "False",
                "TorrcTemplateInvalid",
                "The torrc template is invalid.",
            ),
            condition(
                "Stalled",
                "True",
                "TorrcTemplateInvalid",
                "The torrc template is invalid.",
            ),
        ];

        // Act
        let actual = readiness(Some(1), Some(1), &conditions);

        // Assert
        assert_eq!(
            actual,
            Readiness::Stalled("The torrc template is invalid.".into())
        );
    }

    #[test]
    fn readiness_unobserved_generation_returns_not_observed() {
        // Arrange
        let conditions = vec![condition(
            "Ready",
            "True",
            "Ready",
            "Deployment \"web\" has 1/1 available replicas.",
        )];

        // Act
        let actual = readiness(Some(2), Some(1), &conditions);

        // Assert
        assert_eq!(actual, Readiness::NotObserved);
    }

    #[test]
    fn readiness_without_ready_condition_returns_not_observed() {
        // Arrange
        let conditions = vec![];

        // Act
        let actual = readiness(Some(1), Some(1), &conditions);

        // Assert
        assert_eq!(actual, Readiness::NotObserved);
    }
}
