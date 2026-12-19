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
    Error, Result,
    controllers::{
        onion_balance::{MAX_ONION_SERVICES, OnionBalance},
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
        if object.onion_service_replicas() > i32::from(MAX_ONION_SERVICES) {
            return Err(Failure::for_all(
                "OnionServices",
                Error::TooManyOnionServices("spec.onionService.replicas"),
            ));
        }

        // OnionBalance OnionKey
        let onion_balance_onion_key = reconcile_onion_balance_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
                ctx.metrics.clone(),
            ),
            &object,
        )
        .await?;

        // OnionService OnionKeys
        let (onion_service_onion_keys, deprecated_onion_service_onion_keys) =
            reconcile_onion_service_onion_keys(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
                    ctx.metrics.clone(),
                ),
                &object,
                deprecated_onion_service_onion_keys,
            )
            .await?;

            // OnionServices
            let onion_services = reconcile_onion_services(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
        .get_opt(object.onion_balance_onion_key_name())
        .await
        .map_err(|error| Failure::new("OnionKey", object.onion_balance_onion_key_name(), error))?;

    Ok(onion_key_outcome(
        object.onion_balance_onion_key_name(),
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

    let ordered = onion_keys.iter().collect::<BTreeMap<_, _>>();

    Ok((
        onion_service_onion_keys_outcome(ordered.into_values()).map(|()| onion_keys),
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
    let failed = |error| Failure::new("OnionBalance", object.onion_balance_name(), error);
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
            object.horizontal_pod_autoscaler_name(),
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

    use hyper::{Method, StatusCode};
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, Time};
    use kube::core::ObjectMeta;
    use opentelemetry_sdk::metrics::SdkMeterProvider;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        controllers::tor_ingress::{
            controller::Config,
            crd::{
                TorIngressSpec, TorIngressSpecOnionBalance, TorIngressSpecOnionBalanceOnionKey,
                TorIngressSpecOnionService, TorIngressSpecOnionServicePort,
            },
        },
        kubernetes::{ApiServer, ready_condition},
        telemetry::metrics::Metrics,
    };

    const EVENTS: &str = "/apis/events.k8s.io/v1/namespaces/shop/events?";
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
        Arc::new(Context::new(
            client,
            Config {},
            Metrics::new(&SdkMeterProvider::default()),
        ))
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
                with_ready_status(
                    requests.echo(Method::PATCH, &apply(ONION_KEYS, instance)),
                    json!({ "autoGenerated": true, "hostname": format!("instance-{instance}.onion") }),
                )
            })
            .collect::<Vec<_>>()
            })
            .await;
        api_server
            .list(ONION_KEYS_OWNED, &onion_keys.iter().collect::<Vec<_>>())
            .await;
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
                        with_ready_status(
                            requests.echo(Method::PATCH, &apply(ONION_SERVICES, instance)),
                            json!({}),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        api_server
            .list(
                ONION_SERVICES_OWNED,
                &onion_services.iter().collect::<Vec<_>>(),
            )
            .await;
        api_server
            .error(Method::GET, ONION_BALANCE, StatusCode::NOT_FOUND)
            .await;
        let onion_balance = with_ready_status(
            api_server.echo(Method::PATCH, ONION_BALANCE_APPLY).await,
            json!({ "hostname": "balance.onion", "onionServices": replicas }),
        );
        api_server
            .list(ONION_BALANCES_OWNED, &[&onion_balance])
            .await;
        api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
        Children {
            onion_balance,
            onion_keys,
            onion_services,
        }
    }

    /// Returns the URI of an instance of a kind.
    fn instance_uri(kind: &str, instance: i32) -> String {
        format!("{kind}/shop-{instance}")
    }

    fn onion_balance_onion_key() -> Value {
        with_ready_status(
            json!({
                "apiVersion": "tor.agabani.co.uk/v1",
                "kind": "OnionKey",
                "metadata": { "name": "shop-balance", "namespace": "shop" },
                "spec": { "autoGenerate": true, "secret": { "name": "shop-balance" } },
            }),
            json!({ "autoGenerated": true, "hostname": "balance.onion" }),
        )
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
                        ..Default::default()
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

    fn with_ready_status(mut resource: Value, mut status: Value) -> Value {
        resource["metadata"]["generation"] = json!(1);
        status["conditions"] = json!([{
            "lastTransitionTime": "2026-01-01T00:00:00Z",
            "message": "Ready.",
            "observedGeneration": 1,
            "reason": "Ready",
            "status": "True",
            "type": "Ready",
        }]);
        status["observedGeneration"] = json!(1);
        resource["status"] = status;
        resource
    }

    #[tokio::test]
    async fn reconciler_api_error_reported_returns_error_with_reconcile_error_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(1);
        ctx.error_backoff.next_delay(object.as_ref());
        ctx.error_backoff.next_delay(object.as_ref());

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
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
    async fn reconciler_api_error_returns_status_with_the_previous_hostname() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_ingress(1);
        Arc::make_mut(&mut object).status = Some(TorIngressStatus {
            hostname: Some("example.onion".into()),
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
        assert_eq!(actual["status"]["hostname"], "example.onion");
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
                let onion_keys = api_server
                    .concurrent(2, |requests| {
                        (0..2)
                            .map(|instance| {
                                with_ready_status(
                                    requests.echo(Method::PATCH, &apply(ONION_KEYS, instance)),
                                    json!({ "autoGenerated": true, "hostname": format!("instance-{instance}.onion") }),
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                api_server
                    .list(ONION_KEYS_OWNED, &onion_keys.iter().collect::<Vec<_>>())
                    .await;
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
                &status["status"]["replicas"]
            ),
            (&json!(2), &json!("balance.onion"), &json!(2))
        );
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_rejected_apply_already_reported_returns_error_without_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_ingress(1).as_ref().clone();
        object.status = Some(TorIngressStatus {
            conditions: vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Failed to reconcile OnionKeys.".into(),
                observed_generation: Some(1),
                reason: "ApplyRejected".into(),
                status: "False".into(),
                type_: "Ready".into(),
            }],
            ..Default::default()
        });

        // Act
        let (actual, ()) = tokio::join!(reconciler(Arc::new(object), ctx), async {
            api_server
                .ok(
                    Method::GET,
                    ONION_BALANCE_ONION_KEY,
                    &onion_balance_onion_key(),
                )
                .await;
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
            api_server.no_more_requests().await;
        });

        // Assert
        assert!(actual.is_err());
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
                api_server
                    .ok(
                        Method::GET,
                        &instance_uri(ONION_KEYS, 0),
                        &children.onion_keys[0],
                    )
                    .await;
                api_server
                    .list(
                        ONION_KEYS_OWNED,
                        &children.onion_keys.iter().collect::<Vec<_>>(),
                    )
                    .await;
                api_server
                    .ok(
                        Method::DELETE,
                        &format!("{}?", instance_uri(ONION_KEYS, 1)),
                        &children.onion_keys[1],
                    )
                    .await;
                api_server
                    .ok(
                        Method::GET,
                        &instance_uri(ONION_SERVICES, 0),
                        &children.onion_services[0],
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
                        Method::DELETE,
                        &format!("{}?", instance_uri(ONION_SERVICES, 1)),
                        &children.onion_services[1],
                    )
                    .await;
                api_server
                    .ok(Method::GET, ONION_BALANCE, &children.onion_balance)
                    .await;
                let onion_balance = api_server.echo(Method::PATCH, ONION_BALANCE_APPLY).await;
                let ready_onion_balance = with_ready_status(
                    onion_balance.clone(),
                    json!({ "hostname": "balance.onion", "onionServices": 1 }),
                );
                api_server
                    .list(ONION_BALANCES_OWNED, &[&ready_onion_balance])
                    .await;
                api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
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
            api_server
                .ok(
                    Method::GET,
                    &instance_uri(ONION_KEYS, 0),
                    &pending_onion_key,
                )
                .await;
            api_server
                .list(
                    ONION_KEYS_OWNED,
                    &[&pending_onion_key, &children.onion_keys[1]],
                )
                .await;
            api_server
                .list(
                    ONION_SERVICES_OWNED,
                    &children.onion_services.iter().collect::<Vec<_>>(),
                )
                .await;
            let status = api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_secs(5)));
        assert_eq!(
            ready_condition(&status),
            (&json!("Unknown"), &json!("OnionServicesPending"))
        );
        assert!(
            status["status"]["conditions"][0]["message"]
                .as_str()
                .unwrap()
                .ends_with("2 OnionServices are still serving the previous configuration.")
        );
    }

    #[tokio::test]
    async fn reconciler_too_many_onion_services_returns_too_many_onion_services_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_ingress(11);

        // Act
        let (_, status) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            let status = api_server
                .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                .await;
            api_server.echo(Method::POST, EVENTS).await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        let actual = &status["status"]["conditions"][0];
        assert_eq!(
            (&actual["reason"], &actual["message"]),
            (
                &json!("TooManyOnionServices"),
                &json!(
                    "Failed to reconcile OnionServices: spec.onionService.replicas asks for more than 10 OnionServices, and tor clients reject an address with more."
                )
            )
        );
    }

    #[tokio::test]
    async fn reconciler_unchanged_children_returns_ready_without_writing() {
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
            api_server
                .concurrent(2, |requests| {
                    for (instance, onion_key) in (0..).zip(&children.onion_keys) {
                        requests.ok(Method::GET, &instance_uri(ONION_KEYS, instance), onion_key);
                    }
                })
                .await;
            api_server
                .list(
                    ONION_KEYS_OWNED,
                    &children.onion_keys.iter().collect::<Vec<_>>(),
                )
                .await;
            api_server
                .concurrent(2, |requests| {
                    for (instance, onion_service) in (0..).zip(&children.onion_services) {
                        requests.ok(
                            Method::GET,
                            &instance_uri(ONION_SERVICES, instance),
                            onion_service,
                        );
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
                .ok(Method::GET, ONION_BALANCE, &children.onion_balance)
                .await;
            api_server
                .list(ONION_BALANCES_OWNED, &[&children.onion_balance])
                .await;
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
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
                api_server
                    .error(
                        Method::GET,
                        &instance_uri(ONION_KEYS, 0),
                        StatusCode::NOT_FOUND,
                    )
                    .await;
                let onion_key = api_server.echo(Method::PATCH, &apply(ONION_KEYS, 0)).await;
                api_server.list(ONION_KEYS_OWNED, &[&onion_key]).await;
                api_server.list(ONION_SERVICES_OWNED, &[]).await;
                let status = api_server
                    .patch_status(TOR_INGRESS_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_secs(5)));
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
}
