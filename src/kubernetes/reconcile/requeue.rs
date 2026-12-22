use std::time::Duration;

/// When to reconcile again after everything was applied, in case a change was missed.
pub(crate) const REQUEUE_APPLIED: Duration = Duration::from_hours(1);
