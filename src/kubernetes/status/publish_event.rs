use kube::{
    Resource,
    runtime::events::{Event, EventType, Recorder},
};

use crate::kubernetes::answered;

const EVENT_REASON: &str = "tor_operator.event.reason";

/// Logs and publishes an Event about `object`, logging a failure instead of returning it.
///
/// Events are best effort: the status is already written, and a failed Event
/// must not fail the reconcile.
pub(crate) async fn publish_event<O>(recorder: &Recorder, object: &O, event: &Event)
where
    O: Resource<DynamicType = ()>,
{
    let reason = &event.reason;
    match event.type_ {
        // Without the note, which can hold an onion address.
        EventType::Normal => {
            tracing::info!(name: "tor_operator.event", { { EVENT_REASON } = reason }, "status changed");
        }
        EventType::Warning => {
            let note = event.note.as_deref().unwrap_or_default();
            tracing::warn!(name: "tor_operator.event", { { EVENT_REASON } = reason }, "{note}");
        }
    }

    if let Err(error) = answered(recorder.publish(event, &object.object_ref(&()))).await {
        tracing::warn!(name: "tor_operator.event.failed", "failed to publish event: {error}");
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::ConfigMap;

    use super::*;
    use crate::{kubernetes::ApiServer, telemetry::logged};

    fn event(type_: EventType, reason: &str, note: &str) -> Event {
        Event {
            type_,
            reason: reason.into(),
            note: Some(note.into()),
            action: "Reconcile".into(),
            secondary: None,
        }
    }

    async fn logged_event(type_: EventType, reason: &str, note: &str) -> Vec<String> {
        let (client, api_server) = ApiServer::new();
        drop(api_server);
        let recorder = Recorder::new(client, "tor-operator".into());
        let event = event(type_, reason, note);
        logged(publish_event(&recorder, &ConfigMap::default(), &event)).await
    }

    #[tokio::test(start_paused = true)]
    async fn publish_event_no_answer_returns_logged_after_the_timeout() {
        // Arrange
        let (client, _api_server) = ApiServer::new();
        let recorder = Recorder::new(client, "tor-operator".into());
        let event = event(EventType::Normal, "Ready", "Serves example.onion.");

        // Act
        let actual = logged(publish_event(&recorder, &ConfigMap::default(), &event)).await;

        // Assert
        assert_eq!(
            actual[1],
            "WARN failed to publish event: kubernetes did not answer within 30 seconds"
        );
    }

    #[tokio::test]
    async fn publish_event_normal_returns_logged_without_its_note() {
        // Act
        let actual = logged_event(EventType::Normal, "Ready", "Serves example.onion.").await;

        // Assert
        assert_eq!(
            actual[0],
            r#"INFO status changed tor_operator.event.reason="Ready""#
        );
    }

    #[tokio::test]
    async fn publish_event_warning_returns_logged_with_its_note() {
        // Act
        let actual = logged_event(EventType::Warning, "SecretNotFound", "No Secret.").await;

        // Assert
        assert_eq!(
            actual[0],
            r#"WARN No Secret. tor_operator.event.reason="SecretNotFound""#
        );
    }
}
