use std::sync::Arc;

use k8s_openapi::{
    api::{
        apps::v1::Deployment,
        autoscaling::v2::HorizontalPodAutoscaler,
        core::v1::{ConfigMap, Secret, Service},
    },
    jiff::Timestamp,
};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
    controller::Config,
    crd::{TorProxy, TorProxyStatus},
    generate::{
        generate_deployment, generate_horizontal_pod_autoscaler, generate_secret, generate_service,
        generate_torrc,
    },
    state::State,
};
use crate::{
    Result,
    kubernetes::{
        Api, ConditionsExt, ConfigHash, Context, Failure, KubernetesResource, Labels, Object,
        Problem, REQUEUE_APPLIED, ReadyEvent, Reason, SelectorLabels, log_read_failure,
        publish_event,
    },
};

pub(super) async fn reconciler(object: Arc<TorProxy>, ctx: Arc<Context<Config>>) -> Result<Action> {
    let namespace = object.try_namespace()?;

    let torrc = generate_torrc(&object, &ctx.config);

    let labels = object.try_labels()?;
    let selector_labels = object.try_selector_labels()?;

    let spec = validate_spec(&object);

    let deployment: Result<_, Failure> = if spec.is_ok()
        && let Ok(torrc) = &torrc
    {
        let secret = generate_secret(&object, &labels, torrc);
        let config_hash = ConfigHash::new(secret.data.as_ref(), None);

        async {
            reconcile_secret(&ctx.api(namespace), &object, secret).await?;

            let deployment = reconcile_deployment(
                &ctx.api(namespace),
                &ctx.config,
                &object,
                &config_hash,
                &labels,
                &selector_labels,
            )
            .await?;

            reconcile_config_maps(&ctx.api(namespace), &object).await?;

            reconcile_horizontal_pod_autoscaler(&ctx.api(namespace), &object, &labels).await?;

            reconcile_service(&ctx.api(namespace), &object, &labels, &selector_labels).await?;

            Ok(deployment)
        }
        .await
    } else {
        Ok(ctx
            .api::<Deployment>(namespace)
            .get_opt(object.deployment_name())
            .await
            .inspect_err(log_read_failure::<Deployment>)
            .ok()
            .flatten())
    };

    let state = State {
        deployment,
        spec,
        torrc: torrc.map(|_| ()),
    };

    if state
        .deployment
        .as_ref()
        .err()
        .is_none_or(|failure| ctx.should_report(object.as_ref(), failure))
    {
        reconcile_tor_proxy(&ctx.api(namespace), &ctx.recorder, &object, &state).await?;
    }

    ctx.finish(object.as_ref(), state.deployment)?;

    Ok(Action::requeue(REQUEUE_APPLIED))
}

/// Whether the spec holds what the schema checks, for a `TorProxy` stored before it did.
fn validate_spec(object: &TorProxy) -> Result<(), Problem> {
    if object.service_ports_http_tunnel().next().is_none()
        && object.service_ports_socks().next().is_none()
    {
        return Err(Problem::new(
            Reason::NoPortsConfigured,
            "spec.service.ports has no SOCKS or HTTP_TUNNEL port.",
        ));
    }

    Ok(())
}

/// Deletes the `ConfigMaps` that held the configuration before it moved to a Secret.
async fn reconcile_config_maps(api: &Api<ConfigMap>, object: &TorProxy) -> Result<(), Failure> {
    let failed = |error| api.failure_for_all(error);
    api.sync(object, Vec::new()).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &TorProxy,
    config_hash: &ConfigHash,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<Option<Deployment>, Failure> {
    let failed = |error| api.failure(object.deployment_name(), error);
    let deployment = generate_deployment(object, config, config_hash, labels, selector_labels);
    let mut deployments = api.sync(object, vec![deployment]).await.map_err(failed)?;
    Ok(deployments.pop())
}

async fn reconcile_horizontal_pod_autoscaler(
    api: &Api<HorizontalPodAutoscaler>,
    object: &TorProxy,
    labels: &Labels,
) -> Result<(), Failure> {
    let failed = |error| api.failure(object.horizontal_pod_autoscaler_name(), error);
    let horizontal_pod_autoscaler = generate_horizontal_pod_autoscaler(object, labels);
    api.sync(object, horizontal_pod_autoscaler.into_iter().collect())
        .await
        .map_err(failed)?;
    Ok(())
}

async fn reconcile_secret(
    api: &Api<Secret>,
    object: &TorProxy,
    secret: Secret,
) -> Result<(), Failure> {
    let name = object.secret_name();
    let failed = |error| api.failure((&name).into(), error);
    api.sync(object, vec![secret]).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_service(
    api: &Api<Service>,
    object: &TorProxy,
    labels: &Labels,
    selector_labels: &SelectorLabels,
) -> Result<(), Failure> {
    let failed = |error| api.failure(object.service_name(), error);
    let service = generate_service(object, labels, selector_labels);
    api.sync(object, vec![service]).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_tor_proxy(
    api: &Api<TorProxy>,
    recorder: &Recorder,
    object: &TorProxy,
    state: &State,
) -> Result<()> {
    let previous = object.conditions();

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
        hostname: if state.deployment.is_ok() && state.spec.is_ok() && state.torrc.is_ok() {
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

    use http::{Method, StatusCode};
    use kube::core::ObjectMeta;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        controllers::tor_proxy::crd::{
            TorProxySpec, TorProxySpecService, TorProxySpecServicePort,
            TorProxySpecServicePortProtocol,
        },
        kubernetes::{ApiServer, ImageConfig, IpFamily, pod::layout::TORRC_KEY, ready_condition},
        telemetry::TestMetrics,
    };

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

    const SECRET: &str = "/api/v1/namespaces/shop/secrets/proxy-torproxy";
    const SECRET_APPLY: &str =
        "/api/v1/namespaces/shop/secrets/proxy-torproxy?&force=true&fieldManager=tor-operator";
    const SECRETS_OWNED: &str = "/api/v1/namespaces/shop/secrets?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D9c2d6e1a-5b3f-4e8a-8d7c-1f0e2b3a4c5d";

    struct Children {
        deployment: Value,
        secret: Value,
        service: Value,
    }

    /// Answers a first reconcile's requests for its children, creating each
    /// one, and returns them as created, with the Deployment available.
    async fn create_children(api_server: &mut ApiServer) -> Children {
        api_server.list(SECRETS_OWNED, &[]).await;
        api_server
            .error(Method::GET, SECRET, StatusCode::NOT_FOUND)
            .await;
        let secret = api_server.echo(Method::PATCH, SECRET_APPLY).await;
        api_server.list(DEPLOYMENTS_OWNED, &[]).await;
        api_server
            .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
            .await;
        let deployment = api_server
            .echo_with_status(
                DEPLOYMENT_APPLY,
                json!({
                    "availableReplicas": 3,
                    "observedGeneration": 1,
                    "replicas": 3,
                    "updatedReplicas": 3,
                }),
            )
            .await;
        api_server.list(CONFIG_MAPS_OWNED, &[]).await;
        api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
        api_server.list(SERVICES_OWNED, &[]).await;
        api_server
            .error(Method::GET, SERVICE, StatusCode::NOT_FOUND)
            .await;
        let service = api_server.echo(Method::PATCH, SERVICE_APPLY).await;
        Children {
            deployment,
            secret,
            service,
        }
    }

    fn context(client: kube::Client) -> Arc<Context<Config>> {
        let image = || ImageConfig {
            pull_policy: "IfNotPresent".into(),
            uri: "example.com/image:latest".into(),
        };
        Arc::new(Context::new(
            client,
            Config {
                pod_network_ip_families: vec![IpFamily::Ipv4],
                tor_image: image(),
                tor_operator_image: image(),
            },
            TestMetrics::new().metrics,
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
    async fn reconciler_api_error_returns_status_with_the_previous_hostname_and_replicas() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = tor_proxy(socks());
        Arc::make_mut(&mut object).status = Some(TorProxyStatus {
            available_replicas: 1,
            hostname: Some("proxy".into()),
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
                    SECRETS_OWNED,
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
                .await;
            let status = api_server
                .patch_status(TOR_PROXY_STATUS, object.as_ref())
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
            (&json!(1), &json!("proxy"), &json!(2))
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
                .error(
                    Method::GET,
                    SECRETS_OWNED,
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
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
        let (actual, (secret, status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                let children = create_children(&mut api_server).await;
                let status = api_server
                    .patch_status(TOR_PROXY_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (children.secret, status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        let secret: Secret = serde_json::from_value(secret).unwrap();
        let torrc = &secret.data.unwrap()[TORRC_KEY].0;
        assert!(String::from_utf8_lossy(torrc).contains("SocksPort 0.0.0.0:9050"));
        assert_eq!(
            (
                &status["status"]["availableReplicas"],
                &status["status"]["hostname"],
                &status["status"]["observedGeneration"],
                &status["status"]["replicas"]
            ),
            (&json!(3), &json!("proxy"), &json!(1), &json!(3))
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
                api_server.list(SECRETS_OWNED, &[]).await;
                api_server
                    .error(Method::GET, SECRET, StatusCode::NOT_FOUND)
                    .await;
                api_server
                    .error(
                        Method::PATCH,
                        SECRET_APPLY,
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
    async fn reconciler_unchanged_children_returns_ready_without_writing_status() {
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
            api_server.list(SECRETS_OWNED, &[&children.secret]).await;
            api_server
                .ok(Method::PATCH, SECRET_APPLY, &children.secret)
                .await;
            api_server
                .list(DEPLOYMENTS_OWNED, &[&children.deployment])
                .await;
            api_server
                .ok(Method::PATCH, DEPLOYMENT_APPLY, &children.deployment)
                .await;
            api_server.list(CONFIG_MAPS_OWNED, &[]).await;
            api_server.list(HORIZONTAL_POD_AUTOSCALERS_OWNED, &[]).await;
            api_server.list(SERVICES_OWNED, &[&children.service]).await;
            api_server
                .ok(Method::PATCH, SERVICE_APPLY, &children.service)
                .await;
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
