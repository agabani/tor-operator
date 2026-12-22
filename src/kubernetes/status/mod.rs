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
#[cfg(test)]
mod fixtures;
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
pub(crate) use deployment_outcome::deployment_conditions;
pub(crate) use failure::Failure;
#[cfg(test)]
pub(crate) use fixtures::condition;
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
    /// An `OnionKey` is being generated or has not caught up with its latest change yet.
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
    /// An `OnionKey` is not ready.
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
    /// An onion address, in the Secret or the spec, is malformed.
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
    /// An `OnionKey` is stalled.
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
    pub(crate) fn new(reason: Reason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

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
    use std::collections::BTreeSet;

    use super::*;

    /// Every reason, in declaration order, so that `reason_declaration_order_returns_every_reason` catches one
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
    fn conditions_blocked_returns_ready_false_and_reconciling() {
        // Arrange
        let problems = [Problem::new(Reason::OnionKeyNotFound, "Not found.")];

        // Act
        let actual = conditions(&problems, "", Some(1), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition("Ready", "False", "OnionKeyNotFound", "Not found."),
                condition("Reconciling", "True", "OnionKeyNotFound", "Not found."),
            ]
        );
    }

    #[test]
    fn conditions_equally_severe_problems_returns_the_first() {
        // Arrange
        let problems = [
            Problem::new(Reason::OnionKeyNotFound, "First."),
            Problem::new(Reason::Unavailable, "Second."),
        ];

        // Act
        let actual = conditions(&problems, "", Some(1), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition("Ready", "False", "OnionKeyNotFound", "First. Also: Second."),
                condition(
                    "Reconciling",
                    "True",
                    "OnionKeyNotFound",
                    "First. Also: Second."
                ),
            ]
        );
    }

    #[test]
    fn conditions_progressing_returns_ready_unknown_and_reconciling() {
        // Arrange
        let problems = [Problem::new(Reason::RolloutInProgress, "Rolling out.")];

        // Act
        let actual = conditions(&problems, "", Some(1), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition("Ready", "Unknown", "RolloutInProgress", "Rolling out."),
                condition("Reconciling", "True", "RolloutInProgress", "Rolling out."),
            ]
        );
    }

    #[test]
    fn conditions_several_problems_returns_the_most_severe_with_the_others_listed() {
        // Arrange
        let problems = [
            Problem::new(Reason::OnionKeyNotFound, "Key missing."),
            Problem::new(Reason::RolloutInProgress, "Rolling out."),
            Problem::new(Reason::TorrcTemplateInvalid, "Template invalid."),
        ];

        // Act
        let actual = conditions(&problems, "", Some(1), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "TorrcTemplateInvalid",
                    "Template invalid. Also: Key missing. Rolling out."
                ),
                condition(
                    "Stalled",
                    "True",
                    "TorrcTemplateInvalid",
                    "Template invalid. Also: Key missing. Rolling out."
                ),
            ]
        );
    }

    #[test]
    fn conditions_stalled_returns_ready_false_and_stalled() {
        // Arrange
        let problems = [Problem::new(Reason::TorrcTemplateInvalid, "Invalid.")];

        // Act
        let actual = conditions(&problems, "", Some(1), Timestamp::from_second(1).unwrap());

        // Assert
        assert_eq!(
            actual,
            vec![
                condition("Ready", "False", "TorrcTemplateInvalid", "Invalid."),
                condition("Stalled", "True", "TorrcTemplateInvalid", "Invalid."),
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
            Some(1),
            Timestamp::from_second(1).unwrap(),
        );

        // Assert
        assert_eq!(
            actual,
            vec![
                condition(
                    "Ready",
                    "False",
                    "TorrcTemplateInvalid",
                    "Template invalid. Also: Key missing. Still serving."
                ),
                condition(
                    "Stalled",
                    "True",
                    "TorrcTemplateInvalid",
                    "Template invalid. Also: Key missing. Still serving."
                ),
            ]
        );
    }

    #[test]
    fn conditions_without_problems_returns_ready_true() {
        // Arrange
        let problems = [];

        // Act
        let actual = conditions(
            &problems,
            "Deployment \"web\" has 1/1 available replicas.",
            Some(1),
            Timestamp::from_second(1).unwrap(),
        );

        // Assert
        assert_eq!(
            actual,
            vec![condition(
                "Ready",
                "True",
                "Ready",
                "Deployment \"web\" has 1/1 available replicas."
            )]
        );
    }

    #[test]
    fn reason_as_str_returns_the_variant_name() {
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

    #[test]
    fn reason_declaration_order_returns_every_reason() {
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
    fn reason_outcome_returns_the_documented_one() {
        // Arrange
        let documented = include_str!("../../../docs/operations/troubleshooting.md")
            .lines()
            .filter_map(|line| line.strip_prefix("| `")?.split_once('|'))
            .flat_map(|(reasons, rest)| {
                let outcome = rest.split('|').next().unwrap().trim();
                reasons.split(',').map(move |reason| {
                    let reason = reason.trim().trim_matches('`');
                    (reason.to_string(), outcome.to_string())
                })
            })
            .filter(|(_, outcome)| outcome != "As above")
            .collect::<BTreeSet<_>>();

        // Act
        let actual = REASONS
            .iter()
            .map(|reason| {
                (
                    reason.as_str().to_string(),
                    format!("{:?}", reason.outcome()),
                )
            })
            .collect::<BTreeSet<_>>();

        // Assert
        assert_eq!(actual, documented);
    }
}
