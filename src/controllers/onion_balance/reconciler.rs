use std::sync::Arc;

use k8s_openapi::{
    api::{
        apps::v1::Deployment,
        core::v1::{ConfigMap, Secret},
    },
    jiff::Timestamp,
};
use kube::{
    Resource,
    runtime::{controller::Action, events::Recorder},
};

use super::{
    controller::Config,
    crd::{MAX_ONION_SERVICES, OnionBalance, OnionBalanceStatus},
    generate::{generate_config_yaml, generate_deployment, generate_secret, generate_torrc},
    outcome::too_many_onion_services,
};
use crate::{
    Result,
    controllers::{
        onion_key::{OnionKey, onion_key_outcome},
        state::{Applied, State},
    },
    kubernetes::{
        Api, ConditionsExt, ConfigHash, Context, Failure, KubernetesResource, Labels, Object,
        Problem, REQUEUE_APPLIED, ReadyEvent, Reason, SelectorLabels, log_read_failure,
        publish_event,
    },
};

pub(super) async fn reconciler(
    object: Arc<OnionBalance>,
    ctx: Arc<Context<Config>>,
) -> Result<Action> {
    let namespace = object.try_namespace()?;

    let config_yaml = generate_config_yaml(&object);
    let torrc = generate_torrc(&object, &ctx.config);

    let labels = object.try_labels()?;
    let selector_labels = object.try_selector_labels()?;

    let spec = validate_spec(&object);

    let applied: Result<_, Failure> = async {
        let onion_key = reconcile_onion_key(&ctx.api(namespace), &object).await?;

        let deployment = if spec.is_ok()
            && let Ok(onion_key) = &onion_key
            && let Some(key_id) = onion_key.key_id()
            && let Ok(torrc) = &torrc
        {
            let secret = generate_secret(&object, &labels, torrc, &config_yaml);
            let config_hash = ConfigHash::new(secret.data.as_ref(), Some(key_id));

            reconcile_secret(&ctx.api(namespace), &object, secret).await?;

            let deployment = reconcile_deployment(
                &ctx.api(namespace),
                &ctx.config,
                &object,
                &config_hash,
                &labels,
                &selector_labels,
                onion_key,
            )
            .await?;

            reconcile_config_maps(&ctx.api(namespace), &object).await?;

            deployment
        } else {
            ctx.api::<Deployment>(namespace)
                .get_opt(object.deployment_name())
                .await
                .inspect_err(log_read_failure::<Deployment>)
                .ok()
                .flatten()
        };

        Ok(Applied {
            deployment,
            onion_key,
        })
    }
    .await;

    let state = State {
        applied,
        spec,
        torrc: torrc.map(|_| ()),
    };

    if state
        .applied
        .as_ref()
        .err()
        .is_none_or(|failure| ctx.should_report(object.as_ref(), failure))
    {
        reconcile_onion_balance(&ctx.api(namespace), &ctx.recorder, &object, &state).await?;
    }

    ctx.finish(object.as_ref(), state.applied)?;

    Ok(Action::requeue(REQUEUE_APPLIED))
}

/// Whether the spec holds what the schema checks, for an `OnionBalance` stored before it did.
fn validate_spec(object: &OnionBalance) -> Result<(), Problem> {
    if object.spec.onion_services.len() > usize::from(MAX_ONION_SERVICES) {
        return Err(too_many_onion_services("spec.onionServices"));
    }

    if let Some(index) = object
        .spec
        .onion_services
        .iter()
        .position(|onion_service| !onion_service.onion_key.hostname.is_valid())
    {
        return Err(Problem::new(
            Reason::HostnameMalformed,
            format!("spec.onionServices[{index}].onionKey.hostname is not an onion address."),
        ));
    }

    Ok(())
}

async fn reconcile_onion_key(
    api: &Api<OnionKey>,
    object: &OnionBalance,
) -> Result<Result<OnionKey, Problem>, Failure> {
    let onion_key = api
        .get_opt(object.onion_key_name())
        .await
        .map_err(|error| api.failure(object.onion_key_name(), error))?;

    Ok(onion_key_outcome(object.onion_key_name(), onion_key))
}

/// Deletes the `ConfigMaps` that held the configuration before it moved to a Secret.
async fn reconcile_config_maps(api: &Api<ConfigMap>, object: &OnionBalance) -> Result<(), Failure> {
    let failed = |error| api.failure_for_all(error);
    api.sync(object, Vec::new()).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_deployment(
    api: &Api<Deployment>,
    config: &Config,
    object: &OnionBalance,
    config_hash: &ConfigHash,
    labels: &Labels,
    selector_labels: &SelectorLabels,
    onion_key: &OnionKey,
) -> Result<Option<Deployment>, Failure> {
    let failed = |error| api.failure(object.deployment_name(), error);
    let deployment = generate_deployment(
        object,
        config,
        config_hash,
        labels,
        selector_labels,
        onion_key,
    );
    let mut deployments = api.sync(object, vec![deployment]).await.map_err(failed)?;
    Ok(deployments.pop())
}

async fn reconcile_secret(
    api: &Api<Secret>,
    object: &OnionBalance,
    secret: Secret,
) -> Result<(), Failure> {
    let name = object.secret_name();
    let failed = |error| api.failure((&name).into(), error);
    api.sync(object, vec![secret]).await.map_err(failed)?;
    Ok(())
}

async fn reconcile_onion_balance(
    api: &Api<OnionBalance>,
    recorder: &Recorder,
    object: &OnionBalance,
    state: &State,
) -> Result<()> {
    let previous = object.conditions();

    let status = OnionBalanceStatus {
        conditions: previous.merge_from(&state.conditions(
            object.deployment_name(),
            object.meta().generation,
            Timestamp::now(),
        )),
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

    use http::{Method, StatusCode};
    use kube::core::ObjectMeta;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        controllers::onion_balance::crd::{
            OnionBalanceSpec, OnionBalanceSpecOnionKey, OnionBalanceSpecOnionService,
            OnionBalanceSpecOnionServiceOnionKey,
        },
        kubernetes::{
            ApiServer, ImageConfig, IpFamily, pod::layout::CONFIG_YAML_KEY, ready_condition,
        },
        telemetry::TestMetrics,
        tor::Hostname,
    };

    const CONFIG_MAPS_OWNED: &str = "/api/v1/namespaces/shop/configmaps?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D7a1c3e5b-8d2f-4b6a-9c0e-5f4d3b2a1c8e";
    const DEPLOYMENT: &str = "/apis/apps/v1/namespaces/shop/deployments/web";
    const DEPLOYMENT_APPLY: &str =
        "/apis/apps/v1/namespaces/shop/deployments/web?&force=true&fieldManager=tor-operator";
    const DEPLOYMENTS_OWNED: &str = "/apis/apps/v1/namespaces/shop/deployments?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D7a1c3e5b-8d2f-4b6a-9c0e-5f4d3b2a1c8e";
    const EVENTS: &str = "/apis/events.k8s.io/v1/namespaces/shop/events?";
    const ONION_KEY: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys/web-key";
    const ONION_BALANCE_STATUS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionbalances/web/status?&fieldManager=tor-operator";

    const SECRET: &str = "/api/v1/namespaces/shop/secrets/web-onionbalance";
    const SECRET_APPLY: &str =
        "/api/v1/namespaces/shop/secrets/web-onionbalance?&force=true&fieldManager=tor-operator";
    const SECRETS_OWNED: &str = "/api/v1/namespaces/shop/secrets?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D7a1c3e5b-8d2f-4b6a-9c0e-5f4d3b2a1c8e";

    struct Children {
        deployment: Value,
        secret: Value,
    }

    /// Answers a first reconcile's requests for its `OnionKey` and children,
    /// creating each child, and returns them as created, with the Deployment
    /// available.
    async fn create_children(api_server: &mut ApiServer) -> Children {
        api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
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
                    "availableReplicas": 1,
                    "observedGeneration": 1,
                    "replicas": 1,
                    "updatedReplicas": 1,
                }),
            )
            .await;
        api_server.list(CONFIG_MAPS_OWNED, &[]).await;
        Children { deployment, secret }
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
                onion_balance_image: image(),
                tor_image: image(),
                tor_operator_image: image(),
            },
            TestMetrics::new().metrics,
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
                "keyId": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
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
                        hostname: Hostname::example(),
                    },
                }],
                ..Default::default()
            },
            status: None,
        })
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
    async fn reconciler_changed_key_returns_changed_pod_template() {
        // Arrange
        let object = onion_balance();
        let mut changed_onion_key = onion_key();
        changed_onion_key["status"]["keyId"] =
            json!("60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752");

        // Act
        let mut templates = Vec::new();
        for onion_key in [onion_key(), changed_onion_key] {
            let (client, mut api_server) = ApiServer::new();
            let (_, deployment) =
                tokio::join!(reconciler(Arc::clone(&object), context(client)), async {
                    api_server.ok(Method::GET, ONION_KEY, &onion_key).await;
                    api_server.list(SECRETS_OWNED, &[]).await;
                    api_server
                        .error(Method::GET, SECRET, StatusCode::NOT_FOUND)
                        .await;
                    api_server.echo(Method::PATCH, SECRET_APPLY).await;
                    api_server.list(DEPLOYMENTS_OWNED, &[]).await;
                    api_server
                        .error(Method::GET, DEPLOYMENT, StatusCode::NOT_FOUND)
                        .await;
                    let deployment = api_server.echo(Method::PATCH, DEPLOYMENT_APPLY).await;
                    api_server.list(CONFIG_MAPS_OWNED, &[]).await;
                    api_server
                        .patch_status(ONION_BALANCE_STATUS, object.as_ref())
                        .await;
                    deployment
                });
            templates.push(deployment["spec"]["template"].clone());
        }

        // Assert
        assert_ne!(templates[0], templates[1]);
    }

    #[tokio::test]
    async fn reconciler_malformed_onion_service_hostname_returns_hostname_malformed_status() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let ctx = context(client);
        let mut object = onion_balance();
        let onion_services = &mut Arc::make_mut(&mut object).spec.onion_services;
        onion_services.push(OnionBalanceSpecOnionService {
            onion_key: OnionBalanceSpecOnionServiceOnionKey {
                hostname: Hostname::new("instance.onion".into()),
            },
        });

        // Act
        let (_, status) = tokio::join!(reconciler(Arc::clone(&object), ctx), async {
            api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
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
        let actual = &status["status"]["conditions"][0];
        assert_eq!(
            (&actual["reason"], &actual["message"]),
            (
                &json!("HostnameMalformed"),
                &json!("spec.onionServices[1].onionKey.hostname is not an onion address.")
            )
        );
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
        let (actual, (deployment, secret, status, ready_event)) =
            tokio::join!(reconciler(Arc::clone(&object), ctx), async {
                let children = create_children(&mut api_server).await;
                let status = api_server
                    .patch_status(ONION_BALANCE_STATUS, object.as_ref())
                    .await;
                let ready_event = api_server.echo(Method::POST, EVENTS).await;
                api_server.no_more_requests().await;
                (children.deployment, children.secret, status, ready_event)
            });

        // Assert
        assert_eq!(actual.unwrap(), Action::requeue(Duration::from_hours(1)));
        let secret: Secret = serde_json::from_value(secret).unwrap();
        let config_yaml = &secret.data.unwrap()[CONFIG_YAML_KEY].0;
        assert!(
            String::from_utf8_lossy(config_yaml)
                .contains(&format!("address: {}", Hostname::example()))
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
        assert_eq!(
            secret_names,
            ["web-secret", "web-onionbalance", "web-onionbalance"]
        );
        assert_eq!(
            (
                &status["status"]["hostname"],
                &status["status"]["observedGeneration"]
            ),
            (&json!("example.onion"), &json!(1))
        );
        assert_eq!(ready_condition(&status), (&json!("True"), &json!("Ready")));
        assert_eq!(ready_event["reason"], "Ready");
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
            api_server.ok(Method::GET, ONION_KEY, &onion_key()).await;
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
        let actual = &status["status"]["conditions"][0];
        assert_eq!(
            (&actual["reason"], &actual["message"]),
            (
                &json!("TooManyOnionServices"),
                &json!(
                    "spec.onionServices asks for more than 10 OnionServices, and tor clients reject an address with more."
                )
            )
        );
    }

    #[tokio::test]
    async fn reconciler_unchanged_children_returns_ready_without_writing_status() {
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
        let mut object = onion_balance();
        let onion_services = &mut Arc::make_mut(&mut object).spec.onion_services;
        *onion_services = vec![onion_services[0].clone(); MAX_ONION_SERVICES.into()];

        // Act
        let actual = validate_spec(&object);

        // Assert
        assert_eq!(actual, Ok(()));
    }
}
