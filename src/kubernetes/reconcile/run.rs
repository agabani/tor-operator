use std::{
    collections::{HashMap, hash_map::Entry},
    fmt::{Debug, Display},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::StreamExt as _;
use kube::runtime::{
    Controller,
    controller::{self, Action},
};

use super::{Context, error_policy, observe, watch_backoff::WatchBackoff};
use crate::{
    Result,
    kubernetes::{KubernetesResource, Object, Scope},
    telemetry::{attribute, metrics::Metrics},
};

/// How many objects of one kind reconcile at once. Without a limit, all of them do when the
/// operator starts, each with its own connections to the Kubernetes API.
pub(crate) const CONCURRENCY: u16 = 16;

/// A watch that fails retries every few seconds, so the same error is not logged each time.
const LOG_AGAIN_AFTER: Duration = Duration::from_mins(5);

/// Runs `controller` until the operator is told to stop.
pub(crate) async fn run<O, C, F>(
    controller: Controller<O>,
    reconciler: impl Fn(Arc<O>, Arc<Context<C>>) -> F + Copy + Send + Sync + 'static,
    ctx: Context<C>,
    scope: &Scope,
) where
    O: Object
        + KubernetesResource
        + Clone
        + Debug
        + serde::de::DeserializeOwned
        + Send
        + Sync
        + 'static,
    C: Send + Sync + 'static,
    F: Future<Output = Result<Action>> + Send + 'static,
{
    let metrics = ctx.metrics.clone();
    metrics.observe_conditions(controller.store());
    metrics.record_watch_errors::<O>(0);
    let mut logged = LoggedErrors::default();
    let limit = Arc::clone(&scope.limit);
    let health = scope.health.register();

    let store = controller.store();
    let synced = async {
        if store.wait_until_ready().await.is_ok() {
            health.synced();
        }
    };

    let running = controller
        .with_config(controller::Config::default().concurrency(CONCURRENCY))
        .trigger_backoff(WatchBackoff::default())
        // Without the web server, which stops the operator first.
        .shutdown_on_signal()
        .run(
            move |object, ctx| {
                let limit = Arc::clone(&limit);
                async move {
                    let _permit = limit.acquire().await;
                    observe(reconciler, object, ctx).await
                }
            },
            error_policy,
            Arc::new(ctx),
        )
        .for_each(|result| {
            if let Err(controller::Error::QueueError(error)) = result {
                health.watch_failed(Instant::now());
                report_watch_error::<O>(&metrics, &mut logged, &error);
            }
            std::future::ready(())
        });

    futures::future::join(synced, running).await;
}

fn report_watch_error<O>(metrics: &Metrics, logged: &mut LoggedErrors, error: &impl Display)
where
    O: KubernetesResource,
{
    metrics.record_watch_errors::<O>(1);
    if logged.is_due(error.to_string(), Instant::now()) {
        tracing::warn!(
            name: "tor_operator.watch.failed",
            { { attribute::RESOURCE_KIND } = %O::kind(&()) },
            "failed to watch for changes: {error}"
        );
    }
}

/// When each error was last logged.
#[derive(Default)]
struct LoggedErrors(HashMap<String, Instant>);

impl LoggedErrors {
    fn is_due(&mut self, error: String, now: Instant) -> bool {
        self.0
            .retain(|_, logged| now.duration_since(*logged) < LOG_AGAIN_AFTER);

        match self.0.entry(error) {
            Entry::Occupied(_) => false,
            Entry::Vacant(entry) => {
                entry.insert(now);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures::future::join_all;
    use http::Method;
    use kube::runtime::watcher;
    use serde_json::json;

    use super::*;
    use crate::{
        controllers::onion_key::OnionKey,
        kubernetes::{ApiServer, Health, scope::LIMIT},
        telemetry::{TestMetrics, logged},
    };

    async fn reconcile_forever(
        _: Arc<OnionKey>,
        ctx: Arc<Context<Arc<AtomicUsize>>>,
    ) -> Result<Action> {
        ctx.config.fetch_add(1, Ordering::Relaxed);
        std::future::pending().await
    }

    /// How many reconciles that never end start, with `count` objects in each of `namespaces`.
    async fn reconciling(namespaces: &[String], count: usize, health: &Health) -> usize {
        let reconciling = Arc::new(AtomicUsize::new(0));
        let onion_keys = json!({
            "items": (0..count)
                .map(|index| {
                    json!({
                        "metadata": { "name": format!("web-{index}"), "namespace": "shop" },
                        "spec": { "secret": { "name": "web-key" } },
                    })
                })
                .collect::<Vec<_>>(),
            "metadata": { "resourceVersion": "1" },
        });
        let scopes = Scope::from_namespaces(namespaces, health);
        let controllers = scopes.iter().map(async |scope| {
            let (client, mut api_server) = ApiServer::new();
            let api = scope.api::<OnionKey>(&client);
            let uri = format!("{}?&limit=500", api.resource_url());
            let controller = Controller::new(api, watcher::Config::default());
            let ctx = Context::new(client, Arc::clone(&reconciling), TestMetrics::new().metrics);
            tokio::join!(run(controller, reconcile_forever, ctx, scope), async {
                api_server.ok(Method::GET, &uri, &onion_keys).await;
                std::future::pending::<()>().await;
            });
        });

        // The clock is paused, so this ends once nothing else can start.
        let _ = tokio::time::timeout(Duration::from_secs(1), join_all(controllers)).await;

        reconciling.load(Ordering::Relaxed)
    }

    #[test]
    fn is_due_after_interval_returns_true() {
        // Arrange
        let mut logged = LoggedErrors::default();
        let start = Instant::now();
        logged.is_due("refused".into(), start);

        // Act
        let actual = logged.is_due("refused".into(), start + LOG_AGAIN_AFTER);

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_due_another_error_returns_true() {
        // Arrange
        let mut logged = LoggedErrors::default();
        let start = Instant::now();
        logged.is_due("refused".into(), start);

        // Act
        let actual = logged.is_due("forbidden".into(), start);

        // Assert
        assert!(actual);
    }

    #[tokio::test]
    async fn report_watch_error_repeated_returns_each_counted() {
        // Arrange
        let test = TestMetrics::new();
        let mut logged = LoggedErrors::default();

        // Act
        for _ in 0..2 {
            report_watch_error::<OnionKey>(&test.metrics, &mut logged, &"refused");
        }
        let actual = test.series("tor_operator.watch.errors");

        // Assert
        assert_eq!(actual, ["tor_operator.resource.kind=OnionKey 2"]);
    }

    #[tokio::test]
    async fn report_watch_error_repeated_returns_logged_once() {
        // Arrange
        let metrics = TestMetrics::new().metrics;
        let mut errors = LoggedErrors::default();

        // Act
        let actual = logged(async {
            for _ in 0..2 {
                report_watch_error::<OnionKey>(&metrics, &mut errors, &"refused");
            }
        })
        .await;

        // Assert
        assert_eq!(
            actual,
            ["WARN failed to watch for changes: refused tor_operator.resource.kind=OnionKey"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn run_more_namespaces_than_the_limit_returns_the_limit_reconciling() {
        // Arrange
        let namespaces = ["a", "b", "c", "d", "e", "f"].map(str::to_owned);

        // Act
        let actual = reconciling(&namespaces, usize::from(CONCURRENCY), &Health::default()).await;

        // Assert
        assert_eq!(actual, LIMIT);
    }

    #[tokio::test(start_paused = true)]
    async fn run_more_objects_than_the_limit_returns_the_limit_reconciling() {
        // Act
        let actual = reconciling(&[], usize::from(CONCURRENCY) + 1, &Health::default()).await;

        // Assert
        assert_eq!(actual, usize::from(CONCURRENCY));
    }

    #[tokio::test(start_paused = true)]
    async fn run_synced_returns_ready() {
        // Arrange
        let health = Health::default();

        // Act
        reconciling(&[], 1, &health).await;
        let actual = health.is_ready(Instant::now());

        // Assert
        assert!(actual);
    }
}
