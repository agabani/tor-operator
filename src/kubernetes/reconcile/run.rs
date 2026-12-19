use std::{fmt::Debug, sync::Arc};

use futures::StreamExt as _;
use kube::runtime::{
    Controller,
    controller::{self, Action},
};

use super::{Context, error_policy, observe};
use crate::{
    Result,
    kubernetes::{KubernetesResource, Object},
    telemetry::metrics::Metrics,
};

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

    controller
        .shutdown_on_signal()
        .run(
            move |object, ctx| observe(reconciler, object, ctx),
            error_policy,
            Arc::new(ctx),
        )
        .for_each(|result| {
            count_watch_error::<O, _, _, _>(&metrics, &result);
            std::future::ready(())
        })
        .await;
}

fn count_watch_error<O, T, E, Q>(metrics: &Metrics, result: &Result<T, controller::Error<E, Q>>)
where
    O: KubernetesResource,
{
    if let Err(controller::Error::QueueError(_)) = result {
        metrics.record_watch_errors::<O>(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, controllers::onion_key::OnionKey, telemetry::TestMetrics};

    fn counted(error: controller::Error<Error, &str>) -> Vec<String> {
        let test = TestMetrics::new();
        count_watch_error::<OnionKey, (), _, _>(&test.metrics, &Err(error));
        test.series("tor_operator.watch.errors")
    }

    #[test]
    fn count_watch_error_queue_error_returns_it_counted() {
        // Act
        let actual = counted(controller::Error::QueueError("watch failed"));

        // Assert
        assert_eq!(actual, ["tor_operator.resource.kind=OnionKey 1"]);
    }

    #[test]
    fn count_watch_error_reconcile_error_returns_nothing_counted() {
        // Arrange
        let object = kube::runtime::reflector::ObjectRef::<OnionKey>::new("web").erase();
        let error = Error::SyncInvariantViolated(1);

        // Act
        let actual = counted(controller::Error::ReconcilerFailed(error, Box::new(object)));

        // Assert
        assert_eq!(actual, Vec::<String>::new());
    }
}
