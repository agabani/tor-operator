use std::sync::Arc;

use k8s_openapi::{api::autoscaling::v2::HorizontalPodAutoscaler, jiff::Timestamp};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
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
        onion_balance::{MAX_ONION_SERVICES, OnionBalance, too_many_onion_services},
        onion_key::{OnionKey, onion_key_outcome},
        onion_service::OnionService,
    },
    kubernetes::{
        Api, ConditionsExt, Context, Failure, KubernetesResource, Labels, Object, Problem,
        REQUEUE_APPLIED, Readiness, ReadyEvent, log_read_failure, publish_event,
    },
};

pub(super) async fn reconciler(object: Arc<TorIngress>, ctx: Arc<Context>) -> Result<Action> {
    let namespace = object.try_namespace()?;

    let labels = object.try_labels()?;

    let spec = validate_spec(&object);

    let applied: Result<_, Failure> = async {
        let onion_balance_onion_key =
            reconcile_onion_balance_onion_key(&ctx.api(namespace), &object).await?;

        if spec.is_err() {
            let onion_services = ctx
                .api::<OnionService>(namespace)
                .list(object.as_ref())
                .await
                .inspect_err(log_read_failure::<OnionService>)
                .map_or(Vec::new(), |onion_services| onion_services.items);

            return Ok(Applied {
                onion_balance: None,
                onion_balance_onion_key,
                onion_service_onion_keys: Ok(()),
                onion_services,
            });
        }

        reconcile_horizontal_pod_autoscaler(&ctx.api(namespace), &object, &labels).await?;

        let (onion_service_onion_keys, deprecated_onion_service_onion_keys) =
            reconcile_onion_service_onion_keys(&ctx.api(namespace), &object, &labels).await?;

        let (onion_services, stale_onion_services) = reconcile_onion_services(
            &ctx.api(namespace),
            &object,
            &labels,
            onion_balance_onion_key.as_ref().ok(),
        )
        .await?;

        let any_ready = onion_service_onion_keys
            .iter()
            .any(|onion_key| onion_key.readiness() == Readiness::Ready);

        let onion_balance = if any_ready {
            // Not only the ready ones: a changed OnionKey keeps its address until it is observed.
            let published_onion_service_onion_keys: Vec<_> = onion_service_onion_keys
                .iter()
                .filter(|onion_key| onion_key.hostname().is_some())
                .collect();
            reconcile_onion_balance(
                &ctx.api(namespace),
                &object,
                &labels,
                &published_onion_service_onion_keys,
            )
            .await?
        } else {
            ctx.api::<OnionBalance>(namespace)
                .get_opt(object.onion_balance_name())
                .await
                .inspect_err(log_read_failure::<OnionBalance>)
                .ok()
                .flatten()
        };

        // Once the OnionBalance no longer lists them, and the OnionServices before their
        // OnionKeys, which they would otherwise miss.
        if any_ready {
            reconcile_stale_onion_services(&ctx.api(namespace), &object, stale_onion_services)
                .await?;

            reconcile_deprecated_onion_service_onion_keys(
                &ctx.api(namespace),
                &object,
                deprecated_onion_service_onion_keys,
            )
            .await?;
        }

        Ok(Applied {
            onion_balance,
            onion_balance_onion_key,
            onion_service_onion_keys: onion_service_onion_keys_outcome(&onion_service_onion_keys),
            onion_services,
        })
    }
    .await;

    let state = State { applied, spec };

    if state
        .applied
        .as_ref()
        .err()
        .is_none_or(|failure| ctx.should_report(object.as_ref(), failure))
    {
        reconcile_tor_ingress(&ctx.api(namespace), &ctx.recorder, &object, &state).await?;
    }

    ctx.finish(object.as_ref(), state.applied)?;

    Ok(Action::requeue(REQUEUE_APPLIED))
}

/// Whether the spec asks for something the `OnionServices` can serve, which the schema checks
/// for a `TorIngress` stored before it did.
fn validate_spec(object: &TorIngress) -> Result<(), Problem> {
    if object.onion_service_replicas() > i32::from(MAX_ONION_SERVICES) {
        return Err(too_many_onion_services("spec.onionService.replicas"));
    }

    Ok(())
}

async fn reconcile_onion_balance_onion_key(
    api: &Api<OnionKey>,
    object: &TorIngress,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(object.onion_balance_onion_key_name())
        .await
        .map_err(|error| api.failure(object.onion_balance_onion_key_name(), error))?;

    Ok(onion_key_outcome(
        object.onion_balance_onion_key_name(),
        onion_key,
    ))
}

async fn reconcile_horizontal_pod_autoscaler(
    api: &Api<HorizontalPodAutoscaler>,
    object: &TorIngress,
    labels: &Labels,
) -> Result<(), Failure> {
    let failed = |error| api.failure(object.horizontal_pod_autoscaler_name(), error);
    let horizontal_pod_autoscaler = generate_horizontal_pod_autoscaler(object, labels);
    api.sync(object, horizontal_pod_autoscaler.into_iter().collect())
        .await
        .map_err(failed)?;
    Ok(())
}

/// Applies an `OnionKey` for each `OnionService`, and returns them and the ones no longer needed.
/// Of those, deletes the ones that hold the Secret of a new one, which would wait for it forever.
async fn reconcile_onion_service_onion_keys(
    api: &Api<OnionKey>,
    object: &TorIngress,
    labels: &Labels,
) -> Result<(Vec<OnionKey>, Vec<OnionKey>), Failure> {
    let onion_keys = (0..object.onion_service_replicas())
        .map(|instance| generate_onion_service_onion_key(object, labels, instance))
        .collect();
    let failed = |error| api.failure_for_all(error);
    let (applied, others) = api.update(object, onion_keys).await.map_err(failed)?;

    let (replaced, deprecated) = others.into_iter().partition(|other| {
        applied
            .iter()
            .any(|onion_key| onion_key.secret_name() == other.secret_name())
    });
    api.delete_many(object, replaced).await.map_err(failed)?;

    Ok((applied, deprecated))
}

/// Applies the `OnionServices` once the `OnionBalance`'s `OnionKey` is ready, which they publish
/// under, and returns those there are and those no longer needed. Until then, those there are
/// keep serving as they are.
async fn reconcile_onion_services(
    api: &Api<OnionService>,
    object: &TorIngress,
    labels: &Labels,
    onion_balance_onion_key: Option<&OnionKey>,
) -> Result<(Vec<OnionService>, Vec<OnionService>), Failure> {
    let failed = |error| api.failure_for_all(error);
    let onion_services = match onion_balance_onion_key {
        Some(onion_balance_onion_key) => (0..object.onion_service_replicas())
            .map(|instance| {
                generate_onion_service(object, labels, onion_balance_onion_key, instance)
            })
            .collect::<Result<_>>()
            .map_err(failed)?,
        None => Vec::new(),
    };
    let (applied, others) = api.update(object, onion_services).await.map_err(failed)?;

    let names: Vec<_> = (0..object.onion_service_replicas())
        .map(|instance| object.onion_service_name(instance))
        .collect();
    let (kept, stale) = others.into_iter().partition(|onion_service| {
        names
            .iter()
            .any(|name| Some(name.as_str()) == onion_service.metadata.name.as_deref())
    });

    Ok((applied.into_iter().chain(kept).collect(), stale))
}

/// Applies the `OnionBalance` with the `OnionServices` of `onion_service_onion_keys`.
async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    object: &TorIngress,
    labels: &Labels,
    onion_service_onion_keys: &[&OnionKey],
) -> Result<Option<OnionBalance>, Failure> {
    let failed = |error| api.failure(object.onion_balance_name(), error);
    let onion_balance =
        generate_onion_balance(object, labels, onion_service_onion_keys).map_err(failed)?;
    let mut onion_balances = api
        .sync(object, vec![onion_balance])
        .await
        .map_err(failed)?;
    Ok(onion_balances.pop())
}

async fn reconcile_stale_onion_services(
    api: &Api<OnionService>,
    object: &TorIngress,
    stale: Vec<OnionService>,
) -> Result<(), Failure> {
    api.delete_many(object, stale)
        .await
        .map_err(|error| api.failure_for_all(error))
}

async fn reconcile_deprecated_onion_service_onion_keys(
    api: &Api<OnionKey>,
    object: &TorIngress,
    deprecated: Vec<OnionKey>,
) -> Result<(), Failure> {
    api.delete_many(object, deprecated)
        .await
        .map_err(|error| api.failure_for_all(error))
}

async fn reconcile_tor_ingress(
    api: &Api<TorIngress>,
    recorder: &Recorder,
    object: &TorIngress,
    state: &State,
) -> Result<()> {
    let previous = object.conditions();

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
            onion_key.hostname().map(ToString::to_string)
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use http::{Method, StatusCode};
    use kube::core::ObjectMeta;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        controllers::tor_ingress::crd::{
            TorIngressSpec, TorIngressSpecHorizontalPodAutoscaler, TorIngressSpecOnionBalance,
            TorIngressSpecOnionBalanceOnionKey, TorIngressSpecOnionService,
            TorIngressSpecOnionServiceOnionKey, TorIngressSpecOnionServiceOnionKeySecret,
            TorIngressSpecOnionServicePort,
        },
        kubernetes::{ApiServer, ready_condition},
        telemetry::TestMetrics,
    };

    const EVENTS: &str = "/apis/events.k8s.io/v1/namespaces/shop/events?";
    const HORIZONTAL_POD_AUTOSCALER: &str =
        "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers/shop";
    const HORIZONTAL_POD_AUTOSCALER_APPLY: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers/shop?&force=true&fieldManager=tor-operator";
    const HORIZONTAL_POD_AUTOSCALERS_OWNED: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D5d8e2f4a-1b7c-4e9d-8a3f-6c5b4a3d2e1f";
    const ONION_BALANCE: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionbalances/shop";
    const ONION_BALANCE_APPLY: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionbalances/shop?&force=true&fieldManager=tor-operator";
    const ONION_BALANCE_ONION_KEY: &str =
        "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys/shop-balance";
    const ONION_BALANCES_OWNED: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionbalances?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D5d8e2f4a-1b7c-4e9d-8a3f-6c5b4a3d2e1f";
    const ONION_KEYS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys";
    const ONION_KEYS_OWNED: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D5d8e2f4a-1b7c-4e9d-8a3f-6c5b4a3d2e1f";
    const ONION_SERVICES: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionservices";
    const ONION_SERVICES_OWNED: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionservices?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D5d8e2f4a-1b7c-4e9d-8a3f-6c5b4a3d2e1f";
    const TOR_INGRESS_STATUS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/toringresses/shop/status?&fieldManager=tor-operator";

    #[expect(
        clippy::struct_field_names,
        reason = "each field is named after the kind it holds"
    )]
    struct Children {
        onion_balance: Value,
        onion_keys: Vec<Value>,
        onion_services: Vec<Value>,
    }

    /// Returns the URI that applies an instance of a kind.
    fn apply(kind: &str, instance: i32) -> String {
        format!("{kind}/shop-{instance}?&force=true&fieldManager=tor-operator")
    }

    fn context(client: kube::Client) -> Arc<Context> {
        Arc::new(Context::new(client, (), TestMetrics::new().metrics))
    }

    /// Runs a first reconcile of `object`, which creates every child, and
    /// returns the children and the status it wrote.
    async fn create(
        api_server: &mut ApiServer,
        ctx: &Arc<Context>,
        object: &Arc<TorIngress>,
    ) -> (Children, TorIngressStatus) {
        let (created, (children, status)) =
            tokio::join!(reconciler(Arc::clone(object), Arc::clone(ctx)), async {
                let children =
                    create_children(api_server, object.spec.onion_service.replicas).await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                api_server.echo(Method::POST, EVENTS).await;
                (children, status)
            });
        created.unwrap();
        (
            children,
            serde_json::from_value(status["status"].clone()).unwrap(),
        )
    }

    /// Answers a first reconcile's requests for its `OnionKey` and children,
    /// creating each child, and returns them as created and ready.
    async fn create_children(api_server: &mut ApiServer, replicas: i32) -> Children {
        let count = usize::try_from(replicas).unwrap();
        api_server
            .ok(
                Method::GET,
                ONION_BALANCE_ONION_KEY,
                &onion_balance_onion_key(),
            )
            .await;
        api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
        api_server.list(ONION_KEYS_OWNED, &[]).await;
        api_server
            .concurrent(count, |requests| {
                for instance in 0..replicas {
                    requests.error(
                        Method::GET,
                        &instance_uri(ONION_KEYS, instance),
                        StatusCode::NOT_FOUND,
                    );
                }
            })
            .await;
        let onion_keys = api_server
            .concurrent(count, |requests| {
                (0..replicas)
            .map(|instance| {
                requests.echo_with_status(&apply(ONION_KEYS, instance), ready_status(json!({ "autoGenerated": true, "hostname": format!("instance-{instance}.onion"), "keyId": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08" })))
            })
            .collect::<Vec<_>>()
            })
            .await;
        api_server.list(ONION_SERVICES_OWNED, &[]).await;
        api_server
            .concurrent(count, |requests| {
                for instance in 0..replicas {
                    requests.error(
                        Method::GET,
                        &instance_uri(ONION_SERVICES, instance),
                        StatusCode::NOT_FOUND,
                    );
                }
            })
            .await;
        let onion_services = api_server
            .concurrent(count, |requests| {
                (0..replicas)
                    .map(|instance| {
                        requests.echo_with_status(
                            &apply(ONION_SERVICES, instance),
                            ready_status(json!({})),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        api_server.list(ONION_BALANCES_OWNED, &[]).await;
        api_server
            .error(Method::GET, ONION_BALANCE, StatusCode::NOT_FOUND)
            .await;
        let onion_balance = api_server
            .echo_with_status(
                ONION_BALANCE_APPLY,
                ready_status(json!({ "hostname": "balance.onion", "onionServices": replicas })),
            )
            .await;
        Children {
            onion_balance,
            onion_keys: with_uids(onion_keys),
            onion_services: with_uids(onion_services),
        }
    }

    /// Returns the URI of an instance of a kind.
    fn instance_uri(kind: &str, instance: i32) -> String {
        format!("{kind}/shop-{instance}")
    }

    fn onion_balance_onion_key() -> Value {
        json!({
            "apiVersion": "tor.agabani.co.uk/v1",
            "kind": "OnionKey",
            "metadata": { "generation": 1, "name": "shop-balance", "namespace": "shop" },
            "spec": { "autoGenerate": true, "secret": { "name": "shop-balance" } },
            "status": ready_status(json!({
                "autoGenerated": true,
                "hostname": "balance.onion",
                "keyId": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            })),
        })
    }

    fn ready_status(mut status: Value) -> Value {
        status["conditions"] = json!([{
            "lastTransitionTime": "2026-01-01T00:00:00Z",
            "message": "Ready.",
            "observedGeneration": 1,
            "reason": "Ready",
            "status": "True",
            "type": "Ready",
        }]);
        status["observedGeneration"] = json!(1);
        status
    }

    fn tor_ingress(replicas: i32) -> Arc<TorIngress> {
        Arc::new(TorIngress {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("shop".into()),
                namespace: Some("shop".into()),
                uid: Some("5d8e2f4a-1b7c-4e9d-8a3f-6c5b4a3d2e1f".into()),
                ..Default::default()
            },
            spec: TorIngressSpec {
                onion_balance: TorIngressSpecOnionBalance {
                    onion_key: TorIngressSpecOnionBalanceOnionKey {
                        name: "shop-balance".into(),
                    },
                    ..Default::default()
                },
                onion_service: TorIngressSpecOnionService {
                    ports: vec![TorIngressSpecOnionServicePort {
                        target: "web:8080".into(),
                        virtport: 80,
                    }],
                    replicas,
                    ..Default::default()
                },
                ..Default::default()
            },
            status: None,
        })
    }

    /// Gives each object a uid of its own, as the API server does when it creates them.
    fn with_uids(objects: Vec<Value>) -> Vec<Value> {
        objects
            .into_iter()
            .enumerate()
            .map(|(index, mut object)| {
                object["metadata"]["uid"] = json!(format!("00000000-0000-4000-8000-{index:012}"));
                object
            })
            .collect()
    }

    #[tokio::test]
    async fn reconciler_api_error_returns_status_with_the_previous_hostname_and_replicas() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_ingress(1);
        Arc::make_mut(&mut object).status = Some(TorIngressStatus {
            available_replicas: 1,
            hostname: Some("example.onion".into()),
            replicas: 2,
            ..Default::default()
        });
        ctx.error_backoff.next_delay(object.as_ref());
        ctx.error_backoff.next_delay(object.as_ref());

        // Act
        let (_, actual) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
                .await;
            let status = api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.echo(Method::POST, EVENTS).await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        assert_eq!(
            (
                &actual["status"]["availableReplicas"],
                &actual["status"]["hostname"],
                &actual["status"]["replicas"]
            ),
            (&json!(1), &json!("example.onion"), &json!(2))
        );
    }

    #[tokio::test]
    async fn reconciler_api_error_unreported_returns_error_without_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(1);

        // Act
        let (actual, ()) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert!(actual.is_err());
    }

    #[tokio::test]
    async fn reconciler_one_pending_onion_key_returns_its_address_kept() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(2);
        let (children, _) = create(&mut api_server, &ctx, &object).await;
        let mut pending_onion_key = children.onion_keys[1].clone();
        pending_onion_key["metadata"]["generation"] = json!(2);
        let onion_keys = [&children.onion_keys[0], &pending_onion_key];

        // Act
        let (_, actual) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .ok(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    &onion_balance_onion_key(),
                )
                .await;
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server.list(ONION_KEYS_OWNED, &onion_keys).await;
            api_server
                .concurrent(2, |requests| {
                    for (instance, onion_key) in (0..).zip(onion_keys) {
                        requests.ok(Method::PATCH, &apply(ONION_KEYS, instance), onion_key);
                    }
                })
                .await;
            api_server
                .list(
                    ONION_SERVICES_OWNED,
                    &children.onion_services.iter().collect::<Vec<_>>(),
                )
                .await;
            api_server
                .concurrent(2, |requests| {
                    for (instance, onion_service) in (0..).zip(&children.onion_services) {
                        requests.ok(
                            Method::PATCH,
                            &apply(ONION_SERVICES, instance),
                            onion_service,
                        );
                    }
                })
                .await;
            api_server
                .list(ONION_BALANCES_OWNED, &[&children.onion_balance])
                .await;
            let onion_balance = api_server.echo(Method::PATCH, ONION_BALANCE_APPLY).await;
            api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.no_more_requests().await;
            onion_balance
        });

        // Assert
        assert_eq!(
            actual["spec"]["onionServices"],
            json!([
                { "onionKey": { "hostname": "instance-0.onion" } },
                { "onionKey": { "hostname": "instance-1.onion" } },
            ])
        );
    }

    #[tokio::test]
    async fn reconciler_one_rejected_concurrent_apply_returns_error_with_apply_rejected_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(2);

        // Act
        let (actual, (status, ready_event)) = tokio::join!(
            reconciler(Arc::clone(&object), ctx),
            async {
                api_server
                    .ok(
                        Method::GET,
                        ONION_BALANCE_ONION_KEY,
                        &onion_balance_onion_key(),
                    )
                    .await;
                api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
                api_server.list(ONION_KEYS_OWNED, &[]).await;
                api_server
                    .concurrent(2, |requests| {
                        for instance in 0..2 {
                            requests.error(
                                Method::GET,
                                &instance_uri(ONION_KEYS, instance),
                                StatusCode::NOT_FOUND,
                            );
                        }
                    })
                    .await;
                api_server
                    .concurrent(2, |requests| {
                        (0..2)
                            .map(|instance| {
                                requests.echo_with_status(&apply(ONION_KEYS, instance), ready_status(json!({ "autoGenerated": true, "hostname": format!("instance-{instance}.onion"), "keyId": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08" })))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                api_server.list(ONION_SERVICES_OWNED, &[]).await;
                api_server
                    .concurrent(2, |requests| {
                        for instance in 0..2 {
                            requests.error(
                                Method::GET,
                                &instance_uri(ONION_SERVICES, instance),
                                StatusCode::NOT_FOUND,
                            );
                        }
                    })
                    .await;
                api_server
                    .concurrent(2, |requests| {
                        requests.echo(Method::PATCH, &apply(ONION_SERVICES, 0));
                        requests.error(
                            Method::PATCH,
                            &apply(ONION_SERVICES, 1),
                            StatusCode::UNPROCESSABLE_ENTITY,
                        );
                    })
                    .await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            }
        );

        // Assert
        assert!(actual.is_err());
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("ApplyRejected"))
        );
        assert!(
            status["status"]["conditions"][0]["message"]
                .as_str()
                .unwrap()
                .starts_with("Failed to reconcile OnionServices")
        );
        assert_eq!(
            (&ready_event["type"], &ready_event["reason"]),
            (&json!("Warning"), &json!("ApplyRejected"))
        );
    }

    #[tokio::test]
    async fn reconciler_ready_children_returns_ready_with_onion_balance_hostname() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(2);

        // Act
        let (actual, (children, status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                let children = create_children(&mut api_server, 2).await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (children, status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(
            children.onion_balance["spec"]["onionServices"],
            json!([
                { "onionKey": { "hostname": "instance-0.onion" } },
                { "onionKey": { "hostname": "instance-1.onion" } },
            ])
        );
        for onion_service in &children.onion_services {
            assert_eq!(
                onion_service["spec"]["onionBalance"]["onionKey"]["hostname"],
                "balance.onion"
            );
        }
        assert_eq!(
            (
                &status["status"]["availableReplicas"],
                &status["status"]["hostname"],
                &status["status"]["observedGeneration"],
                &status["status"]["replicas"]
            ),
            (&json!(2), &json!("balance.onion"), &json!(1), &json!(2))
        );
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_rejected_apply_returns_error_with_apply_rejected_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(1);

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .ok(
                        Method::GET,
                        ONION_BALANCE_ONION_KEY,
                        &onion_balance_onion_key(),
                    )
                    .await;
                api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
                api_server.list(ONION_KEYS_OWNED, &[]).await;
                api_server
                    .error(
                        Method::GET,
                        &instance_uri(ONION_KEYS, 0),
                        StatusCode::NOT_FOUND,
                    )
                    .await;
                api_server
                    .error(
                        Method::PATCH,
                        &apply(ONION_KEYS, 0),
                        StatusCode::UNPROCESSABLE_ENTITY,
                    )
                    .await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        assert!(actual.is_err());
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("ApplyRejected"))
        );
        assert_eq!(
            (&ready_event["type"], &ready_event["reason"]),
            (&json!("Warning"), &json!("ApplyRejected"))
        );
    }

    #[tokio::test]
    async fn reconciler_renamed_onion_keys_returns_after_deleting_the_ones_with_their_secrets() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(1);
        let (children, _) = create(&mut api_server, &ctx, &object).await;
        let mut renamed = object.as_ref().clone();
        renamed.spec.onion_service.onion_key = Some(TorIngressSpecOnionServiceOnionKey {
            name_prefix: Some("renamed".into()),
            secret: Some(TorIngressSpecOnionServiceOnionKeySecret {
                name_prefix: Some("shop".into()),
                ..Default::default()
            }),
            ..Default::default()
        });

        // Act
        let api = ctx.api(renamed.try_namespace().unwrap());
        let labels = renamed.try_labels().unwrap();
        let (actual, ()) = tokio::join!(
            reconcile_onion_service_onion_keys(&api, &renamed, &labels),
            async {
                api_server
                    .list(ONION_KEYS_OWNED, &[&children.onion_keys[0]])
                    .await;
                api_server
                    .error(
                        Method::GET,
                        &format!("{ONION_KEYS}/renamed-0"),
                        StatusCode::NOT_FOUND,
                    )
                    .await;
                api_server
                    .echo(
                        Method::PATCH,
                        &format!("{ONION_KEYS}/renamed-0?&force=true&fieldManager=tor-operator"),
                    )
                    .await;
                api_server
                    .ok(
                        Method::DELETE,
                        &format!("{}?", instance_uri(ONION_KEYS, 0)),
                        &children.onion_keys[0],
                    )
                    .await;
                api_server.no_more_requests().await;
            }
        );

        // Assert
        assert!(
            actual.is_ok_and(|(applied, deprecated)| applied.len() == 1 && deprecated.is_empty())
        );
    }

    #[tokio::test]
    async fn reconciler_scale_down_returns_ready_after_deleting_the_extra_instance() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(2);
        let (children, status) = create(&mut api_server, &ctx, &object).await;
        let object = Arc::new(TorIngress {
            metadata: ObjectMeta {
                generation: Some(2),
                ..object.metadata.clone()
            },
            status: Some(status),
            ..tor_ingress(1).as_ref().clone()
        });

        // Act
        let (actual, (onion_balance, status)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .ok(
                        Method::GET,
                        ONION_BALANCE_ONION_KEY,
                        &onion_balance_onion_key(),
                    )
                    .await;
                api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
                api_server
                    .list(
                        ONION_KEYS_OWNED,
                        &children.onion_keys.iter().collect::<Vec<_>>(),
                    )
                    .await;
                api_server
                    .ok(
                        Method::PATCH,
                        &apply(ONION_KEYS, 0),
                        &children.onion_keys[0],
                    )
                    .await;
                api_server
                    .list(
                        ONION_SERVICES_OWNED,
                        &children.onion_services.iter().collect::<Vec<_>>(),
                    )
                    .await;
                api_server
                    .ok(
                        Method::PATCH,
                        &apply(ONION_SERVICES, 0),
                        &children.onion_services[0],
                    )
                    .await;
                api_server
                    .list(ONION_BALANCES_OWNED, &[&children.onion_balance])
                    .await;
                let onion_balance = api_server
                    .echo_with_status(
                        ONION_BALANCE_APPLY,
                        ready_status(json!({ "hostname": "balance.onion", "onionServices": 1 })),
                    )
                    .await;
                api_server
                    .ok(
                        Method::DELETE,
                        &format!("{}?", instance_uri(ONION_SERVICES, 1)),
                        &children.onion_services[1],
                    )
                    .await;
                api_server
                    .ok(
                        Method::DELETE,
                        &format!("{}?", instance_uri(ONION_KEYS, 1)),
                        &children.onion_keys[1],
                    )
                    .await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                api_server.no_more_requests().await;
                (onion_balance, status)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(
            onion_balance["spec"]["onionServices"],
            json!([{ "onionKey": { "hostname": "instance-0.onion" } }])
        );
        assert_eq!(
            (
                &status["status"]["availableReplicas"],
                &status["status"]["replicas"]
            ),
            (&json!(1), &json!(1))
        );
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
    }

    #[tokio::test]
    async fn reconciler_scale_down_with_pending_onion_key_returns_without_deleting() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(2);
        let (children, status) = create(&mut api_server, &ctx, &object).await;
        let object = Arc::new(TorIngress {
            metadata: ObjectMeta {
                generation: Some(2),
                ..object.metadata.clone()
            },
            status: Some(status),
            ..tor_ingress(1).as_ref().clone()
        });
        let mut pending_onion_key = children.onion_keys[0].clone();
        pending_onion_key["metadata"]["generation"] = json!(2);

        // Act
        let (actual, status) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .ok(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    &onion_balance_onion_key(),
                )
                .await;
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server
                .list(
                    ONION_KEYS_OWNED,
                    &[&pending_onion_key, &children.onion_keys[1]],
                )
                .await;
            api_server
                .ok(Method::PATCH, &apply(ONION_KEYS, 0), &pending_onion_key)
                .await;
            api_server
                .list(
                    ONION_SERVICES_OWNED,
                    &children.onion_services.iter().collect::<Vec<_>>(),
                )
                .await;
            api_server
                .ok(
                    Method::PATCH,
                    &apply(ONION_SERVICES, 0),
                    &children.onion_services[0],
                )
                .await;
            api_server
                .ok(Method::GET, ONION_BALANCE, &children.onion_balance)
                .await;
            let status = api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(
            ready_condition(&status),
            (&json!("Unknown"), &json!("OnionKeyPending"))
        );
    }

    #[tokio::test]
    async fn reconciler_too_many_onion_services_returns_too_many_onion_services_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(11);

        // Act
        let (actual, status) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .ok(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    &onion_balance_onion_key(),
                )
                .await;
            api_server.list(ONION_SERVICES_OWNED, &[]).await;
            let status = api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.echo(Method::POST, EVENTS).await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("TooManyOnionServices"))
        );
    }

    #[tokio::test]
    async fn reconciler_unchanged_children_returns_ready_without_writing_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(2);
        let (children, status) = create(&mut api_server, &ctx, &object).await;
        let object = Arc::new(TorIngress {
            status: Some(status),
            ..object.as_ref().clone()
        });

        // Act
        let (actual, ()) = tokio::join!(reconciler(object, ctx), async {
            api_server
                .ok(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    &onion_balance_onion_key(),
                )
                .await;
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server
                .list(
                    ONION_KEYS_OWNED,
                    &children.onion_keys.iter().collect::<Vec<_>>(),
                )
                .await;
            api_server
                .concurrent(2, |requests| {
                    for (instance, onion_key) in (0..).zip(&children.onion_keys) {
                        requests.ok(Method::PATCH, &apply(ONION_KEYS, instance), onion_key);
                    }
                })
                .await;
            api_server
                .list(
                    ONION_SERVICES_OWNED,
                    &children.onion_services.iter().collect::<Vec<_>>(),
                )
                .await;
            api_server
                .concurrent(2, |requests| {
                    for (instance, onion_service) in (0..).zip(&children.onion_services) {
                        requests.ok(
                            Method::PATCH,
                            &apply(ONION_SERVICES, instance),
                            onion_service,
                        );
                    }
                })
                .await;
            api_server
                .list(ONION_BALANCES_OWNED, &[&children.onion_balance])
                .await;
            api_server
                .ok(Method::PATCH, ONION_BALANCE_APPLY, &children.onion_balance)
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
    }

    #[tokio::test]
    async fn reconciler_without_onion_balance_onion_key_returns_after_applying_the_horizontal_pod_autoscaler()
     {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_ingress(1);
        Arc::make_mut(&mut object).spec.horizontal_pod_autoscaler =
            Some(TorIngressSpecHorizontalPodAutoscaler {
                max_replicas: 3,
                ..Default::default()
            });

        // Act
        let (actual, horizontal_pod_autoscaler) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, ONION_BALANCE_ONION_KEY, StatusCode::NOT_FOUND)
                    .await;
                api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
                api_server
                    .error(
                        Method::GET,
                        HORIZONTAL_POD_AUTOSCALER,
                        StatusCode::NOT_FOUND,
                    )
                    .await;
                let horizontal_pod_autoscaler = api_server
                    .echo(Method::PATCH, HORIZONTAL_POD_AUTOSCALER_APPLY)
                    .await;
                api_server.list(ONION_KEYS_OWNED, &[]).await;
                api_server
                    .error(
                        Method::GET,
                        &instance_uri(ONION_KEYS, 0),
                        StatusCode::NOT_FOUND,
                    )
                    .await;
                api_server.echo(Method::PATCH, &apply(ONION_KEYS, 0)).await;
                api_server.list(ONION_SERVICES_OWNED, &[]).await;
                api_server
                    .error(Method::GET, ONION_BALANCE, StatusCode::NOT_FOUND)
                    .await;
                api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                api_server.echo(Method::POST, EVENTS).await;
                horizontal_pod_autoscaler
            });

        // Assert
        actual.unwrap();
        assert_eq!(horizontal_pod_autoscaler["spec"]["maxReplicas"], 3);
    }

    #[tokio::test]
    async fn reconciler_without_onion_balance_onion_key_returns_onion_services_kept() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(1);
        let (children, _) = create(&mut api_server, &ctx, &object).await;

        // Act
        let (actual, status) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(Method::GET, ONION_BALANCE_ONION_KEY, StatusCode::NOT_FOUND)
                .await;
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server
                .list(ONION_KEYS_OWNED, &[&children.onion_keys[0]])
                .await;
            api_server
                .ok(
                    Method::PATCH,
                    &apply(ONION_KEYS, 0),
                    &children.onion_keys[0],
                )
                .await;
            api_server
                .list(ONION_SERVICES_OWNED, &[&children.onion_services[0]])
                .await;
            api_server
                .list(ONION_BALANCES_OWNED, &[&children.onion_balance])
                .await;
            api_server
                .ok(Method::PATCH, ONION_BALANCE_APPLY, &children.onion_balance)
                .await;
            let status = api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.echo(Method::POST, EVENTS).await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        actual.unwrap();
        assert_eq!(status["status"]["replicas"], json!(1));
    }

    #[tokio::test]
    async fn reconciler_without_onion_balance_onion_key_returns_onion_key_not_found_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(1);

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, ONION_BALANCE_ONION_KEY, StatusCode::NOT_FOUND)
                    .await;
                api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
                api_server.list(ONION_KEYS_OWNED, &[]).await;
                api_server
                    .error(
                        Method::GET,
                        &instance_uri(ONION_KEYS, 0),
                        StatusCode::NOT_FOUND,
                    )
                    .await;
                api_server.echo(Method::PATCH, &apply(ONION_KEYS, 0)).await;
                api_server.list(ONION_SERVICES_OWNED, &[]).await;
                api_server
                    .error(Method::GET, ONION_BALANCE, StatusCode::NOT_FOUND)
                    .await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("OnionKeyNotFound"))
        );
        assert_eq!(status["status"]["hostname"], Value::Null);
        assert_eq!(
            (&ready_event["type"], &ready_event["reason"]),
            (&json!("Warning"), &json!("OnionKeyNotFound"))
        );
    }

    #[test]
    fn validate_spec_most_onion_services_returns_ok() {
        // Arrange
        let object = tor_ingress(MAX_ONION_SERVICES.into());

        // Act
        let actual = validate_spec(&object);

        // Assert
        assert_eq!(actual, Ok(()));
    }
}
