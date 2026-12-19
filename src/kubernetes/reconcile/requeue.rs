use std::time::Duration;

/// When to reconcile again after everything was applied, in case a change was missed.
pub(crate) const REQUEUE_APPLIED: Duration = Duration::from_hours(1);

/// When to reconcile again while something needed is missing.
pub(crate) const REQUEUE_WAITING: Duration = Duration::from_secs(5);
