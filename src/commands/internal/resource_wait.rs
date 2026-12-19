use std::{process::ExitCode, str::FromStr, time::Duration};

use clap::Args;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::{
    Api, Client,
    api::{ApiResource, DynamicObject},
};
use serde::Deserialize;
use tokio::time::Instant;

use crate::{
    controllers::{
        onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService,
        tor_ingress::TorIngress, tor_proxy::TorProxy,
    },
    kubernetes::{Readiness, readiness},
};

#[derive(Args, Debug)]
pub struct ResourceWaitArgs {
    /// Resources to check, as `KIND/NAME` like `toringress/web`
    #[arg(required = true)]
    pub resources: Vec<Resource>,

    /// Namespace of the resources, instead of the client's default
    #[arg(long)]
    pub namespace: Option<String>,

    /// Seconds to keep trying before exiting 1 with the last error
    #[arg(long, default_value_t = 270)]
    pub timeout: u64,
}

/// Waits until the resources are Ready, or the timeout passes.
///
/// # Errors
///
/// Returns an error if the Kubernetes client can't be created.
pub async fn run(
    args: &ResourceWaitArgs,
) -> Result<ExitCode, Box<dyn std::error::Error + Send + Sync + 'static>> {
    let client = Client::try_default().await?;
    let namespace = args
        .namespace
        .as_deref()
        .unwrap_or(client.default_namespace());
    let mut reason = None;

    let result = wait(
        &client,
        namespace,
        &args.resources,
        Duration::from_secs(args.timeout),
        Duration::from_secs(5),
        |error| {
            let error = error.to_string();
            if reason.as_ref() != Some(&error) {
                tracing::info!(error =% error, "resource wait waiting");
                eprintln!("{error}");
                reason = Some(error);
            }
        },
    )
    .await;

    match result {
        Ok(messages) => {
            tracing::info!(resources =? args.resources, "resource wait passed");
            for message in messages {
                println!("{message}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            tracing::warn!(error =% error, "resource wait failed");
            eprintln!("{error}");
            Ok(ExitCode::FAILURE)
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// The resource could not be read.
    Get {
        resource: Resource,
        error: kube::Error,
    },

    /// The resource is not ready yet.
    NotReady { resource: Resource, detail: String },

    /// The resource is stalled: it needs a change before it can become ready.
    Stalled { resource: Resource, detail: String },

    /// No check passed before the timeout.
    TimedOut {
        last: Option<Box<Error>>,
        timeout: Duration,
    },
}

impl std::error::Error for Error {}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Get { resource, error } => write!(f, "{resource} could not be read: {error}"),
            Self::NotReady { resource, detail } => write!(f, "{resource} is not ready: {detail}"),
            Self::Stalled { resource, detail } => write!(f, "{resource} is stalled: {detail}"),
            Self::TimedOut { last, timeout } => {
                write!(f, "not ready after {}s", timeout.as_secs())?;
                if let Some(last) = last {
                    write!(f, ": {last}")?;
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    OnionBalance,
    OnionKey,
    OnionService,
    TorIngress,
    TorProxy,
}

impl Kind {
    fn api_resource(self) -> ApiResource {
        match self {
            Self::OnionBalance => ApiResource::erase::<OnionBalance>(&()),
            Self::OnionKey => ApiResource::erase::<OnionKey>(&()),
            Self::OnionService => ApiResource::erase::<OnionService>(&()),
            Self::TorIngress => ApiResource::erase::<TorIngress>(&()),
            Self::TorProxy => ApiResource::erase::<TorProxy>(&()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::OnionBalance => "onionbalance",
            Self::OnionKey => "onionkey",
            Self::OnionService => "onionservice",
            Self::TorIngress => "toringress",
            Self::TorProxy => "torproxy",
        }
    }
}

/// A resource to check, written `KIND/NAME` like `toringress/web`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub kind: Kind,
    pub name: String,
}

impl std::fmt::Display for Resource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.kind.name(), self.name)
    }
}

impl FromStr for Resource {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some((kind, name)) = s.split_once('/') else {
            return Err("expected KIND/NAME".to_string());
        };

        let kind = [
            Kind::OnionBalance,
            Kind::OnionKey,
            Kind::OnionService,
            Kind::TorIngress,
            Kind::TorProxy,
        ]
        .into_iter()
        .find(|f| f.name() == kind.to_lowercase())
        .ok_or_else(|| {
            format!(
                "unknown kind {kind:?}, expected onionbalance, onionkey, onionservice, toringress or torproxy"
            )
        })?;

        if name.is_empty() {
            return Err("expected a name after the /".to_string());
        }

        Ok(Self {
            kind,
            name: name.to_string(),
        })
    }
}

/// Reads a resource and returns its `Ready` message if it is ready.
///
/// # Errors
///
/// Returns an error when the resource cannot be read, is not ready or is
/// stalled.
pub async fn check(client: &Client, namespace: &str, resource: &Resource) -> Result<String, Error> {
    let api: Api<DynamicObject> =
        Api::namespaced_with(client.clone(), namespace, &resource.kind.api_resource());

    let object = api.get(&resource.name).await.map_err(|error| Error::Get {
        resource: resource.clone(),
        error,
    })?;

    outcome(resource, &object)
}

/// What an object's status says about whether it is ready.
fn outcome(resource: &Resource, object: &DynamicObject) -> Result<String, Error> {
    let status = object.data.get("status");
    let observed_generation = status
        .and_then(|status| status.get("observedGeneration"))
        .and_then(serde_json::Value::as_i64);
    let conditions: Vec<Condition> = status
        .and_then(|status| status.get("conditions"))
        .and_then(|conditions| Vec::<Condition>::deserialize(conditions).ok())
        .unwrap_or_default();

    let not_ready = |detail: String| Error::NotReady {
        resource: resource.clone(),
        detail,
    };

    match readiness(object.metadata.generation, observed_generation, &conditions) {
        Readiness::NotObserved => Err(not_ready(
            "the operator has not reported on it yet".to_string(),
        )),
        Readiness::NotReady(message) | Readiness::Progressing(message) => Err(not_ready(message)),
        Readiness::Ready => Ok(format!("{resource} is ready")),
        Readiness::Stalled(message) => Err(Error::Stalled {
            resource: resource.clone(),
            detail: message,
        }),
    }
}

/// Checks every resource every `interval` until all are ready or `timeout`
/// has passed, calling `on_error` with each failure.
///
/// # Errors
///
/// Returns [`Error::TimedOut`], with the last failure, when they were not
/// all ready in time. A stalled resource is waited on like any other, as a
/// Deployment past its progress deadline can still finish.
pub async fn wait(
    client: &Client,
    namespace: &str,
    resources: &[Resource],
    timeout: Duration,
    interval: Duration,
    mut on_error: impl FnMut(&Error),
) -> Result<Vec<String>, Error> {
    let deadline = Instant::now() + timeout;
    let mut last = None;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let attempt = async {
            let mut messages = vec![];
            for resource in resources {
                messages.push(check(client, namespace, resource).await?);
            }
            Ok(messages)
        };

        match tokio::time::timeout(remaining, attempt).await {
            Ok(Ok(messages)) => return Ok(messages),
            Ok(Err(error)) => {
                on_error(&error);
                last = Some(Box::new(error));
            }
            Err(_) => return Err(Error::TimedOut { last, timeout }),
        }

        if Instant::now() + interval >= deadline {
            return Err(Error::TimedOut { last, timeout });
        }
        tokio::time::sleep(interval).await;
    }
}

#[cfg(test)]
mod tests {
    use hyper::{Method, StatusCode};
    use k8s_openapi::{
        apimachinery::pkg::apis::meta::v1::{ObjectMeta, Time},
        jiff::Timestamp,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::kubernetes::ApiServer;

    const TOR_INGRESS: &str = "/apis/tor.agabani.co.uk/v1/namespaces/shop/toringresses/web";

    fn not_ready_body() -> Value {
        json!({
            "metadata": { "generation": 1, "name": "web" },
            "status": {
                "conditions": [ready("False", "OnionBalance \"web\" is not ready.")],
                "observedGeneration": 1,
            },
        })
    }

    fn ready_body() -> Value {
        json!({
            "metadata": { "generation": 1, "name": "web" },
            "status": {
                "conditions": [ready("True", "Ready.")],
                "observedGeneration": 1,
            },
        })
    }

    fn object(generation: i64, status: serde_json::Value) -> DynamicObject {
        DynamicObject {
            data: serde_json::Value::Object([("status".to_string(), status)].into_iter().collect()),
            metadata: ObjectMeta {
                generation: Some(generation),
                ..Default::default()
            },
            types: None,
        }
    }

    fn ready(status: &str, message: &str) -> Condition {
        Condition {
            last_transition_time: Time(Timestamp::from_second(1).unwrap()),
            message: message.into(),
            observed_generation: Some(1),
            reason: "Reason".into(),
            status: status.into(),
            type_: "Ready".into(),
        }
    }

    fn resource() -> Resource {
        Resource {
            kind: Kind::TorIngress,
            name: "web".into(),
        }
    }

    #[tokio::test]
    async fn check_every_kind_returns_ready() {
        for (kind, plural) in [
            (Kind::OnionBalance, "onionbalances"),
            (Kind::OnionKey, "onionkeys"),
            (Kind::OnionService, "onionservices"),
            (Kind::TorIngress, "toringresses"),
            (Kind::TorProxy, "torproxies"),
        ] {
            // Arrange
            let (client, mut api_server) = ApiServer::new();
            let resource = Resource {
                kind,
                name: "web".into(),
            };
            let body = ready_body();
            let uri = format!("/apis/tor.agabani.co.uk/v1/namespaces/shop/{plural}/web");

            // Act
            let (actual, _) = tokio::join!(
                check(&client, "shop", &resource),
                api_server.ok(Method::GET, &uri, &body)
            );

            // Assert
            assert_eq!(actual.unwrap(), format!("{}/web is ready", kind.name()));
        }
    }

    #[tokio::test]
    async fn check_not_found_returns_get_error() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let resource = resource();

        // Act
        let (actual, _) = tokio::join!(
            check(&client, "shop", &resource),
            api_server.error(Method::GET, TOR_INGRESS, StatusCode::NOT_FOUND)
        );

        // Assert
        let actual = actual.unwrap_err().to_string();
        assert!(
            actual.starts_with("toringress/web could not be read: "),
            "{actual}"
        );
    }

    #[test]
    fn outcome_no_status_returns_not_ready() {
        // Arrange
        let object = DynamicObject {
            data: json!({}),
            metadata: ObjectMeta {
                generation: Some(1),
                ..Default::default()
            },
            types: None,
        };

        // Act
        let actual = outcome(&resource(), &object).unwrap_err().to_string();

        // Assert
        assert_eq!(
            actual,
            "toringress/web is not ready: the operator has not reported on it yet"
        );
    }

    #[test]
    fn outcome_ready_false_returns_not_ready() {
        // Arrange
        let object = object(
            1,
            json!({
                "conditions": [ready("False", "OnionBalance \"web\" is not ready.")],
                "observedGeneration": 1,
            }),
        );

        // Act
        let actual = outcome(&resource(), &object).unwrap_err().to_string();

        // Assert
        assert_eq!(
            actual,
            "toringress/web is not ready: OnionBalance \"web\" is not ready."
        );
    }

    #[test]
    fn outcome_ready_true_returns_ready() {
        // Arrange
        let object = object(
            1,
            json!({
                "conditions": [ready("True", "Ready.")],
                "observedGeneration": 1,
            }),
        );

        // Act
        let actual = outcome(&resource(), &object).unwrap();

        // Assert
        assert_eq!(actual, "toringress/web is ready");
    }

    #[test]
    fn outcome_stalled_returns_stalled() {
        // Arrange
        let mut stalled = ready("True", "Apply rejected.");
        stalled.type_ = "Stalled".into();
        let object = object(
            1,
            json!({
                "conditions": [ready("False", "Apply rejected."), stalled],
                "observedGeneration": 1,
            }),
        );

        // Act
        let actual = outcome(&resource(), &object).unwrap_err().to_string();

        // Assert
        assert_eq!(actual, "toringress/web is stalled: Apply rejected.");
    }

    #[test]
    fn outcome_unobserved_generation_returns_not_ready() {
        // Arrange
        let object = object(
            2,
            json!({
                "conditions": [ready("True", "Ready.")],
                "observedGeneration": 1,
            }),
        );

        // Act
        let actual = outcome(&resource(), &object).unwrap_err().to_string();

        // Assert
        assert_eq!(
            actual,
            "toringress/web is not ready: the operator has not reported on it yet"
        );
    }

    #[test]
    fn resource_from_str_kind_and_name_returns_resource() {
        // Arrange
        let value = "TorIngress/web";

        // Act
        let actual = value.parse::<Resource>();

        // Assert
        assert_eq!(actual, Ok(resource()));
    }

    #[test]
    fn resource_from_str_no_name_returns_error() {
        // Arrange
        let value = "toringress/";

        // Act
        let actual = value.parse::<Resource>();

        // Assert
        assert_eq!(actual, Err("expected a name after the /".to_string()));
    }

    #[test]
    fn resource_from_str_no_slash_returns_error() {
        // Arrange
        let value = "web";

        // Act
        let actual = value.parse::<Resource>();

        // Assert
        assert_eq!(actual, Err("expected KIND/NAME".to_string()));
    }

    #[test]
    fn resource_from_str_unknown_kind_returns_error() {
        // Arrange
        let value = "deployment/web";

        // Act
        let actual = value.parse::<Resource>();

        // Assert
        assert_eq!(
            actual,
            Err("unknown kind \"deployment\", expected onionbalance, onionkey, onionservice, toringress or torproxy".to_string())
        );
    }

    #[tokio::test]
    async fn wait_not_ready_returns_timed_out() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let body = not_ready_body();
        let mut errors = vec![];
        let resources = [resource()];

        // Act
        let (actual, _) = tokio::join!(
            wait(
                &client,
                "shop",
                &resources,
                Duration::from_secs(1),
                Duration::from_secs(1),
                |error| errors.push(error.to_string()),
            ),
            api_server.ok(Method::GET, TOR_INGRESS, &body)
        );

        // Assert
        assert_eq!(
            actual.unwrap_err().to_string(),
            "not ready after 1s: toringress/web is not ready: OnionBalance \"web\" is not ready."
        );
        assert_eq!(
            errors,
            vec!["toringress/web is not ready: OnionBalance \"web\" is not ready."]
        );
    }

    #[tokio::test]
    async fn wait_not_ready_then_ready_returns_messages() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let mut errors = vec![];
        let resources = [resource()];

        // Act
        let (actual, ()) = tokio::join!(
            wait(
                &client,
                "shop",
                &resources,
                Duration::from_secs(60),
                Duration::from_millis(10),
                |error| errors.push(error.to_string()),
            ),
            async {
                api_server
                    .ok(Method::GET, TOR_INGRESS, &not_ready_body())
                    .await;
                api_server.ok(Method::GET, TOR_INGRESS, &ready_body()).await;
            }
        );

        // Assert
        assert_eq!(actual.unwrap(), vec!["toringress/web is ready"]);
        assert_eq!(
            errors,
            vec!["toringress/web is not ready: OnionBalance \"web\" is not ready."]
        );
    }

    #[tokio::test]
    async fn wait_unanswered_returns_timed_out() {
        // Arrange
        let (client, _api_server) = ApiServer::new();

        // Act
        let actual = wait(
            &client,
            "shop",
            &[resource()],
            Duration::from_secs(1),
            Duration::from_secs(1),
            |_| {},
        )
        .await;

        // Assert
        assert_eq!(actual.unwrap_err().to_string(), "not ready after 1s");
    }
}
