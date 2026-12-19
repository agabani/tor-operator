use std::sync::Arc;

use k8s_openapi::{api::core::v1::Secret, jiff::Timestamp};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
    controller::Context,
    crd::{OnionKey, OnionKeyStatus},
    error::SecretError,
    event::KeyEvent,
    generate::{SecretChange, generate_secret},
    state::State,
};
use crate::{
    Result,
    kubernetes::{
        Annotations, Api, ConditionsExt, Failure, Labels, Object, ReadyEvent,
        Resource as KubernetesResource, publish_event,
    },
    tor::Hostname,
};

#[tracing::instrument(skip_all)]
pub(super) async fn reconciler(object: Arc<OnionKey>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(OnionKey::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let annotations = Annotations::new();
    let labels = object.try_labels()?;

    let applied: Result<_, Failure> = async {
        // Secret
        let hostname = reconcile_secret(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
                ctx.metrics.clone(),
            ),
            &ctx.recorder,
            &object,
            &annotations,
            &labels,
        )
        .await?;

        Ok(hostname)
    }
    .await;

    let hostname = match applied {
        Ok(hostname) => Ok(hostname),
        Err(failure) => {
            if failure.is_transient() && !ctx.error_backoff.should_report(object.as_ref()) {
                return Err(failure.error);
            }

            Err(failure)
        }
    };

    // OnionKey
    let state = State { hostname };

    let reported = state.hostname.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
                ctx.metrics.clone(),
            ),
            &ctx.recorder,
            &object,
            &state,
        )
        .await?;
    }

    if let Err(failure) = state.hostname {
        return Err(failure.error);
    }

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_secret(
    api: &Api<Secret>,
    recorder: &Recorder,
    object: &OnionKey,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<Result<Hostname, SecretError>, Failure> {
    let failed = |error| Failure::new("Secret", object.secret_name(), error);

    let secret = api.get_opt(object.secret_name()).await.map_err(failed)?;

    let (hostname, change) =
        match generate_secret(object, secret.as_ref(), annotations, labels).map_err(failed)? {
            Ok(result) => result,
            Err(error) => return Ok(Err(error)),
        };

    let (secret, cause) = match change {
        Some(SecretChange::Generated(secret, cause)) => (secret, Some(cause)),
        Some(SecretChange::Updated(secret)) => (secret, None),
        None => return Ok(Ok(hostname)),
    };

    api.sync(object, [((), secret)].into())
        .await
        .map_err(failed)?;

    if let Some(cause) = cause {
        publish_event(recorder, object, &KeyEvent::new(object, &cause).into()).await;
    }

    Ok(Ok(hostname))
}

async fn reconcile_onion_key(
    api: &Api<OnionKey>,
    recorder: &Recorder,
    object: &OnionKey,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let status = OnionKeyStatus {
        auto_generated: object.auto_generate(),
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: match &state.hostname {
            Ok(Ok(hostname)) => Some(hostname.clone()),
            Ok(Err(_)) | Err(_) => None,
        },
        observed_generation: object.meta().generation,
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, time::Duration};

    use hyper::{Method, StatusCode};
    use k8s_openapi::ByteString;
    use kube::core::ObjectMeta;
    use opentelemetry_sdk::metrics::SdkMeterProvider;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret, controller::Config},
        kubernetes::{ApiServer, ready_condition},
        telemetry::metrics::Metrics,
    };

    const EVENTS: &str = "/apis/events.k8s.io/v1/namespaces/shop/events?";
    const ONION_KEY_STATUS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys/web/status?&fieldManager=tor-operator";
    const SECRET: &str = "/api/v1/namespaces/shop/secrets/web-key";
    const SECRET_APPLY: &str =
        "/api/v1/namespaces/shop/secrets/web-key?&force=true&fieldManager=tor-operator";
    const SECRETS_OWNED: &str = "/api/v1/namespaces/shop/secrets?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11";

    fn context(client: kube::Client) -> Arc<Context> {
        Arc::new(Context::new(
            client,
            Config {},
            Metrics::new(&SdkMeterProvider::default()),
        ))
    }

    fn fixture(name: &str) -> ByteString {
        ByteString(std::fs::read(format!("./tests/fixtures/hidden_service/{name}")).unwrap())
    }

    fn onion_key(auto_generate: bool) -> Arc<OnionKey> {
        Arc::new(OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("web".into()),
                namespace: Some("shop".into()),
                uid: Some("4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        })
    }

    fn valid_secret(object: &OnionKey) -> Value {
        serde_json::to_value(Secret {
            data: Some(BTreeMap::from([
                ("hostname".into(), fixture("hostname")),
                (
                    "hs_ed25519_public_key".into(),
                    fixture("hs_ed25519_public_key"),
                ),
                (
                    "hs_ed25519_secret_key".into(),
                    fixture("hs_ed25519_secret_key"),
                ),
            ])),
            metadata: ObjectMeta {
                labels: Some(object.try_labels().unwrap().into()),
                name: Some("web-key".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    }

    #[tokio::test]
    async fn reconciler_auto_generate_valid_secret_returns_ready_without_changing_it() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_key(true);
        let secret = valid_secret(&object);

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server.ok(Method::GET, SECRET, &secret).await;
                let status = api_server
                    .patch_status(ONION_KEY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        let hostname = String::from_utf8(fixture("hostname").0).unwrap();
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(status["status"]["hostname"], hostname.trim());
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_auto_generate_without_secret_returns_ready_with_a_new_key() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_key(true);

        // Act
        let (actual, (secret, key_event, status, ready_event)) =
            tokio::join!(reconciler(onion_key(true), Arc::clone(&ctx)), async {
                api_server
                    .error(Method::GET, SECRET, StatusCode::NOT_FOUND)
                    .await;
                api_server
                    .error(Method::GET, SECRET, StatusCode::NOT_FOUND)
                    .await;
                let secret = api_server.echo(Method::PATCH, SECRET_APPLY).await;
                api_server.list(SECRETS_OWNED, &[&secret]).await;
                let key_event = api_server.echo(Method::POST, EVENTS).await;
                let status = api_server
                    .patch_status(ONION_KEY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (secret, key_event, status, ready_event)
            });

        // Assert
        let secret: Secret = serde_json::from_value(secret).unwrap();
        let hostname = String::from_utf8(secret.data.unwrap()["hostname"].0.clone()).unwrap();
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(key_event["reason"], "KeyGenerated");
        assert_eq!(status["status"]["hostname"], hostname.trim());
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_api_error_reported_returns_error_with_reconcile_error_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_key(true);
        ctx.error_backoff.next_delay(object.as_ref());
        ctx.error_backoff.next_delay(object.as_ref());

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, SECRET, StatusCode::INTERNAL_SERVER_ERROR)
                    .await;
                let status = api_server
                    .patch_status(ONION_KEY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        assert!(actual.is_err());
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("ReconcileError"))
        );
        assert_eq!(status["status"]["hostname"], Value::Null);
        assert_eq!(
            (&ready_event["type"], &ready_event["reason"]),
            (&json!("Warning"), &json!("ReconcileError"))
        );
    }

    #[tokio::test]
    async fn reconciler_api_error_unreported_returns_error_without_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_key(true);

        // Act
        let (actual, ()) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(Method::GET, SECRET, StatusCode::INTERNAL_SERVER_ERROR)
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert!(actual.is_err());
    }

    #[tokio::test]
    async fn reconciler_valid_secret_returns_ready_without_changing_it() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_key(false);
        let secret = valid_secret(&object);

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server.ok(Method::GET, SECRET, &secret).await;
                let status = api_server
                    .patch_status(ONION_KEY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        let hostname = String::from_utf8(fixture("hostname").0).unwrap();
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(status["status"]["hostname"], hostname.trim());
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_without_secret_returns_secret_not_found_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_key(false);

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, SECRET, StatusCode::NOT_FOUND)
                    .await;
                let status = api_server
                    .patch_status(ONION_KEY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_secs(5)));
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("SecretNotFound"))
        );
        assert_eq!(
            (&ready_event["type"], &ready_event["reason"]),
            (&json!("Warning"), &json!("SecretNotFound"))
        );
    }
}
