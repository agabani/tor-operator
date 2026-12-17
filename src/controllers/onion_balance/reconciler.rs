use std::sync::Arc;

use k8s_openapi::{
    api::{apps::v1::Deployment, core::v1::ConfigMap},
    jiff::Timestamp,
};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
    controller::{Config, Context},
    crd::{OnionBalance, OnionBalanceStatus},
    generate::{generate_config_map, generate_config_yaml, generate_deployment, generate_torrc},
    state::{Applied, State},
};
use crate::{
    Result,
    controllers::onion_key::{OnionKey, onion_key_outcome},
    kubernetes::{
        Annotations, Api, ConditionsExt, Failure, Labels, Object, Problem, ReadyEvent,
        Resource as KubernetesResource, SelectorLabels, publish_event,
    },
    tor::{ConfigYaml, Torrc},
};

#[expect(
    clippy::too_many_lines,
    reason = "applies every child in sequence; kept flat on purpose"
)]
#[tracing::instrument(skip_all)]
pub(super) async fn reconciler(object: Arc<OnionBalance>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(OnionBalance::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let config_yaml = generate_config_yaml(&object);
    let torrc = generate_torrc(&object);

    let labels = object.try_labels()?;
    let selector_labels = object.try_selector_labels()?;

    let applied: Result<_, Failure> = async {
        // OnionKey
        let onion_key = reconcile_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            ),
            &object,
        )
        .await?;

        let deployment = if let Ok(onion_key) = &onion_key
            && let Ok(torrc) = &torrc
        {
            let annotations = Annotations::new()
                .add(&config_yaml)
                .add_opt(onion_key.hostname().as_ref())
                .add(torrc);

            // ConfigMap
            reconcile_config_map(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                torrc,
                &config_yaml,
            )
            .await?;

            // Deployment
            reconcile_deployment(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &ctx.config,
                &object,
                &annotations,
                &labels,
                &selector_labels,
                onion_key,
            )
            .await?
        } else {
            Api::<Deployment>::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            )
            .get_opt(&object.deployment_name())
            .await
            .inspect_err(|error| tracing::warn!(%error, "failed to read the deployment"))
            .ok()
            .flatten()
        };

        Ok(Applied {
            deployment,
            onion_key,
        })
    }
    .await;

    let applied = match applied {
        Ok(applied) => Ok(applied),
        Err(failure) => {
            if failure.is_transient() && !ctx.error_backoff.should_report(object.as_ref()) {
                return Err(failure.error);
            }

            Err(failure)
        }
    };

    // OnionBalance
    let state = State {
        applied,
        torrc: torrc.map(|_| ()),
    };

    let reported = state.applied.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_onion_balance(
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

    if let Err(failure) = state.applied {
        return Err(failure.error);
    }

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_onion_key(
    api: &Api<OnionKey>,
    object: &OnionBalance,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(&object.onion_key_name())
        .await
        .map_err(|error| Failure::new("OnionKey", &object.onion_key_name(), error))?;

    Ok(onion_key_outcome(&object.onion_key_name(), onion_key))
}

async fn reconcile_config_map(
    api: &Api<ConfigMap>,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("ConfigMap", &object.config_map_name(), error);
    let config_map =
        generate_config_map(object, annotations, labels, torrc, config_yaml).map_err(failed)?;
    api.sync(object, [((), config_map)].into())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
) -> Result<Option<Deployment>, Failure> {
    let failed = |error| Failure::new("Deployment", &object.deployment_name(), error);
    let deployment = generate_deployment(
        object,
        config,
        annotations,
        labels,
        selector_labels,
        onion_key,
    )
    .map_err(failed)?;
    let mut deployments = api
        .sync(object, [((), deployment)].into())
        .await
        .map_err(failed)?;
    Ok(deployments.remove(&()))
}

async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    recorder: &Recorder,
    object: &OnionBalance,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let status = OnionBalanceStatus {
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: if let Ok(Applied {
            onion_key: Ok(onion_key),
            ..
        }) = &state.applied
        {
            onion_key.hostname().as_ref().map(ToString::to_string)
        } else {
            object
                .status
                .as_ref()
                .and_then(|status| status.hostname.clone())
        },
        observed_generation: object.meta().generation,
        onion_services: i32::try_from(object.spec.onion_services.len())
            .expect("onion_services count cannot realistically exceed i32::MAX"),
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}
