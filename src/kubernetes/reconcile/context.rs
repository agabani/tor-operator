use kube::{Client, core::NamespaceResourceScope, runtime::events::Recorder};

use super::{Api, ErrorBackoff};
use crate::{
    Result,
    kubernetes::{Failure, KubernetesResource, Object, ResourceNamespace},
    telemetry::metrics::Metrics,
};

/// What a controller's reconciler and error policy share between runs.
pub(crate) struct Context<C = ()> {
    client: Client,
    pub(crate) config: C,
    pub(crate) error_backoff: ErrorBackoff,
    pub(crate) metrics: Metrics,
    pub(crate) recorder: Recorder,
}

impl<C> Context<C> {
    pub(crate) fn new(client: Client, config: C, metrics: Metrics) -> Self {
        Self {
            client: client.clone(),
            config,
            error_backoff: ErrorBackoff::default(),
            metrics,
            recorder: Recorder::new(client, "tor-operator".into()),
        }
    }

    pub(crate) fn api<K>(&self, namespace: ResourceNamespace<'_>) -> Api<K>
    where
        K: kube::Resource<DynamicType = (), Scope = NamespaceResourceScope>,
    {
        Api::new(
            kube::Api::namespaced(self.client.clone(), namespace.as_str()),
            self.metrics.clone(),
        )
    }

    /// Ends a reconcile of `object`: one that worked clears the delay that earlier failures built up.
    pub(crate) fn finish<O, T>(&self, object: &O, applied: Result<T, Failure>) -> Result<()>
    where
        O: KubernetesResource,
    {
        if let Err(failure) = applied {
            return Err(failure.error);
        }

        self.error_backoff.reset(object);

        Ok(())
    }

    /// Whether to write `failure` to the status of `object`.
    ///
    /// One that may pass has to happen again first. One that the status already has is left alone,
    /// because every write triggers another reconcile, which would retry without backoff.
    pub(crate) fn should_report<O>(&self, object: &O, failure: &Failure) -> bool
    where
        O: KubernetesResource + Object,
    {
        if failure.is_transient() && !self.error_backoff.should_report(object) {
            return false;
        }

        !failure.is_reported(object.conditions(), object.meta().generation)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use k8s_openapi::{
        apimachinery::pkg::apis::meta::v1::{Condition, Time},
        jiff::Timestamp,
    };
    use kube::core::{ObjectMeta, Status};
    use opentelemetry_sdk::metrics::SdkMeterProvider;

    use super::*;
    use crate::{
        Error,
        controllers::onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret, OnionKeyStatus},
        kubernetes::ApiServer,
    };

    fn context() -> Context {
        let (client, _) = ApiServer::new();
        Context::new(client, (), Metrics::new(&SdkMeterProvider::default()))
    }

    fn failure(code: u16) -> Failure {
        Failure::for_all(
            "Secrets",
            Error::Kube(kube::Error::Api(Box::new(Status {
                code,
                ..Default::default()
            }))),
        )
    }

    fn onion_key() -> OnionKey {
        OnionKey {
            metadata: ObjectMeta {
                generation: Some(1),
                uid: Some("6a1f0c2e-3b4d-4e5f-8a9b-0c1d2e3f4a5b".into()),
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

    #[tokio::test]
    async fn finish_failure_returns_delay_kept() {
        // Arrange
        let ctx = context();
        let object = onion_key();
        ctx.error_backoff.next_delay(&object);

        // Act
        let _ = ctx.finish(&object, Err::<(), _>(failure(500)));
        let actual = ctx.error_backoff.next_delay(&object);

        // Assert
        assert_eq!(actual, Duration::from_secs(10));
    }

    #[tokio::test]
    async fn finish_success_returns_delay_cleared() {
        // Arrange
        let ctx = context();
        let object = onion_key();
        ctx.error_backoff.next_delay(&object);

        // Act
        let _ = ctx.finish(&object, Ok(()));
        let actual = ctx.error_backoff.next_delay(&object);

        // Assert
        assert_eq!(actual, Duration::from_secs(5));
    }

    #[tokio::test]
    async fn should_report_first_server_error_returns_false() {
        // Arrange
        let ctx = context();
        let object = onion_key();

        // Act
        let actual = ctx.should_report(&object, &failure(500));

        // Assert
        assert!(!actual);
    }

    #[tokio::test]
    async fn should_report_rejection_returns_true() {
        // Arrange
        let ctx = context();
        let object = onion_key();

        // Act
        let actual = ctx.should_report(&object, &failure(422));

        // Assert
        assert!(actual);
    }

    #[tokio::test]
    async fn should_report_rejection_already_in_status_returns_false() {
        // Arrange
        let ctx = context();
        let mut object = onion_key();
        object.status = Some(OnionKeyStatus {
            conditions: vec![Condition {
                last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                message: "Failed to reconcile Secrets.".into(),
                observed_generation: Some(1),
                reason: "ApplyRejected".into(),
                status: "False".into(),
                type_: "Ready".into(),
            }],
            ..Default::default()
        });

        // Act
        let actual = ctx.should_report(&object, &failure(422));

        // Assert
        assert!(!actual);
    }

    #[tokio::test]
    async fn should_report_repeated_server_error_returns_true() {
        // Arrange
        let ctx = context();
        let object = onion_key();
        ctx.error_backoff.next_delay(&object);
        ctx.error_backoff.next_delay(&object);

        // Act
        let actual = ctx.should_report(&object, &failure(500));

        // Assert
        assert!(actual);
    }
}
