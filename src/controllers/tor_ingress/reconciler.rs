use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use k8s_openapi::{api::autoscaling::v2::HorizontalPodAutoscaler, jiff::Timestamp};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
    controller::Context,
    crd::{TorIngress, TorIngressStatus},
    generate::{
        generate_horizontal_pod_autoscaler, generate_onion_balance, generate_onion_service,
        generate_onion_service_onion_key,
    },
    outcome::onion_service_onion_keys_outcome,
    state::{Applied, State},
};
use crate::{
    Result,
    controllers::{
        onion_balance::OnionBalance,
        onion_key::{OnionKey, onion_key_outcome},
        onion_service::OnionService,
    },
    kubernetes::{
        Annotations, Api, ConditionsExt, Failure, Labels, Object, Problem, ReadyEvent,
        Resource as KubernetesResource, publish_event,
    },
};

#[expect(
    clippy::too_many_lines,
    reason = "applies every child in sequence; kept flat on purpose"
)]
#[tracing::instrument(skip_all)]
pub(super) async fn reconciler(object: Arc<TorIngress>, ctx: Arc<Context>) -> Result<Action> {
    let _timer = ctx
        .metrics
        .count_and_measure(TorIngress::APP_KUBERNETES_IO_COMPONENT_VALUE);
    tracing::info!("reconciling");

    let namespace = object.try_namespace()?;

    let annotations = Annotations::new();
    let labels = object.try_labels()?;

    let applied: Result<_, Failure> = async {
        // OnionBalance OnionKey
        let onion_balance_onion_key = reconcile_onion_balance_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            ),
            &object,
        )
        .await?;

        // OnionService OnionKeys
        let (onion_service_onion_keys, deprecated_onion_service_onion_keys) =
            reconcile_onion_service_onion_keys(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
            )
            .await?;

        let (onion_balance, onion_services) = if let Ok(onion_balance_onion_key) =
            &onion_balance_onion_key
            && let Ok(onion_service_onion_keys) = &onion_service_onion_keys
        {
            // OnionService OnionKeys: deletion
            reconcile_deprecated_onion_service_onion_keys(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                deprecated_onion_service_onion_keys,
            )
            .await?;

            // OnionServices
            let onion_services = reconcile_onion_services(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                onion_balance_onion_key,
            )
            .await?;

            // OnionBalance
            let onion_balance = reconcile_onion_balance(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), &namespace),
                    ctx.metrics.clone(),
                ),
                &object,
                &annotations,
                &labels,
                onion_service_onion_keys,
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

            (onion_balance, onion_services)
        } else {
            let onion_services = Api::<OnionService>::new(
                kube::Api::namespaced(ctx.client.clone(), &namespace),
                ctx.metrics.clone(),
            )
            .list(object.as_ref())
            .await
            .inspect_err(|error| tracing::warn!(%error, "failed to list the onion services"))
            .map_or(Vec::new(), |onion_services| onion_services.items);

            (None, onion_services)
        };

        Ok(Applied {
            onion_balance,
            onion_balance_onion_key,
            onion_service_onion_keys,
            onion_services,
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

    // TorIngress
    let state = State { applied };

    let reported = state.applied.as_ref().is_err_and(|failure| {
        failure.is_reported(object.status_conditions(), object.meta().generation)
    });

    if !reported {
        reconcile_tor_ingress(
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

async fn reconcile_onion_balance_onion_key(
    api: &Api<OnionKey>,
    object: &TorIngress,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(&object.onion_balance_onion_key_name())
        .await
        .map_err(|error| Failure::new("OnionKey", &object.onion_balance_onion_key_name(), error))?;

    Ok(onion_key_outcome(
        &object.onion_balance_onion_key_name(),
        onion_key,
    ))
}

async fn reconcile_onion_service_onion_keys(
    api: &Api<OnionKey>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<(Result<HashMap<i32, OnionKey>, Problem>, Vec<OnionKey>), Failure> {
    let failed = |error| Failure::for_all("OnionKeys", error);
    let onion_keys = (0..object.onion_service_replicas())
        .map(|instance| {
            generate_onion_service_onion_key(object, annotations, labels, instance)
                .map(|key| (instance, key))
        })
        .collect::<Result<HashMap<_, _>>>()
        .map_err(failed)?;
    let (onion_keys, deprecated) = api.update(object, onion_keys).await.map_err(failed)?;

    let ordered: Vec<_> = onion_keys
        .iter()
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .cloned()
        .collect();

    Ok((
        onion_service_onion_keys_outcome(&ordered).map(|()| onion_keys),
        deprecated,
    ))
}

async fn reconcile_deprecated_onion_service_onion_keys(
    api: &Api<OnionKey>,
    object: &TorIngress,
    deprecated: Vec<OnionKey>,
) -> Result<(), Failure> {
    api.delete_many(object, deprecated)
        .await
        .map_err(|error| Failure::for_all("OnionKeys", error))
}

async fn reconcile_onion_services(
    api: &Api<OnionService>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    onion_balance_onion_key: &OnionKey,
) -> Result<Vec<OnionService>, Failure> {
    let failed = |error| Failure::for_all("OnionServices", error);
    let onion_services = (0..object.onion_service_replicas())
        .map(|instance| {
            generate_onion_service(
                object,
                annotations,
                labels,
                onion_balance_onion_key,
                instance,
            )
            .map(|svc| (instance, svc))
        })
        .collect::<Result<HashMap<_, _>>>()
        .map_err(failed)?;
    let onion_services = api.sync(object, onion_services).await.map_err(failed)?;
    Ok(onion_services
        .into_iter()
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect())
}

async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    object: &TorIngress,
    annotations: &Annotations,
    labels: &Labels,
    onion_service_onion_keys: &HashMap<i32, OnionKey>,
) -> Result<Option<OnionBalance>, Failure> {
    let failed = |error| Failure::new("OnionBalance", &object.onion_balance_name(), error);
    let onion_balance =
        generate_onion_balance(object, annotations, labels, onion_service_onion_keys)
            .map_err(failed)?;
    let mut onion_balances = api
        .sync(object, [((), onion_balance)].into())
        .await
        .map_err(failed)?;
    Ok(onion_balances.remove(&()))
}

async fn reconcile_horizontal_pod_autoscaler(
    api: &Api<HorizontalPodAutoscaler>,
    object: &TorIngress,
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
    let resources: HashMap<(), _> = if let Some(horizontal_pod_autoscaler) =
        generate_horizontal_pod_autoscaler(object, annotations, labels).map_err(failed)?
    {
        let mut map = HashMap::with_capacity(1);
        map.insert((), horizontal_pod_autoscaler);
        map
    } else {
        HashMap::new()
    };

    api.sync(object, resources).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_tor_ingress(
    api: &Api<TorIngress>,
    recorder: &Recorder,
    object: &TorIngress,
    state: &State,
) -> Result<()> {
    let previous = object.status_conditions();

    let (available_replicas, replicas) = match &state.applied {
        Ok(applied) => (
            i32::try_from(applied.available_onion_services())
                .expect("onion service count cannot realistically exceed i32::MAX"),
            i32::try_from(applied.onion_services.len())
                .expect("onion service count cannot realistically exceed i32::MAX"),
        ),
        Err(_) => object.status.as_ref().map_or((0, 0), |status| {
            (status.available_replicas, status.replicas)
        }),
    };

    let status = TorIngressStatus {
        available_replicas,
        conditions: previous.merge_from(&state.conditions(object, Timestamp::now())),
        hostname: if let Ok(Applied {
            onion_balance_onion_key: Ok(onion_key),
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
        label_selector: object.try_label_selector::<OnionService>()?,
        observed_generation: object.meta().generation,
        replicas,
    };

    api.update_status(object, &status).await?;

    if let Some(event) = ReadyEvent::between(previous, &status.conditions) {
        publish_event(recorder, object, &event.into()).await;
    }

    Ok(())
}
