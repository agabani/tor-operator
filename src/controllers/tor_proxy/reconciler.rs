use std::sync::Arc;

use k8s_openapi::{
    api::{
        apps::v1::Deployment,
        autoscaling::v2::HorizontalPodAutoscaler,
        core::v1::{ConfigMap, Service},
    },
    jiff::Timestamp,
};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
    controller::{Config, Context},
    crd::{TorProxy, TorProxyStatus},
    generate::{
        generate_config_map, generate_deployment, generate_horizontal_pod_autoscaler,
        generate_service, generate_torrc,
    },
    state::{PortError, State},
};
use crate::{
    Result,
    kubernetes::{
        Annotations, Api, ConditionsExt, Failure, Labels, Object, ReadyEvent,
        Resource as KubernetesResource, SelectorLabels, publish_event,
    },
    tor::Torrc,
};

#[expect(
    clippy::too_many_lines,
    reason = "applies every child in sequence; kept flat on purpose"
)]
#[tracing::instrument(skip_all)]
pub(super) async fn reconciler(object: Arc<TorProxy>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(TorProxy::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let torrc = generate_torrc(&object);

    let labels = object.try_labels()?;
    let selector_labels = object.try_selector_labels()?;

    let port = if object.service_ports_http_tunnel().is_empty()
        && object.service_ports_socks().is_empty()
    {
        Err(PortError::NotFound)
    } else {
        Ok(())
    };

    let deployment = if port.is_ok()
        && let Ok(torrc) = &torrc
    {
        let annotations = Annotations::new().add(torrc);

        let applied: Result<_, Failure> = async {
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
            )
            .await?;

            // Deployment
            let deployment = reconcile_deployment(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &ctx.config,
                &object,
                &annotations,
                &labels,
                &selector_labels,
            )
            .await?;

            // HorizontalPodAutoscaler
            reconcile_horizontal_pod_autoscaler(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
            )
            .await?;

            // Service
            reconcile_service(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                &selector_labels,
            )
            .await?;

            Ok(deployment)
        }
        .await;

        match applied {
            Ok(deployment) => Ok(deployment),
            Err(failure) => {
                if failure.is_transient() && !ctx.error_backoff.should_report(object.as_ref()) {
                    return Err(failure.error);
                }

                Err(failure)
            }
        }
    } else {
        Ok(Api::<Deployment>::new(
            kube::Api::namespaced(ctx.client.clone(), &namespace),
            ctx.metrics.clone(),
        )
        .get_opt(&object.deployment_name())
        .await
        .inspect_err(|error| tracing::warn!(%error, "failed to read the deployment"))
        .ok()
        .flatten())
    };

    // TorProxy
    let state = State {
        deployment,
        port,
        torrc: torrc.map(|_| ()),
    };

    let reported = state.deployment.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_tor_proxy(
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

    if let Err(failure) = state.deployment {
        return Err(failure.error);
    }

    ctx.error_backoff.reset(object.as_ref());

    tracing::info!("reconciled");

    Ok(state.action())
}

async fn reconcile_config_map(
    api: &Api<ConfigMap>,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("ConfigMap", &object.config_map_name(), error);
    let config_map = generate_config_map(object, annotations, labels, torrc).map_err(failed)?;
    api.sync(object, [((), config_map)].into())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<Option<Deployment>, Failure> {
    let failed = |error| Failure::new("Deployment", &object.deployment_name(), error);
    let deployment = generate_deployment(object, config, annotations, labels, selector_labels)
        .map_err(failed)?;
    let mut deployments = api
        .sync(object, [((), deployment)].into())
        .await
        .map_err(failed)?;
    Ok(deployments.remove(&()))
}

async fn reconcile_horizontal_pod_autoscaler(
    api: &Api<HorizontalPodAutoscaler>,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<(), Failure> {
    let failed = |error| {
        Failure::new(
            "HorizontalPodAutoscaler",
            &object.horizontal_pod_autoscaler_name(),
            error,
        )
    };
    let horizontal_pod_autoscaler =
        generate_horizontal_pod_autoscaler(object, annotations, labels).map_err(failed)?;
    api.sync(
        object,
        horizontal_pod_autoscaler
            .into_iter()
            .map(|horizontal_pod_autoscaler| ((), horizontal_pod_autoscaler))
            .collect(),
    )
    .await
    .map_err(failed)?;
    Ok(())
}

async fn reconcile_service(
    api: &Api<Service>,
    object: &TorProxy,
    annotations: &Annotations,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("Service", &object.service_name(), error);
    let service = generate_service(object, annotations, labels, selector_labels).map_err(failed)?;
    api.sync(object, [((), service)].into())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_tor_proxy(
    api: &Api<TorProxy>,
    recorder: &Recorder,
    object: &TorProxy,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let (available_replicas, replicas) = match &state.deployment {
        Ok(deployment) => {
            let status = deployment
                .as_ref()
                .and_then(|deployment| deployment.status.as_ref());
            (
                status
                    .and_then(|status| status.available_replicas)
                    .unwrap_or(0),
                status.and_then(|status| status.replicas).unwrap_or(0),
            )
        }
        Err(_) => object.status.as_ref().map_or((0, 0), |status| {
            (status.available_replicas, status.replicas)
        }),
    };

    let status = TorProxyStatus {
        available_replicas,
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: if state.deployment.is_ok() && state.port.is_ok() && state.torrc.is_ok() {
            Some(object.service_name().into())
        } else {
            object
                .status
                .as_ref()
                .and_then(|status| status.hostname.clone())
        },
        label_selector: object.try_label_selector::<TorProxy>()?,
        observed_generation: object.meta().generation,
        replicas,
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}
