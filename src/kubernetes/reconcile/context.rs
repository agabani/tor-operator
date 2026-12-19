use kube::{Client, core::NamespaceResourceScope, runtime::events::Recorder};

use super::{Api, ErrorBackoff};
use crate::{kubernetes::ResourceNamespace, telemetry::metrics::Metrics};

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
}
