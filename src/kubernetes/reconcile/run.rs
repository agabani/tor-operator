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

use super::{Context, error_policy, observe};
use crate::{
    Result,
    kubernetes::{KubernetesResource, Object},
    telemetry::{attribute, metrics::Metrics},
};

/// How many objects of one kind reconcile at once. Without a limit, all of them do when the
/// operator starts, each with its own connections to the Kubernetes API.
const CONCURRENCY: u16 = 16;

/// A watch that fails retries every few seconds, so the same error is not logged each time.
const LOG_AGAIN_AFTER: Duration = Duration::from_mins(5);

/// Runs `controller` until the operator is told to stop.
pub(crate) async fn run<O, C, F>(
    controller: Controller<O>,
    reconciler: impl Fn(Arc<O>, Arc<Context<C>>) -> F + Copy + Send + Sync + 'static,
    ctx: Context<C>,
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

    controller
        .with_config(controller::Config::default().concurrency(CONCURRENCY))
        .shutdown_on_signal()
        .run(
            move |object, ctx| observe(reconciler, object, ctx),
            error_policy,
            Arc::new(ctx),
        )
        .for_each(|result| {
            if let Err(controller::Error::QueueError(error)) = result {
                report_watch_error::<O>(&metrics, &mut logged, &error);
            }
            std::future::ready(())
        })
        .await;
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
    use std::sync::atomic::{AtomicU16, Ordering};

    use http::Method;
    use kube::runtime::watcher;
    use serde_json::json;

    use super::*;
    use crate::{
        controllers::onion_key::OnionKey,
        kubernetes::ApiServer,
        telemetry::{TestMetrics, logged},
    };

    const ONION_KEYS: &str = "/apis/tor.agabani.co.uk/v1/onionkeys?&limit=500";

    async fn reconcile_forever(
        _: Arc<OnionKey>,
        ctx: Arc<Context<Arc<AtomicU16>>>,
    ) -> Result<Action> {
        ctx.config.fetch_add(1, Ordering::Relaxed);
        std::future::pending().await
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

        // Assert
        assert_eq!(
            test.series("tor_operator.watch.errors"),
            ["tor_operator.resource.kind=OnionKey 2"]
        );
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
    async fn run_more_objects_than_the_limit_returns_the_limit_reconciling() {
        // Arrange
        let (client, mut api_server) = ApiServer::new();
        let controller = Controller::new(
            kube::Api::<OnionKey>::all(client.clone()),
            watcher::Config::default(),
        );
        let reconciling = Arc::new(AtomicU16::new(0));
        let ctx = Context::new(client, Arc::clone(&reconciling), TestMetrics::new().metrics);
        let onion_keys = json!({
            "items": (0..=CONCURRENCY)
                .map(|index| {
                    json!({
                        "metadata": { "name": format!("web-{index}"), "namespace": "shop" },
                        "spec": { "secret": { "name": "web-key" } },
                    })
                })
                .collect::<Vec<_>>(),
            "metadata": { "resourceVersion": "1" },
        });

        // Act
        tokio::select! {
            () = run(controller, reconcile_forever, ctx) => {},
            () = async {
                api_server.ok(Method::GET, ONION_KEYS, &onion_keys).await;
                // The clock is paused, so this ends once nothing else can start.
                tokio::time::sleep(Duration::from_secs(1)).await;
            } => {},
        }

        // Assert
        assert_eq!(reconciling.load(Ordering::Relaxed), CONCURRENCY);
    }
}
