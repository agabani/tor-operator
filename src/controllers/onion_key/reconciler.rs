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
                kube::Api::namespaced(ctx.client.clone(), &namespace),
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
                kube::Api::namespaced(ctx.client.clone(), &namespace),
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
    let failed = |error| Failure::new("Secret", &object.secret_name(), error);

    let secret = api.get_opt(&object.secret_name()).await.map_err(failed)?;

    let (hostname, change) =
        match generate_secret(object, secret.as_ref(), annotations, labels).map_err(failed)? {
            Ok(result) => result,
            Err(error) => return Ok(Err(error)),
        };

    if let Some(SecretChange::Generated(secret, _) | SecretChange::Updated(secret)) = &change {
        api.sync(object, [((), secret.clone())].into())
            .await
            .map_err(failed)?;
    }

    if let Some(SecretChange::Generated(_, cause)) = &change {
        publish_event(recorder, object, &KeyEvent::new(object, cause).into()).await;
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
            Ok(Ok(hostname)) => Some(hostname.to_string()),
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
