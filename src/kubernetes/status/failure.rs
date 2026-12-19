use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;

use super::{Problem, READY, Reason, error_message::error_message};
use crate::{Error, kubernetes::ResourceName};

/// A request that failed, and so ends the reconcile.
///
/// In a `Result<Result<T, Problem>, Failure>`, the inner error means that every request worked, and
/// showed that something isn't ready.
pub(crate) struct Failure {
    pub error: Error,
    pub problem: Problem,
}

impl Failure {
    /// A failure applying a group of objects, where the error, not the
    /// operator, knows which one failed.
    pub(crate) fn for_all(kinds: &str, error: Error) -> Self {
        Self::of(kinds, error)
    }

    pub(crate) fn new(kind: &str, name: ResourceName<'_>, error: Error) -> Self {
        Self::of(&format!("{kind} \"{name}\""), error)
    }

    fn of(subject: &str, error: Error) -> Self {
        Self {
            problem: Problem::new(
                reason(&error),
                format!(
                    "Failed to reconcile {subject}: {}.",
                    error_message(&error).trim_end_matches('.')
                ),
            ),
            error,
        }
    }

    /// Every status write triggers another reconcile, so rewriting status on
    /// each failed attempt would retry without backoff.
    pub(crate) fn is_reported(&self, conditions: &[Condition], generation: Option<i64>) -> bool {
        conditions.iter().any(|condition| {
            condition.type_ == READY
                && condition.reason == self.problem.reason.as_str()
                && condition.observed_generation == generation
        })
    }

    pub(crate) fn is_transient(&self) -> bool {
        self.problem.reason == Reason::ReconcileError
    }
}

fn reason(error: &Error) -> Reason {
    match error {
        Error::Kube(kube::Error::Api(status)) if [400, 403, 422].contains(&status.code) => {
            Reason::ApplyRejected
        }
        Error::NameConflict(_) => Reason::NameConflict,
        Error::TooManyOnionServices(_) => Reason::TooManyOnionServices,
        _ => Reason::ReconcileError,
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Time, jiff::Timestamp};
    use kube::core::Status;

    use super::*;

    #[test]
    fn for_all_forbidden_returns_apply_rejected() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 403,
            message: "onionservices \"shop-1\" is forbidden: exceeded quota: shop".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::for_all("OnionServices", error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile OnionServices: onionservices \"shop-1\" is forbidden: exceeded quota: shop.".into(),
                reason: Reason::ApplyRejected,
            }
        );
    }

    #[test]
    fn for_all_internal_server_error_returns_reconcile_error() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 500,
            message: "Internal error occurred".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::for_all("OnionServices", error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile OnionServices: Internal error occurred.".into(),
                reason: Reason::ReconcileError,
            }
        );
    }

    #[test]
    fn new_bad_request_returns_apply_rejected() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 400,
            message: "Secret \"web-key\" is invalid".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": Secret \"web-key\" is invalid."
                    .into(),
                reason: Reason::ApplyRejected,
            }
        );
    }

    #[test]
    fn new_forbidden_returns_apply_rejected() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 403,
            message: "exceeded quota: secrets, requested: count/secrets=1".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": exceeded quota: secrets, requested: count/secrets=1.".into(),
                reason: Reason::ApplyRejected,
            }
        );
    }

    #[test]
    fn new_name_conflict_returns_name_conflict() {
        // Arrange
        let error = Error::NameConflict("web-key".into());

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": \"web-key\" already exists and belongs to something else.".into(),
                reason: Reason::NameConflict,
            }
        );
    }

    #[test]
    fn new_unprocessable_entity_returns_apply_rejected() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 422,
            message: "field is immutable".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": field is immutable.".into(),
                reason: Reason::ApplyRejected,
            }
        );
    }

    #[test]
    fn new_conflict_returns_reconcile_error() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 409,
            message: "the object has been modified".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": the object has been modified."
                    .into(),
                reason: Reason::ReconcileError,
            }
        );
    }

    #[test]
    fn new_internal_server_error_returns_reconcile_error() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 500,
            message: "failed calling webhook".into(),
            ..Default::default()
        })));

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": failed calling webhook.".into(),
                reason: Reason::ReconcileError,
            }
        );
    }

    #[test]
    fn new_non_kube_error_returns_reconcile_error() {
        // Arrange
        let error = Error::MissingObjectKey("uid");

        // Act
        let actual = Failure::new("Secret", ResourceName::new("web-key"), error);

        // Assert
        assert_eq!(
            actual.problem,
            Problem {
                message: "Failed to reconcile Secret \"web-key\": missing object key: uid.".into(),
                reason: Reason::ReconcileError,
            }
        );
    }

    #[test]
    fn is_transient_reconcile_error_returns_true() {
        // Arrange
        let failure = Failure {
            error: Error::MissingObjectKey("uid"),
            problem: Problem {
                message: "Failed to reconcile Secret \"web-key\": missing object key: uid.".into(),
                reason: Reason::ReconcileError,
            },
        };

        // Act
        let actual = failure.is_transient();

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_transient_apply_rejected_returns_false() {
        // Arrange
        let failure = Failure {
            error: Error::MissingObjectKey("uid"),
            problem: Problem {
                message: "Failed to reconcile Secret \"web-key\": field is immutable.".into(),
                reason: Reason::ApplyRejected,
            },
        };

        // Act
        let actual = failure.is_transient();

        // Assert
        assert!(!actual);
    }

    #[test]
    fn is_reported_same_reason_and_generation_returns_true() {
        // Arrange
        let failure = Failure {
            error: Error::MissingObjectKey("uid"),
            problem: Problem {
                message: "Failed to reconcile Secret \"web-key\": the server is currently unable to handle the request.".into(),
                reason: Reason::ReconcileError,
            },
        };
        let conditions = [Condition {
            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
            message: "Failed to reconcile Secret \"web-key\": the server is currently unable to handle the request.".into(),
            observed_generation: Some(3),
            reason: "ReconcileError".into(),
            status: "False".into(),
            type_: "Ready".into(),
        }];

        // Act
        let actual = failure.is_reported(&conditions, Some(3));

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_reported_new_generation_returns_false() {
        // Arrange
        let failure = Failure {
            error: Error::MissingObjectKey("uid"),
            problem: Problem {
                message: "Failed to reconcile Secret \"web-key\": the server is currently unable to handle the request.".into(),
                reason: Reason::ReconcileError,
            },
        };
        let conditions = [Condition {
            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
            message: "Failed to reconcile Secret \"web-key\": the server is currently unable to handle the request.".into(),
            observed_generation: Some(2),
            reason: "ReconcileError".into(),
            status: "False".into(),
            type_: "Ready".into(),
        }];

        // Act
        let actual = failure.is_reported(&conditions, Some(3));

        // Assert
        assert!(!actual);
    }

    #[test]
    fn is_reported_new_reason_returns_false() {
        // Arrange
        let failure = Failure {
            error: Error::MissingObjectKey("uid"),
            problem: Problem {
                message: "Failed to reconcile Secret \"web-key\": the server is currently unable to handle the request.".into(),
                reason: Reason::ReconcileError,
            },
        };
        let conditions = [Condition {
            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
            message: "Failed to reconcile Secret \"web-key\": the server is currently unable to handle the request.".into(),
            observed_generation: Some(3),
            reason: "ApplyRejected".into(),
            status: "False".into(),
            type_: "Ready".into(),
        }];

        // Act
        let actual = failure.is_reported(&conditions, Some(3));

        // Assert
        assert!(!actual);
    }
}
