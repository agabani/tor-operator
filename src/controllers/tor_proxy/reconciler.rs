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

    let port = if object.service_ports_http_tunnel().next().is_none()
        && object.service_ports_socks().next().is_none()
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
                    kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
            kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
            ctx.metrics.clone(),
        )
        .get_opt(object.deployment_name())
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
                kube::Api::namespaced(ctx.client.clone(), namespace.as_str()),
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
    let failed = |error| Failure::new("ConfigMap", object.config_map_name(), error);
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
    let failed = |error| Failure::new("Deployment", object.deployment_name(), error);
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
            object.horizontal_pod_autoscaler_name(),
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
    let failed = |error| Failure::new("Service", object.service_name(), error);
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
        controllers::tor_proxy::crd::{
            TorProxySpec, TorProxySpecService, TorProxySpecServicePort,
            TorProxySpecServicePortProtocol,
        },
        kubernetes::ImageConfig,
        kubernetes::{ApiServer, ready_condition},
        telemetry::metrics::Metrics,
    };

    const CONFIG_MAP: &str = "/api/v1/namespaces/shop/configmaps/proxy";
    const CONFIG_MAP_APPLY: &str =
        "/api/v1/namespaces/shop/configmaps/proxy?&force=true&fieldManager=tor-operator";
    const CONFIG_MAPS_OWNED: &str = "/api/v1/namespaces/shop/configmaps?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D9c2d6e1a-5b3f-4e8a-8d7c-1f0e2b3a4c5d";
    const DEPLOYMENT: &str = "/apis/apps/v1/namespaces/shop/deployments/proxy";
    const DEPLOYMENT_APPLY: &str =
        "/apis/apps/v1/namespaces/shop/deployments/proxy?&force=true&fieldManager=tor-operator";
    const DEPLOYMENTS_OWNED: &str = "/apis/apps/v1/namespaces/shop/deployments?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D9c2d6e1a-5b3f-4e8a-8d7c-1f0e2b3a4c5d";
    const EVENTS: &str = "/apis/events.k8s.io/v1/namespaces/shop/events?";
    const HORIZONTAL_POD_AUTOSCALERS_OWNED: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D9c2d6e1a-5b3f-4e8a-8d7c-1f0e2b3a4c5d";
    const SERVICE: &str = "/api/v1/namespaces/shop/services/proxy";
    const SERVICE_APPLY: &str =
        "/api/v1/namespaces/shop/services/proxy?&force=true&fieldManager=tor-operator";
    const SERVICES_OWNED: &str = "/api/v1/namespaces/shop/services?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D9c2d6e1a-5b3f-4e8a-8d7c-1f0e2b3a4c5d";
    const TOR_PROXY_STATUS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/torproxies/proxy/status?&fieldManager=tor-operator";

    struct Children {
        config_map: Value,
        deployment: Value,
        service: Value,
    }

    /// Answers a first reconcile's requests for its children, creating each
    /// one, and returns them as created, with the Deployment available.
    async fn create_children(api_server: &mut ApiServer) -> Children {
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
            "availableReplicas": 3,
            "observedGeneration": 1,
            "replicas": 3,
            "updatedReplicas": 3,
        });
        api_server.list(DEPLOYMENTS_OWNED, &[&deployment]).await;
        api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
        api_server
            .error(Method::GET, SERVICE, StatusCode::NOT_FOUND)
            .await;
        let service = api_server.echo(Method::PATCH, SERVICE_APPLY).await;
        api_server.list(SERVICES_OWNED, &[&service]).await;
        Children {
            config_map,
            deployment,
            service,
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
                tor_image: image(),
                tor_operator_image: image(),
            },
            Metrics::new(&SdkMeterProvider::default()),
        ))
    }

    fn tor_proxy(ports: Vec<TorProxySpecServicePort>) -> Arc<TorProxy> {
        Arc::new(TorProxy {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("proxy".into()),
                namespace: Some("shop".into()),
                uid: Some("9c2d6e1a-5b3f-4e8a-8d7c-1f0e2b3a4c5d".into()),
                ..Default::default()
            },
            spec: TorProxySpec {
                service: TorProxySpecService {
                    ports,
                    ..Default::default()
                },
                ..Default::default()
            },
            status: None,
        })
    }

    fn socks() -> Vec<TorProxySpecServicePort> {
        vec![TorProxySpecServicePort {
            name: "socks".into(),
            port: 9050,
            protocol: TorProxySpecServicePortProtocol::Socks,
        }]
    }

    #[tokio::test]
    async fn reconciler_api_error_reported_returns_error_with_reconcile_error_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_proxy(socks());
        ctx.error_backoff.next_delay(object.as_ref());
        ctx.error_backoff.next_delay(object.as_ref());

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, CONFIG_MAP, StatusCode::INTERNAL_SERVER_ERROR)
                    .await;
                let status = api_server
                    .patch_status(TOR_PROXY_STATUS, object.as_ref())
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
        let object = tor_proxy(socks());

        // Act
        let (actual, ()) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(Method::GET, CONFIG_MAP, StatusCode::INTERNAL_SERVER_ERROR)
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert!(actual.is_err());
    }

    #[tokio::test]
    async fn reconciler_available_deployment_returns_ready_with_service_hostname() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_proxy(socks());

        // Act
        let (actual, (config_map, status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                let children = create_children(&mut api_server).await;
                let status = api_server
                    .patch_status(TOR_PROXY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (children.config_map, status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert!(
            config_map["data"]["torrc"]
                .as_str()
                .unwrap()
                .contains("SocksPort 0.0.0.0:9050")
        );
        assert_eq!(
            (
                &status["status"]["availableReplicas"],
                &status["status"]["hostname"],
                &status["status"]["replicas"]
            ),
            (&json!(3), &json!("proxy"), &json!(3))
        );
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
    }

    #[tokio::test]
    async fn reconciler_ports_removed_returns_status_with_the_previous_hostname() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_proxy(vec![]);
        Arc::make_mut(&mut object).status = Some(TorProxyStatus {
            hostname: Some("example.onion".into()),
            ..Default::default()
        });

        // Act
        let (_, actual) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server
                .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
                .await;
            let status = api_server
                .patch_status(TOR_PROXY_STATUS, object.as_ref())
                .await;
            api_server.echo(Method::POST, EVENTS).await;
            api_server.no_more_requests().await;
            status
        });

        // Assert
        assert_eq!(actual["status"]["hostname"], "example.onion");
    }

    #[tokio::test]
    async fn reconciler_rejected_apply_returns_error_with_apply_rejected_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_proxy(socks());

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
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
                    .patch_status(TOR_PROXY_STATUS, object.as_ref())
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
    async fn reconciler_rejected_apply_already_reported_returns_error_without_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_proxy(socks()).as_ref().clone();
        object.status = Some(TorProxyStatus {
            conditions: vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Failed to reconcile ConfigMap \"proxy\".".into(),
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
    async fn reconciler_unchanged_children_returns_ready_without_writing() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_proxy(socks());
        let (created, (children, status)) =
            tokio::join!(reconciler(Arc::clone(&object), Arc::clone(&ctx)), async {
                let children = create_children(&mut api_server).await;
                let status = api_server
                    .patch_status(TOR_PROXY_STATUS, object.as_ref())
                    .await;
                api_server.echo(Method::POST, EVENTS).await;
                (children, status)
            });
        created.unwrap();
        let object = Arc::new(TorProxy {
            status: Some(serde_json::from_value(status["status"].clone()).unwrap()),
            ..object.as_ref().clone()
        });

        // Act
        let (actual, ()) = tokio::join!(reconciler(object, ctx), async {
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
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server.ok(Method::GET, SERVICE, &children.service).await;
            api_server.list(SERVICES_OWNED, &[&children.service]).await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
    }

    #[tokio::test]
    async fn reconciler_without_ports_returns_no_ports_configured_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let object = tor_proxy(vec![]);

        // Act
        let (actual, (status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                api_server
                    .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
                    .await;
                let status = api_server
                    .patch_status(TOR_PROXY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        assert_eq!(
            ready_condition(&status),
            (&json!("False"), &json!("NoPortsConfigured"))
        );
        assert_eq!(status["status"]["hostname"], Value::Null);
        assert_eq!(
            (&ready_event["type"], &ready_event["reason"]),
            (&json!("Warning"), &json!("NoPortsConfigured"))
        );
    }
}
