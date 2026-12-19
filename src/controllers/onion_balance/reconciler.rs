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
    crd::{MAX_ONION_SERVICES, OnionBalance, OnionBalanceStatus},
    generate::{generate_config_map, generate_config_yaml, generate_deployment, generate_torrc},
    state::{Applied, State},
};
use crate::{
    Error, Result,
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
        if object.spec.onion_services.len() > usize::from(MAX_ONION_SERVICES) {
            return Err(Failure::for_all(
                "OnionServices",
                Error::TooManyOnionServices("spec.onionServices"),
            ));
        }

        // OnionKey
        let onion_key = reconcile_onion_key(
            &Api::new(
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                .add_opt(onion_key.hostname())
                .add(torrc);

            // ConfigMap
            reconcile_config_map(
                &Api::new(
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
                ctx.metrics.clone(),
            )
            .get_opt(object.deployment_name())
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

async fn reconcile_onion_key(
    api: &Api<OnionKey>,
    object: &OnionBalance,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(object.onion_key_name())
        .await
        .map_err(|error| Failure::new("OnionKey", object.onion_key_name(), error))?;

    Ok(onion_key_outcome(object.onion_key_name(), onion_key))
}

async fn reconcile_config_map(
    api: &Api<ConfigMap>,
    object: &OnionBalance,
    annotations: &Annotations,
    labels: &Labels,
    torrc: &Torrc,
    config_yaml: &ConfigYaml,
) -> Result<(), Failure> {
    let failed = |error| Failure::new("ConfigMap", object.config_map_name(), error);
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
    let failed = |error| Failure::new("Deployment", object.deployment_name(), error);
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
            onion_key.hostname().map(ToString::to_string)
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
        controllers::onion_balance::crd::{
            OnionBalanceSpec, OnionBalanceSpecOnionKey, OnionBalanceSpecOnionService,
            OnionBalanceSpecOnionServiceOnionKey,
        },
        kubernetes::ImageConfig,
        kubernetes::{ApiServer, ready_condition},
        telemetry::metrics::Metrics,
    };

    const CONFIG_MAP: &str = "/api/v1/namespaces/shop/configmaps/web";
    const CONFIG_MAP_APPLY: &str =
        "/api/v1/namespaces/shop/configmaps/web?&force=true&fieldManager=tor-operator";
    const CONFIG_MAPS_OWNED: &str = "/api/v1/namespaces/shop/configmaps?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D7a1c3e5b-8d2f-4b6a-9c0e-5f4d3b2a1c8e";
    const DEPLOYMENT: &str = "/apis/apps/v1/namespaces/shop/deployments/web";
    const DEPLOYMENT_APPLY: &str =
        "/apis/apps/v1/namespaces/shop/deployments/web?&force=true&fieldManager=tor-operator";
    const DEPLOYMENTS_OWNED: &str = "/apis/apps/v1/namespaces/shop/deployments?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D7a1c3e5b-8d2f-4b6a-9c0e-5f4d3b2a1c8e";
    const EVENTS: &str = "/apis/events.k8s.io/v1/namespaces/shop/events?";
    const ONION_KEY: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys/web-key";
    const ONION_BALANCE_STATUS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionbalances/web/status?&fieldManager=tor-operator";

    struct Children {
        config_map: Value,
        deployment: Value,
    }

    /// Answers a first reconcile's requests for its `OnionKey` and children,
    /// creating each child, and returns them as created, with the Deployment
    /// available.
    async fn create_children(api_server: &mut ApiServer) -> Children {
        api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
        api_server
            .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
            .await;
        let config_map = api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
        api_server.list(CONFIG_MAPS_OWNED, &[&config_map]).await;
        api_server
            .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
            .await;
        let mut deployment = api_server.echo(Method::PATCH, DEPLOYMENT_APPLY).await;
        deployment["metadata"]["generation"] = json!(1);
        deployment["status"] = json!({
            "availableReplicas": 1,
            "observedGeneration": 1,
            "replicas": 1,
            "updatedReplicas": 1,
        });
        api_server.list(DEPLOYMENTS_OWNED, &[&deployment]).await;
        Children {
            config_map,
            deployment,
        }
    }

    fn context(client: kube::Client) -> Arc<Context> {
        let image = || ImageConfig {
            pull_policy: "IfNotPresent".into(),
            uri: "example.com/image:latest".into(),
        };
        Arc::new(Context::new(
            client,
            Config {
                onion_balance_image: image(),
                tor_image: image(),
                tor_operator_image: image(),
            },
            Metrics::new(&SdkMeterProvider::default()),
        ))
    }

    fn onion_key() -> Value {
        json!({
            "apiVersion": "tor.agabani.co.uk/v1",
            "kind": "OnionKey",
            "metadata": { "generation": 1, "name": "web-key", "namespace": "shop" },
            "spec": { "autoGenerate": false, "secret": { "name": "web-secret" } },
            "status": {
                "autoGenerated": false,
                "conditions": [{
                    "lastTransitionTime": "2026-01-01T00:00:00Z",
                    "message": "Secret \"web-secret\" holds a valid key.",
                    "observedGeneration": 1,
                    "reason": "Ready",
                    "status": "True",
                    "type": "Ready",
                }],
                "hostname": "example.onion",
                "observedGeneration": 1,
            },
        })
    }

    fn onion_balance() -> Arc<OnionBalance> {
        Arc::new(OnionBalance {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("web".into()),
                namespace: Some("shop".into()),
                uid: Some("7a1c3e5b-8d2f-4b6a-9c0e-5f4d3b2a1c8e".into()),
                ..Default::default()
            },
            spec: OnionBalanceSpec {
                onion_key: OnionBalanceSpecOnionKey {
                    name: "web-key".into(),
                },
                onion_services: vec![OnionBalanceSpecOnionService {
                    onion_key: OnionBalanceSpecOnionServiceOnionKey {
                        hostname: "instance.onion".into(),
                    },
                }],
                ..Default::default()
            },
            status: None,
        })
    }

    #[tokio::test]
    async fn reconciler_api_error_reported_returns_error_with_reconcile_error_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_balance();
        ctx.error_backoff.next_delay(object.as_ref());
        ctx.error_backoff.next_delay(object.as_ref());

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, ONION_KEY, StatusCode::INTERNAL_SERVER_ERROR)
                    .await;
                let status = api_server
                    .patch_status(ONION_BALANCE_STATUS, object.as_ref())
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
        let object = onion_balance();

        // Act
        let (actual, ()) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(Method::GET, ONION_KEY, StatusCode::INTERNAL_SERVER_ERROR)
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert!(actual.is_err());
    }

    #[tokio::test]
    async fn reconciler_onion_key_deleted_returns_status_with_the_previous_hostname() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = onion_balance();
        Arc::make_mut(&mut object).status = Some(OnionBalanceStatus {
            hostname: Some("example.onion".into()),
            ..Default::default()
        });

        // Act
        let (_, actual) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(Method::GET, ONION_KEY, StatusCode::NOT_FOUND)
                .await;
            api_server
                .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
                .await;
            let status = api_server
                .patch_status(ONION_BALANCE_STATUS, object.as_ref())
                .await;
            api_server.echo(Method::POST, EVENTS).await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        assert_eq!(actual["status"]["hostname"], "example.onion");
    }

    #[tokio::test]
    async fn reconciler_ready_onion_key_returns_ready_with_its_hostname() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_balance();

        // Act
        let (actual, (config_map, deployment, status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                let children = create_children(&mut api_server).await;
                let status = api_server
                    .patch_status(ONION_BALANCE_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (
                    children.config_map,
                    children.deployment,
                    status,
                    ready_event,
                )
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert!(
            config_map["data"]["config.yaml"]
                .as_str()
                .unwrap()
                .contains("address: instance.onion")
        );
        let deployment: Deployment = serde_json::from_value(deployment).unwrap();
        let secret_names = deployment
            .spec
            .and_then(|spec| spec.template.spec)
            .and_then(|spec| spec.volumes)
            .unwrap()
            .into_iter()
            .filter_map(|volume| volume.secret?.secret_name)
            .collect::<Vec<_>>();
        assert_eq!(secret_names, ["web-secret"]);
        assert_eq!(status["status"]["hostname"], "example.onion");
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_rejected_apply_already_reported_returns_error_without_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = onion_balance().as_ref().clone();
        object.status = Some(OnionBalanceStatus {
            conditions: vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Failed to reconcile ConfigMap \"web\".".into(),
                observed_generation: Some(1),
                reason: "ApplyRejected".into(),
                status: "False".into(),
                type_: "Ready".into(),
            }],
            ..Default::default()
        });

        // Act
        let (actual, ()) = tokio::join!(reconciler(Arc::new(object), ctx), async {
            api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
            api_server
                .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
                .await;
            api_server
                .error(
                    Method::PATCH,
                    CONFIG_MAP_APPLY,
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
        let object = onion_balance();

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
                api_server
                    .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
                    .await;
                api_server
                    .error(
                        Method::PATCH,
                        CONFIG_MAP_APPLY,
                        StatusCode::UNPROCESSABLE_ENTITY,
                    )
                    .await;
                let status = api_server
                    .patch_status(ONION_BALANCE_STATUS, object.as_ref())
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
    async fn reconciler_too_many_onion_services_returns_too_many_onion_services_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = onion_balance();
        let onion_services = &mut Arc::make_mut(&mut object).spec.onion_services;
        *onion_services = vec![onion_services[0].clone(); 11];

        // Act
        let (_, status) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            let status = api_server
                .patch_status(ONION_BALANCE_STATUS, object.as_ref())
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
                    "Failed to reconcile OnionServices: spec.onionServices asks for more than 10 OnionServices, and tor clients reject an address with more."
                )
            )
        );
    }

    #[tokio::test]
    async fn reconciler_unchanged_children_returns_ready_without_writing() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_balance();
        let (created, (children, status)) =
            tokio::join!(reconciler(Arc::clone(&object), Arc::clone(&ctx)), async {
                let children = create_children(&mut api_server).await;
                let status = api_server
                    .patch_status(ONION_BALANCE_STATUS, object.as_ref())
                    .await;
                api_server.echo(Method::POST, EVENTS).await;
                (children, status)
            });
        created.unwrap();
        let object = Arc::new(OnionBalance {
            status: Some(serde_json::from_value(status["status"].clone()).unwrap()),
            ..object.as_ref().clone()
        });

        // Act
        let (actual, ()) = tokio::join!(reconciler(object, ctx), async {
            api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
            api_server
                .ok(Method::GET, CONFIG_MAP, &children.config_map)
                .await;
            api_server
                .list(CONFIG_MAPS_OWNED, &[&children.config_map])
                .await;
            api_server
                .ok(Method::GET, DEPLOYMENT, &children.deployment)
                .await;
            api_server
                .list(DEPLOYMENTS_OWNED, &[&children.deployment])
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
    }

    #[tokio::test]
    async fn reconciler_without_onion_key_returns_onion_key_not_found_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = onion_balance();

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, ONION_KEY, StatusCode::NOT_FOUND)
                    .await;
                api_server
                    .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
                    .await;
                let status = api_server
                    .patch_status(ONION_BALANCE_STATUS, object.as_ref())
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
