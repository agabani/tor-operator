use std::{collections::BTreeMap, time::Instant};

use kube::{
    api::{DeleteParams, Preconditions},
    core::{ObjectList, Status},
};
use tracing::field;

use crate::{
    Error, Result,
    kubernetes::{Failure, KubernetesResource, Object, ResourceName, ResourceNameBuf, answered},
    telemetry::{attribute, in_span, metrics::Metrics},
};

pub(crate) struct Api<K> {
    api: kube::Api<K>,
    metrics: Metrics,
}

impl<R> Api<R> {
    pub(crate) fn new(api: kube::Api<R>, metrics: Metrics) -> Self {
        Self { api, metrics }
    }
}

impl<R> Api<R>
where
    R: KubernetesResource
        + Clone
        + std::fmt::Debug
        + serde::de::DeserializeOwned
        + serde::Serialize,
{
    pub(crate) async fn delete_many<O>(&self, object: &O, resources: Vec<R>) -> Result<()>
    where
        O: Object + KubernetesResource,
    {
        futures::future::try_join_all(
            resources
                .into_iter()
                .map(|resource| self.delete(object, resource)),
        )
        .await
        .map(|_| ())
    }

    /// Why reconciling the resource with `name` failed.
    #[expect(
        clippy::unused_self,
        reason = "ties the kind in the message to the one being reconciled"
    )]
    pub(crate) fn failure(&self, name: ResourceName<'_>, error: Error) -> Failure {
        Failure::new(&R::kind(&()), name, error)
    }

    /// Why reconciling a group of resources failed, where the error knows which one did.
    #[expect(
        clippy::unused_self,
        reason = "ties the kind in the message to the one being reconciled"
    )]
    pub(crate) fn failure_for_all(&self, error: Error) -> Failure {
        Failure::for_all(&format!("{}s", R::kind(&())), error)
    }

    pub(crate) async fn update_status<O>(&self, object: &O, status: &O::Status) -> Result<()>
    where
        O: Object + KubernetesResource,
    {
        match object.status() {
            Some(api_status) if status == api_status => {}
            _ => {
                self.patch_status(object, status).await?;
            }
        }

        Ok(())
    }

    /// Deletes `resource` if `object` owns it, and only as long as it is the same resource, not
    /// another created with its name since. One already gone counts as deleted.
    async fn delete<O>(&self, object: &O, resource: R) -> Result<()>
    where
        O: Object + KubernetesResource,
    {
        if !resource.belongs_to(object)? {
            return Ok(());
        }

        let name = resource.try_name()?;
        let params = DeleteParams {
            preconditions: Some(Preconditions {
                resource_version: None,
                uid: Some(resource.try_uid()?.to_string()),
            }),
            ..Default::default()
        };
        match self
            .request(
                "delete",
                Some(name),
                self.api.delete(name.as_str(), &params),
            )
            .await
        {
            Ok(_) => log_change(&resource, "deleted"),
            Err(Error::Kube(kube::Error::Api(status))) if is_missing(&status, name.as_str()) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    pub(crate) async fn get_opt(&self, name: ResourceName<'_>) -> Result<Option<R>> {
        self.request("get", Some(name), self.api.get_opt(name.as_str()))
            .await
    }

    pub(crate) async fn list<O>(&self, object: &O) -> Result<ObjectList<R>>
    where
        O: Object + KubernetesResource,
    {
        let params = object.try_owned_list_params()?;
        self.request("list", None, self.api.list(&params)).await
    }

    async fn patch<O>(&self, object: &O, resource: &R) -> Result<R>
    where
        O: Object + KubernetesResource,
    {
        let name = resource.try_name()?;
        self.request(
            "patch",
            Some(name),
            self.api.patch(
                name.as_str(),
                &object.patch_params(),
                &kube::api::Patch::Apply(&resource),
            ),
        )
        .await
    }

    async fn patch_status<O>(&self, object: &O, status: &O::Status) -> Result<()>
    where
        O: Object + KubernetesResource,
    {
        let name = object.try_name()?;
        self.request(
            "patch",
            Some(name),
            self.api.patch_status(
                name.as_str(),
                &object.patch_status_params(),
                &object.patch_status(status),
            ),
        )
        .await
        .map_err(|error| match error {
            Error::Kube(kube::Error::Api(status)) if is_missing(&status, name.as_str()) => {
                Error::ResourceDeleted
            }
            error => error,
        })?;
        Ok(())
    }

    /// Sends `request`, timed and in a span of its own.
    async fn request<T>(
        &self,
        verb: &'static str,
        name: Option<ResourceName<'_>>,
        request: impl Future<Output = kube::Result<T>>,
    ) -> Result<T> {
        let span = tracing::info_span!(
            "request",
            otel.kind = "client",
            otel.name = format!("{verb} {}", R::kind(&())),
            { attribute::OBJECT_KIND } = %R::kind(&()),
            { attribute::OBJECT_NAME } = name.map(field::display),
        );

        let started = Instant::now();
        let response = in_span(span, answered(request)).await;
        self.metrics
            .record_request::<R>(verb, started.elapsed(), response.as_ref().err());
        response
    }
}

impl<R> Api<R>
where
    R: KubernetesResource
        + Clone
        + std::fmt::Debug
        + serde::de::DeserializeOwned
        + serde::Serialize,
{
    /// Applies `resources`, makes `object` their owner, and deletes the others it owns.
    ///
    /// Returns what is live now, in the order of `resources`.
    pub(crate) async fn sync<O>(&self, object: &O, resources: Vec<R>) -> Result<Vec<R>>
    where
        O: Object + KubernetesResource,
    {
        let (applied, others) = self.update(object, resources).await?;
        self.delete_many(object, others).await?;
        Ok(applied)
    }

    /// Like [`Self::sync`], but also returns the others instead of deleting them.
    pub(crate) async fn update<O>(&self, object: &O, resources: Vec<R>) -> Result<(Vec<R>, Vec<R>)>
    where
        O: Object + KubernetesResource,
    {
        let span = tracing::info_span!(
            "apply",
            otel.name = format!("apply {}", R::kind(&())),
            { attribute::OBJECT_KIND } = %R::kind(&()),
        );

        in_span(span, async {
            let resources = resources
                .into_iter()
                .map(|resource| resource.try_with_owner(object))
                .collect::<Result<Vec<_>>>()?;

            let mut owned = self
                .list(object)
                .await?
                .into_iter()
                .map(|live| Ok((live.try_name()?.into(), live)))
                .collect::<Result<BTreeMap<ResourceNameBuf, _>>>()?;

            let mut pending = Vec::with_capacity(resources.len());
            for resource in &resources {
                let live = owned.remove(resource.try_name()?.as_str());
                pending.push(self.apply(object, resource, live));
            }
            let applied = futures::future::try_join_all(pending).await?;

            Ok((applied, owned.into_values().collect()))
        })
        .await
    }

    /// Applies `resource`, unless something that `object` doesn't own has its name.
    ///
    /// Returns what is live now.
    async fn apply<O>(&self, object: &O, resource: &R, owned: Option<R>) -> Result<R>
    where
        O: Object + KubernetesResource,
    {
        let live = match owned {
            Some(live) => Some(live),
            // Something that `object` doesn't own can have the name.
            None => self.get_opt(resource.try_name()?).await?,
        };
        if let Some(live) = &live
            && !live.belongs_to(object)?
        {
            return Err(Error::NameConflict(live.name_any()));
        }

        let applied = self.patch(object, resource).await?;
        match live {
            None => log_change(resource, "created"),
            Some(live) if live.resource_version() != applied.resource_version() => {
                log_change(resource, "updated");
            }
            Some(_) => {}
        }
        Ok(applied)
    }
}

fn log_change<R>(resource: &R, change: &'static str)
where
    R: KubernetesResource,
{
    tracing::info!(
        name: "tor_operator.object.changed",
        { { attribute::OBJECT_KIND } = %R::kind(&()), { attribute::OBJECT_NAME } = resource.name_any() },
        "{change}"
    );
}

/// For a read that a reconcile can do without.
pub(crate) fn log_read_failure<R>(error: &Error)
where
    R: KubernetesResource,
{
    tracing::warn!(
        name: "tor_operator.object.read_failed",
        { { attribute::ERROR_TYPE } = %error.error_type(), { attribute::OBJECT_KIND } = %R::kind(&()) },
        "failed to read: {error}"
    );
}

/// Whether Kubernetes answered that `name` doesn't exist, and not that it doesn't know the path.
fn is_missing(status: &Status, name: &str) -> bool {
    status.is_not_found()
        && status
            .details
            .as_ref()
            .is_some_and(|details| details.name == name)
}

#[cfg(test)]
mod tests {
    use http::{Method, StatusCode};
    use k8s_openapi::api::core::v1::ConfigMap;
    use kube::{ResourceExt, core::ObjectMeta};
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret, OnionKeyStatus},
        kubernetes::ApiServer,
        telemetry::{TestMetrics, exported_spans, logged, span_attribute},
        tor::Hostname,
    };

    const CONFIG_MAP: &str = "/api/v1/namespaces/shop/configmaps/web";
    const CONFIG_MAP_APPLY: &str =
        "/api/v1/namespaces/shop/configmaps/web?&force=true&fieldManager=tor-operator";
    const CONFIG_MAPS_OWNED: &str = "/api/v1/namespaces/shop/configmaps?&labelSelector=tor.agabani.co.uk%2Fowned-by%3D4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11";
    const ONION_KEY_STATUS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/onionkeys/web/status?&fieldManager=tor-operator";
    const STALE_CONFIG_MAP: &str = "/api/v1/namespaces/shop/configmaps/stale?";

    fn api<K>(client: kube::Client) -> Api<K>
    where
        K: kube::Resource<Scope = k8s_openapi::NamespaceResourceScope>,
        K::DynamicType: Default,
    {
        Api::new(
            kube::Api::namespaced(client, "shop"),
            TestMetrics::new().metrics,
        )
    }

    fn config_map(name: &str, torrc: &str) -> ConfigMap {
        ConfigMap {
            data: Some(BTreeMap::from([("torrc".into(), torrc.into())])),
            metadata: ObjectMeta {
                name: Some(name.into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn config_map_apply(name: &str) -> String {
        format!("/api/v1/namespaces/shop/configmaps/{name}?&force=true&fieldManager=tor-operator")
    }

    fn live(config_map: ConfigMap) -> Value {
        let mut live = json!(config_map.try_with_owner(&owner()).unwrap());
        live["metadata"]["labels"]["team"] = json!("shop");
        live["metadata"]["resourceVersion"] = json!("7");
        live["metadata"]["uid"] = json!("0e5d7c1a-2b3c-4d5e-8f90-a1b2c3d4e5f6");
        live
    }

    fn owner() -> OnionKey {
        OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("web".into()),
                namespace: Some("shop".into()),
                uid: Some("4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: true,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        }
    }

    fn torrc(config_map: &ConfigMap) -> &str {
        &config_map.data.as_ref().unwrap()["torrc"]
    }

    #[tokio::test]
    async fn failure_for_all_returns_its_kinds() {
        // Arrange
        let (client, _) = ApiServer::new();
        let api = api::<ConfigMap>(client);

        // Act
        let actual = api.failure_for_all(Error::MissingObjectKey("uid"));

        // Assert
        assert_eq!(
            actual.problem.message,
            "Failed to reconcile ConfigMaps: missing object key: uid."
        );
    }

    #[tokio::test]
    async fn failure_returns_its_kind() {
        // Arrange
        let (client, _) = ApiServer::new();
        let api = api::<ConfigMap>(client);

        // Act
        let actual = api.failure(ResourceName::new("web"), Error::MissingObjectKey("uid"));

        // Assert
        assert_eq!(
            actual.problem.message,
            "Failed to reconcile ConfigMap \"web\": missing object key: uid."
        );
    }

    #[tokio::test(start_paused = true)]
    async fn get_opt_no_answer_returns_request_timeout() {
        // Arrange
        let (client, _api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let resource = config_map("web", "SocksPort 0");

        // Act
        let actual = api.get_opt(resource.try_name().unwrap()).await;

        // Assert
        assert!(
            actual.is_err_and(|error| error.error_type() == "timeout"),
            "expected a timeout"
        );
    }

    #[tokio::test]
    async fn get_opt_rejected_returns_duration_with_status_code() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let test = TestMetrics::new();
        let api =
            Api::<ConfigMap>::new(kube::Api::namespaced(client, "shop"), test.metrics.clone());
        let name = "web".to_owned();

        // Act
        let _ = tokio::join!(
            api.get_opt((&name).into()),
            api_server.error(Method::GET, CONFIG_MAP, StatusCode::FORBIDDEN),
        );
        let actual = test.series("tor_operator.kubernetes.request.duration");

        // Assert
        assert_eq!(
            actual,
            [
                "error.type=403 tor_operator.kubernetes.verb=get tor_operator.object.kind=ConfigMap 1"
            ]
        );
    }

    #[tokio::test]
    async fn sync_changed_resource_returns_it_after_patching() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 9050")];

        // Act
        let (actual, patch) = tokio::join!(api.sync(&owner, resources), async {
            api_server
                .list(
                    CONFIG_MAPS_OWNED,
                    &[&live(config_map("web", "SocksPort 0"))],
                )
                .await;
            let patch = api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
            api_server.no_more_requests().await;
            patch
        });

        // Assert
        assert_eq!(patch["data"]["torrc"], "SocksPort 9050");
        assert_eq!(torrc(&actual.unwrap()[0]), "SocksPort 9050");
    }

    #[tokio::test]
    async fn sync_changed_resource_returns_it_logged_as_updated() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 9050")];
        let stored = live(config_map("web", "SocksPort 0"));

        // Act
        let (actual, ()) = tokio::join!(logged(api.sync(&owner, resources)), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stored]).await;
            api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
        });

        // Assert
        assert_eq!(
            actual,
            [
                r#"INFO apply{tor_operator.object.kind=ConfigMap}: updated tor_operator.object.kind=ConfigMap tor_operator.object.name="web""#
            ]
        );
    }

    #[tokio::test]
    async fn sync_created_and_deleted_resources_returns_each_logged() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let stale = live(config_map("stale", "SocksPort 0"));

        // Act
        let (actual, ()) = tokio::join!(logged(api.sync(&owner, resources)), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stale]).await;
            api_server
                .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
                .await;
            api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
            api_server
                .ok(Method::DELETE, STALE_CONFIG_MAP, &stale)
                .await;
        });

        // Assert
        assert_eq!(
            actual,
            [
                r#"INFO apply{tor_operator.object.kind=ConfigMap}: created tor_operator.object.kind=ConfigMap tor_operator.object.name="web""#,
                r#"INFO deleted tor_operator.object.kind=ConfigMap tor_operator.object.name="stale""#,
            ]
        );
    }

    #[tokio::test]
    async fn sync_patch_without_a_new_resource_version_returns_nothing_logged() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let stored = live(config_map("web", "SocksPort 0"));

        // Act
        let (actual, _) = tokio::join!(logged(api.sync(&owner, resources)), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stored]).await;
            api_server
                .ok(Method::PATCH, CONFIG_MAP_APPLY, &stored)
                .await
        });

        // Assert
        assert_eq!(actual, Vec::<String>::new());
    }

    #[tokio::test]
    async fn sync_removed_label_returns_a_patch_without_it() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let live = live(config_map("web", "SocksPort 0"));

        // Act
        let (_, actual) = tokio::join!(api.sync(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&live]).await;
            api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await
        });

        // Assert
        assert_eq!(actual["metadata"]["labels"].get("team"), None);
    }

    #[tokio::test]
    async fn sync_resource_without_data_returns_it_after_patching() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let empty = live(ConfigMap {
            data: None,
            ..config_map("web", "")
        });

        // Act
        let (actual, ()) = tokio::join!(api.sync(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&empty]).await;
            api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(torrc(&actual.unwrap()[0]), "SocksPort 0");
    }

    #[tokio::test]
    async fn sync_several_resources_returns_them_in_the_order_given() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![
            config_map("web-2", "SocksPort 0"),
            config_map("web-10", "SocksPort 0"),
        ];
        let second = live(config_map("web-2", "SocksPort 0"));
        let tenth = live(config_map("web-10", "SocksPort 0"));

        // Act
        let (actual, ()) = tokio::join!(api.sync(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&tenth, &second]).await;
            api_server
                .concurrent(2, |requests| {
                    requests.echo(Method::PATCH, &config_map_apply("web-10"));
                    requests.echo(Method::PATCH, &config_map_apply("web-2"));
                })
                .await;
        });

        // Assert
        let actual: Vec<_> = actual.unwrap().iter().map(ResourceExt::name_any).collect();
        assert_eq!(actual, ["web-2", "web-10"]);
    }

    #[tokio::test]
    async fn sync_unwanted_owned_resource_already_gone_returns_without_it() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let stale = live(config_map("stale", "SocksPort 0"));

        // Act
        let (actual, _) = tokio::join!(api.sync(&owner, vec![]), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stale]).await;
            api_server
                .not_found(Method::DELETE, STALE_CONFIG_MAP, "stale")
                .await
        });

        // Assert
        assert_eq!(actual.unwrap(), Vec::<ConfigMap>::new());
    }

    #[tokio::test]
    async fn sync_unwanted_owned_resource_returns_it_deleted_only_if_its_uid_is_unchanged() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let stale = live(config_map("stale", "SocksPort 0"));

        // Act
        let (_, actual) = tokio::join!(api.sync(&owner, Vec::new()), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stale]).await;
            api_server
                .ok(Method::DELETE, STALE_CONFIG_MAP, &stale)
                .await
        });

        // Assert
        assert_eq!(
            actual["preconditions"],
            json!({ "uid": "0e5d7c1a-2b3c-4d5e-8f90-a1b2c3d4e5f6" })
        );
    }

    #[tokio::test]
    async fn sync_unwanted_owned_resource_returns_without_it_after_deleting_it() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let stale = live(config_map("stale", "SocksPort 0"));

        // Act
        let (actual, ()) = tokio::join!(api.sync(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stale]).await;
            api_server
                .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
                .await;
            api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
            api_server
                .ok(Method::DELETE, STALE_CONFIG_MAP, &stale)
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        let actual = actual.unwrap();
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].metadata.name.as_deref(), Some("web"));
    }

    #[tokio::test]
    async fn sync_unwanted_resource_labelled_as_owned_returns_it_kept() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let mut labelled = live(config_map("stale", "SocksPort 0"));
        labelled["metadata"]["ownerReferences"] = json!([]);

        // Act
        let (actual, ()) = tokio::join!(api.sync(&owner, Vec::new()), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&labelled]).await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(actual.unwrap(), []);
    }

    #[tokio::test]
    async fn sync_without_resources_returns_nothing_after_deleting_every_owned_resource() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let stale = live(config_map("stale", "SocksPort 0"));

        // Act
        let (actual, ()) = tokio::join!(api.sync(&owner, Vec::new()), async {
            api_server.list(CONFIG_MAPS_OWNED, &[&stale]).await;
            api_server
                .ok(Method::DELETE, STALE_CONFIG_MAP, &stale)
                .await;
            api_server.no_more_requests().await;
        });

        // Assert
        assert_eq!(actual.unwrap(), []);
    }

    #[tokio::test]
    async fn update_orphaned_resource_returns_name_conflict() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let mut orphan = json!(config_map("web", "SocksPort 0"));
        orphan["metadata"]["labels"] = json!({
            "app.kubernetes.io/managed-by": "tor-operator",
            "tor.agabani.co.uk/owned-by": "4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11",
        });

        // Act
        let (actual, ()) = tokio::join!(api.update(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[]).await;
            api_server.ok(Method::GET, CONFIG_MAP, &orphan).await;
            api_server.no_more_requests().await;
        });

        // Assert
        let Err(Error::NameConflict(actual)) = actual else {
            panic!("expected NameConflict, got {actual:?}");
        };
        assert_eq!(actual, "web");
    }

    #[tokio::test]
    async fn update_rejected_patch_returns_request_span_with_error_type() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let update = api.update(&owner, vec![config_map("web", "SocksPort 0")]);

        // Act
        let ((_, spans), ()) = tokio::join!(exported_spans(update), async {
            api_server.list(CONFIG_MAPS_OWNED, &[]).await;
            api_server
                .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
                .await;
            api_server
                .error(Method::PATCH, CONFIG_MAP_APPLY, StatusCode::FORBIDDEN)
                .await;
        });

        // Assert
        let patch = spans.iter().find(|span| span.name == "patch ConfigMap");
        assert_eq!(
            span_attribute(patch.unwrap(), attribute::ERROR_TYPE),
            Some("403".into())
        );
    }

    #[tokio::test]
    async fn update_resource_of_another_owner_returns_name_conflict() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let mut other = live(config_map("web", "SocksPort 0"));
        other["metadata"]["labels"] = json!({ "app.kubernetes.io/managed-by": "tor-operator" });
        other["metadata"]["ownerReferences"][0]["uid"] =
            json!("7b2e1d3f-4c5e-4f6a-9b0c-1d2e3f4a5b6c");

        // Act
        let (actual, ()) = tokio::join!(api.update(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[]).await;
            api_server.ok(Method::GET, CONFIG_MAP, &other).await;
            api_server.no_more_requests().await;
        });

        // Assert
        let Err(Error::NameConflict(actual)) = actual else {
            panic!("expected NameConflict, got {actual:?}");
        };
        assert_eq!(actual, "web");
    }

    #[tokio::test]
    async fn update_returns_request_spans_in_the_span_of_their_kind() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let update = api.update(&owner, vec![config_map("web", "SocksPort 0")]);

        // Act
        let ((_, spans), ()) = tokio::join!(exported_spans(update), async {
            api_server.list(CONFIG_MAPS_OWNED, &[]).await;
            api_server
                .error(Method::GET, CONFIG_MAP, StatusCode::NOT_FOUND)
                .await;
            api_server.echo(Method::PATCH, CONFIG_MAP_APPLY).await;
        });

        // Assert
        let apply = spans.last().unwrap();
        let actual = spans
            .iter()
            .filter(|span| span.parent_span_id == apply.span_context.span_id())
            .map(|span| span.name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(
            (apply.name.as_ref(), actual),
            (
                "apply ConfigMap",
                vec!["list ConfigMap", "get ConfigMap", "patch ConfigMap"]
            )
        );
    }

    #[tokio::test]
    async fn update_status_another_object_missing_returns_kubernetes_error() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<OnionKey>(client);
        let object = owner();
        let status = OnionKeyStatus::default();

        // Act
        let (actual, _) = tokio::join!(
            api.update_status(&object, &status),
            api_server.not_found(Method::PATCH, ONION_KEY_STATUS, "shop"),
        );

        // Assert
        assert_eq!(actual.unwrap_err().error_type(), "404");
    }

    #[tokio::test]
    async fn update_status_deleted_object_returns_resource_deleted() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<OnionKey>(client);
        let object = owner();
        let status = OnionKeyStatus::default();

        // Act
        let (actual, _) = tokio::join!(
            api.update_status(&object, &status),
            api_server.not_found(Method::PATCH, ONION_KEY_STATUS, "web"),
        );

        // Assert
        assert_eq!(actual.unwrap_err().error_type(), "resource_deleted");
    }

    #[tokio::test]
    async fn update_status_unchanged_returns_without_patching() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<OnionKey>(client);
        let status = OnionKeyStatus {
            auto_generated: true,
            hostname: Some(Hostname::new("example.onion".into())),
            observed_generation: Some(1),
            ..Default::default()
        };
        let object = OnionKey {
            status: Some(status.clone()),
            ..owner()
        };

        // Act
        let (actual, ()) = tokio::join!(api.update_status(&object, &status), async {
            api_server.no_more_requests().await;
        });

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test]
    async fn update_status_unknown_path_returns_kubernetes_error() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<OnionKey>(client);
        let object = owner();
        let status = OnionKeyStatus::default();

        // Act
        let (actual, _) = tokio::join!(
            api.update_status(&object, &status),
            api_server.error(Method::PATCH, ONION_KEY_STATUS, StatusCode::NOT_FOUND),
        );

        // Assert
        assert_eq!(actual.unwrap_err().error_type(), "404");
    }

    #[tokio::test]
    async fn update_unmanaged_resource_returns_name_conflict() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let api = api::<ConfigMap>(client);
        let owner = owner();
        let resources = vec![config_map("web", "SocksPort 0")];
        let unmanaged = json!(config_map("web", "SocksPort 0"));

        // Act
        let (actual, ()) = tokio::join!(api.update(&owner, resources), async {
            api_server.list(CONFIG_MAPS_OWNED, &[]).await;
            api_server.ok(Method::GET, CONFIG_MAP, &unmanaged).await;
            api_server.no_more_requests().await;
        });

        // Assert
        let Err(Error::NameConflict(actual)) = actual else {
            panic!("expected NameConflict, got {actual:?}");
        };
        assert_eq!(actual, "web");
    }
}
