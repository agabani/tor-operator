use kube::{
    Resource,
    runtime::events::{Event, Recorder},
};

/// Publishes an Event about `object`, logging a failure instead of returning it.
///
/// Events are best effort: the status is already written, and a failed Event
/// must not fail the reconcile.
pub(crate) async fn publish_event<O>(recorder: &Recorder, object: &O, event: &Event)
where
    O: Resource<DynamicType = ()>,
{
    if let Err(error) = recorder.publish(event, &object.object_ref(&())).await {
        tracing::warn!(%error, "failed to publish event");
    }
}
