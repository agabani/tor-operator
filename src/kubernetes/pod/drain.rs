use k8s_openapi::api::core::v1::{Container, LifecycleHandler, SleepAction};

/// How long a container gets to stop after its drain.
const STOP_SECONDS: i64 = 30;

/// Keeps `container` serving for `seconds` after its pod is told to stop, so requests in flight can
/// finish, unless the customer set a `preStop` hook.
pub(crate) fn drain(container: &mut Container, seconds: i64) {
    container
        .lifecycle
        .get_or_insert_default()
        .pre_stop
        .get_or_insert_with(|| LifecycleHandler {
            sleep: Some(SleepAction { seconds }),
            ..Default::default()
        });
}

/// The `terminationGracePeriodSeconds` of a pod whose container drains for `seconds`.
pub(crate) fn drain_grace_period_seconds(seconds: i64) -> i64 {
    seconds + STOP_SECONDS
}
