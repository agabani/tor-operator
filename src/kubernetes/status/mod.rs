//! Status conditions shared by every custom resource.
//!
//! They follow from the most severe [`Problem`] a reconcile ends with:
//!
//! | Its outcome | `Ready`   | `Reconciling` | `Stalled` |
//! |-------------|-----------|---------------|-----------|
//! | No problem  | `True`    | absent        | absent    |
//! | Progressing | `Unknown` | `True`        | absent    |
//! | Blocked     | `False`   | `True`        | absent    |
//! | Stalled     | `False`   | absent        | `True`    |
//!
//! This follows the Flux and kstatus conventions: `Reconciling` and `Stalled`
//! are only present when `True`.

mod conditions_ext;
mod deployment_outcome;
mod error_message;
mod failure;
mod publish_event;
mod readiness;
mod ready_event;
mod sanitize;
mod truncate;

use std::cmp::Reverse;

use k8s_openapi::{
    apimachinery::pkg::apis::meta::v1::{Condition, Time},
    jiff::Timestamp,
};

use crate::tor::TorrcTemplateError;

pub(crate) use conditions_ext::ConditionsExt;
pub(crate) use deployment_outcome::{DEFAULT_PROGRESS_DEADLINE_SECONDS, deployment_conditions};
pub(crate) use failure::Failure;
pub(crate) use publish_event::publish_event;
pub(crate) use readiness::{Readiness, readiness};
pub(crate) use ready_event::ReadyEvent;

pub(crate) const READY: &str = "Ready";
pub(super) const RECONCILING: &str = "Reconciling";
pub(crate) const STALLED: &str = "Stalled";

/// What a [`Problem`] means for the resource, ordered from least to most severe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Outcome {
    /// A normal change is under way and is expected to finish by itself.
    Progressing,
    /// Something is wrong; retrying may clear it without changing this resource.
    Blocked,
    /// It will not converge until someone changes something.
    Stalled,
}

/// Why a resource is not ready.
///
/// Each reason belongs to exactly one [`Outcome`] (see [`Reason::outcome`]),
/// so the reason alone tells you the outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    // Progressing
    /// The `OnionBalance` has not caught up with its latest change yet.
    OnionBalancePending,
    /// The referenced `OnionKey` has not caught up with its latest change yet.
    OnionKeyPending,
    /// One or more `OnionServices` are being created or have not caught up yet.
    OnionServicesPending,
    /// The Deployment is rolling out a change.
    RolloutInProgress,
    /// Some, but not all, replicas are available.
    WaitingForReplicas,

    // Blocked
    /// The `OnionBalance` is not ready.
    OnionBalanceNotReady,
    /// The referenced `OnionKey` does not exist.
    OnionKeyNotFound,
    /// The referenced `OnionKey` is not ready.
    OnionKeyNotReady,
    /// None of the `OnionServices` are ready.
    OnionServicesNotReady,
    /// Reconciling failed with transient errors several times in a row.
    ReconcileError,
    /// The Deployment cannot create pods, e.g. because a quota is exhausted.
    ReplicaFailure,
    /// The referenced Secret does not exist.
    SecretNotFound,
    /// No replicas are available.
    Unavailable,

    // Stalled
    /// Applying a child object was rejected by the API server.
    ApplyRejected,
    /// The hostname in the Secret is malformed.
    HostnameMalformed,
    /// The hostname in the Secret does not match the public key.
    HostnameMismatch,
    /// The Secret has no hostname.
    HostnameMissing,
    /// An object the operator would create exists, and belongs to something else.
    NameConflict,
    /// The spec configures no SOCKS or HTTP tunnel port.
    NoPortsConfigured,
    /// The `OnionBalance` is stalled.
    OnionBalanceStalled,
    /// The referenced `OnionKey` is stalled.
    OnionKeyStalled,
    /// One or more `OnionServices` are stalled.
    OnionServicesStalled,
    /// The Deployment did not finish rolling out within its progress deadline.
    ProgressDeadlineExceeded,
    /// The public key in the Secret is malformed.
    PublicKeyMalformed,
    /// The public key in the Secret does not match the secret key.
    PublicKeyMismatch,
    /// The Secret has no public key.
    PublicKeyMissing,
    /// The secret key in the Secret is malformed.
    SecretKeyMalformed,
    /// The Secret has no secret key.
    SecretKeyMissing,
    /// The spec asks for more `OnionServices` than one address can balance.
    TooManyOnionServices,
    /// The torrc template does not render.
    TorrcTemplateInvalid,
}

impl Reason {
    /// The value written to a condition's `reason` field.
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::OnionBalancePending => "OnionBalancePending",
            Self::OnionKeyPending => "OnionKeyPending",
            Self::OnionServicesPending => "OnionServicesPending",
            Self::RolloutInProgress => "RolloutInProgress",
            Self::WaitingForReplicas => "WaitingForReplicas",
            Self::OnionBalanceNotReady => "OnionBalanceNotReady",
            Self::OnionKeyNotFound => "OnionKeyNotFound",
            Self::OnionKeyNotReady => "OnionKeyNotReady",
            Self::OnionServicesNotReady => "OnionServicesNotReady",
            Self::ReconcileError => "ReconcileError",
            Self::ReplicaFailure => "ReplicaFailure",
            Self::SecretNotFound => "SecretNotFound",
            Self::Unavailable => "Unavailable",
            Self::ApplyRejected => "ApplyRejected",
            Self::HostnameMalformed => "HostnameMalformed",
            Self::HostnameMismatch => "HostnameMismatch",
            Self::HostnameMissing => "HostnameMissing",
            Self::NameConflict => "NameConflict",
            Self::NoPortsConfigured => "NoPortsConfigured",
            Self::OnionBalanceStalled => "OnionBalanceStalled",
            Self::OnionKeyStalled => "OnionKeyStalled",
            Self::OnionServicesStalled => "OnionServicesStalled",
            Self::ProgressDeadlineExceeded => "ProgressDeadlineExceeded",
            Self::PublicKeyMalformed => "PublicKeyMalformed",
            Self::PublicKeyMismatch => "PublicKeyMismatch",
            Self::PublicKeyMissing => "PublicKeyMissing",
            Self::SecretKeyMalformed => "SecretKeyMalformed",
            Self::SecretKeyMissing => "SecretKeyMissing",
            Self::TooManyOnionServices => "TooManyOnionServices",
            Self::TorrcTemplateInvalid => "TorrcTemplateInvalid",
        }
    }

    /// The outcome this reason belongs to.
    #[must_use]
    pub(crate) fn outcome(self) -> Outcome {
        match self {
            Self::OnionBalancePending
            | Self::OnionKeyPending
            | Self::OnionServicesPending
            | Self::RolloutInProgress
            | Self::WaitingForReplicas => Outcome::Progressing,

            Self::OnionBalanceNotReady
            | Self::OnionKeyNotFound
            | Self::OnionKeyNotReady
            | Self::OnionServicesNotReady
            | Self::ReconcileError
            | Self::ReplicaFailure
            | Self::SecretNotFound
            | Self::Unavailable => Outcome::Blocked,

            Self::ApplyRejected
            | Self::HostnameMalformed
            | Self::HostnameMismatch
            | Self::HostnameMissing
            | Self::NameConflict
            | Self::NoPortsConfigured
            | Self::OnionBalanceStalled
            | Self::OnionKeyStalled
            | Self::OnionServicesStalled
            | Self::ProgressDeadlineExceeded
            | Self::PublicKeyMalformed
            | Self::PublicKeyMismatch
            | Self::PublicKeyMissing
            | Self::SecretKeyMalformed
            | Self::SecretKeyMissing
            | Self::TooManyOnionServices
            | Self::TorrcTemplateInvalid => Outcome::Stalled,
        }
    }
}

/// A reason the resource is not ready, with a message for people.
///
/// Messages are full sentences that name the objects involved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Problem {
    pub reason: Reason,
    pub message: String,
}

impl Problem {
    #[must_use]
    pub(crate) fn new(reason: Reason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    #[must_use]
    pub(crate) fn outcome(&self) -> Outcome {
        self.reason.outcome()
    }
}

impl From<&TorrcTemplateError> for Problem {
    fn from(error: &TorrcTemplateError) -> Self {
        Self::new(
            Reason::TorrcTemplateInvalid,
            format!("The torrc template is invalid: {error}."),
        )
    }
}

/// Builds the conditions for a resource from the problems found while
/// reconciling it.
///
/// `problems` must be in evaluation order: the most severe problem wins, and
/// ties go to the one found first. The other problems are listed after the
/// winner's message, following `Also:`.
///
/// `current` describes what is running now: the whole message when there are
/// no problems, otherwise appended after them. Empty for nothing.
///
/// Merge the result into the stored conditions with
/// [`ConditionsExt::merge_from`](ConditionsExt::merge_from) so that
/// `lastTransitionTime` only changes when a condition's status changes.
#[must_use]
pub(crate) fn conditions(
    problems: &[Problem],
    current: &str,
    generation: Option<i64>,
    now: Timestamp,
) -> Vec<Condition> {
    let condition = |type_: &str, status: &str, reason: &str, message: &str| Condition {
        last_transition_time: Time(now),
        message: message.to_string(),
        observed_generation: generation,
        reason: reason.to_string(),
        status: status.to_string(),
        type_: type_.to_string(),
    };

    let Some(winner) = problems
        .iter()
        .enumerate()
        .min_by_key(|(_, problem)| Reverse(problem.outcome()))
        .map(|(index, _)| index)
    else {
        return vec![condition(READY, "True", READY, current)];
    };

    let reason = problems[winner].reason.as_str();
    let message = message(problems, winner, current);

    match problems[winner].outcome() {
        Outcome::Progressing => vec![
            condition(READY, "Unknown", reason, &message),
            condition(RECONCILING, "True", reason, &message),
        ],
        Outcome::Blocked => vec![
            condition(READY, "False", reason, &message),
            condition(RECONCILING, "True", reason, &message),
        ],
        Outcome::Stalled => vec![
            condition(READY, "False", reason, &message),
            condition(STALLED, "True", reason, &message),
        ],
    }
}

fn message(problems: &[Problem], winner: usize, current: &str) -> String {
    let others = problems
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != winner)
        .map(|(_, problem)| problem.message.as_str())
        .collect::<Vec<_>>();

    let mut message = problems[winner].message.clone();

    if !others.is_empty() {
        message.push_str(" Also: ");
        message.push_str(&others.join(" "));
    }

    if !current.is_empty() {
        message.push(' ');
        message.push_str(current);
    }

    message
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every reason, in declaration order, so that `reasons_follow_declaration_order` catches one
    /// that is missing, unless it is the last.
    const REASONS: &[Reason] = &[
        Reason::OnionBalancePending,
        Reason::OnionKeyPending,
        Reason::OnionServicesPending,
        Reason::RolloutInProgress,
        Reason::WaitingForReplicas,
        Reason::OnionBalanceNotReady,
        Reason::OnionKeyNotFound,
        Reason::OnionKeyNotReady,
        Reason::OnionServicesNotReady,
        Reason::ReconcileError,
        Reason::ReplicaFailure,
        Reason::SecretNotFound,
        Reason::Unavailable,
        Reason::ApplyRejected,
        Reason::HostnameMalformed,
        Reason::HostnameMismatch,
        Reason::HostnameMissing,
        Reason::NameConflict,
        Reason::NoPortsConfigured,
        Reason::OnionBalanceStalled,
        Reason::OnionKeyStalled,
        Reason::OnionServicesStalled,
        Reason::ProgressDeadlineExceeded,
        Reason::PublicKeyMalformed,
        Reason::PublicKeyMismatch,
        Reason::PublicKeyMissing,
        Reason::SecretKeyMalformed,
        Reason::SecretKeyMissing,
        Reason::TooManyOnionServices,
        Reason::TorrcTemplateInvalid,
    ];

    #[test]
    fn conditions_without_problems_returns_ready_true() {
        // Arrange
        let problems = [];

        // Act
        let actual = conditions(
            &problems,
            "Deployment \"web\" has 1/1 available replicas.",
            Some(7),
            Timestamp::from_second(1).unwrap(),
        );

        // Assert
        assert_eq!(
            actual,
            vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Deployment \"web\" has 1/1 available replicas.".into(),
                observed_generation: Some(7),
                reason: "Ready".into(),
                status: "True".into(),
                type_: "Ready".into(),
            }]
        );
    }

    #[test]
    fn conditions_progressing_returns_ready_unknown_and_reconciling() {
        // Arrange
        let problems = [Problem::new(Reason::RolloutInProgress, "Rolling out.")];

        // Act
        let actual = conditions(&problems, "", Some(7), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Rolling out.".into(),
                    observed_generation: Some(7),
                    reason: "RolloutInProgress".into(),
                    status: "Unknown".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Rolling out.".into(),
                    observed_generation: Some(7),
                    reason: "RolloutInProgress".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_blocked_returns_ready_false_and_reconciling() {
        // Arrange
        let problems = [Problem::new(Reason::OnionKeyNotFound, "Not found.")];

        // Act
        let actual = conditions(&problems, "", Some(7), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Not found.".into(),
                    observed_generation: Some(7),
                    reason: "OnionKeyNotFound".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Not found.".into(),
                    observed_generation: Some(7),
                    reason: "OnionKeyNotFound".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_stalled_returns_ready_false_and_stalled() {
        // Arrange
        let problems = [Problem::new(Reason::TorrcTemplateInvalid, "Invalid.")];

        // Act
        let actual = conditions(&problems, "", Some(7), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Invalid.".into(),
                    observed_generation: Some(7),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Invalid.".into(),
                    observed_generation: Some(7),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_most_severe_problem_wins_and_others_are_listed() {
        // Arrange
        let problems = [
            Problem::new(Reason::OnionKeyNotFound, "Key missing."),
            Problem::new(Reason::RolloutInProgress, "Rolling out."),
            Problem::new(Reason::TorrcTemplateInvalid, "Template invalid."),
        ];

        // Act
        let actual = conditions(&problems, "", Some(7), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Template invalid. Also: Key missing. Rolling out.".into(),
                    observed_generation: Some(7),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Template invalid. Also: Key missing. Rolling out.".into(),
                    observed_generation: Some(7),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_with_current_returns_it_after_the_problems() {
        // Arrange
        let problems = [
            Problem::new(Reason::TorrcTemplateInvalid, "Template invalid."),
            Problem::new(Reason::OnionKeyNotFound, "Key missing."),
        ];

        // Act
        let actual = conditions(
            &problems,
            "Still serving.",
            Some(7),
            Timestamp::from_second(1).unwrap(),
        );

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Template invalid. Also: Key missing. Still serving.".into(),
                    observed_generation: Some(7),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Template invalid. Also: Key missing. Still serving.".into(),
                    observed_generation: Some(7),
                    reason: "TorrcTemplateInvalid".into(),
                    status: "True".into(),
                    type_: "Stalled".into(),
                },
            ]
        );
    }

    #[test]
    fn conditions_tie_goes_to_the_first_problem() {
        // Arrange
        let problems = [
            Problem::new(Reason::OnionKeyNotFound, "First."),
            Problem::new(Reason::Unavailable, "Second."),
        ];

        // Act
        let actual = conditions(&problems, "", Some(7), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "First. Also: Second.".into(),
                    observed_generation: Some(7),
                    reason: "OnionKeyNotFound".into(),
                    status: "False".into(),
                    type_: "Ready".into(),
                },
                Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "First. Also: Second.".into(),
                    observed_generation: Some(7),
                    reason: "OnionKeyNotFound".into(),
                    status: "True".into(),
                    type_: "Reconciling".into(),
                },
            ]
        );
    }

    #[test]
    fn reasons_follow_declaration_order() {
        // Arrange
        let reasons = REASONS;

        // Act
        let actual = reasons
            .iter()
            .map(|reason| *reason as usize)
            .collect::<Vec<_>>();

        // Assert
        assert_eq!(actual, (0..reasons.len()).collect::<Vec<_>>());
    }

    #[test]
    fn reason_as_str_is_the_variant_name() {
        // Arrange
        let reasons = REASONS;

        // Act
        let actual = reasons
            .iter()
            .map(|reason| reason.as_str())
            .collect::<Vec<_>>();

        // Assert
        assert_eq!(
            actual,
            reasons
                .iter()
                .map(|reason| format!("{reason:?}"))
                .collect::<Vec<_>>()
        );
    }
}
