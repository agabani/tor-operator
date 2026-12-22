use std::{collections::BTreeSet, sync::Arc};

use kube::{Api, Client, Resource, core::NamespaceResourceScope};
use tokio::sync::Semaphore;

use super::{Health, reconcile::CONCURRENCY};

/// As many as the controllers of all five kinds reconcile at once in one scope.
pub(super) const LIMIT: usize = CONCURRENCY as usize * 5;

/// Where controllers look for resources: in one namespace, or in all of them.
pub(crate) struct Scope {
    /// Shared by every scope, so that the operator is ready only once every controller is.
    pub(super) health: Health,
    /// Shared by every scope, so that more namespaces don't mean more requests at once.
    pub(super) limit: Arc<Semaphore>,
    namespace: Option<String>,
}

impl Scope {
    /// One scope for each namespace, or a single one for all of them if there are none.
    pub(crate) fn from_namespaces(namespaces: &[String], health: &Health) -> Vec<Self> {
        let limit = Arc::new(Semaphore::new(LIMIT));
        let scope = |namespace| Self {
            health: health.clone(),
            limit: Arc::clone(&limit),
            namespace,
        };

        if namespaces.is_empty() {
            return vec![scope(None)];
        }

        // Two controllers for the same resources would work against each other.
        let namespaces: BTreeSet<_> = namespaces.iter().cloned().collect();
        namespaces.into_iter().map(Some).map(scope).collect()
    }

    pub(crate) fn api<K>(&self, client: &Client) -> Api<K>
    where
        K: Resource<DynamicType = (), Scope = NamespaceResourceScope>,
    {
        self.namespace.as_ref().map_or_else(
            || Api::all(client.clone()),
            |namespace| Api::namespaced(client.clone(), namespace),
        )
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::Secret;

    use super::*;
    use crate::kubernetes::ApiServer;

    /// The URL of the Secrets in each scope.
    fn secrets(namespaces: &[&str]) -> Vec<String> {
        let (client, _) = ApiServer::new();
        let namespaces: Vec<_> = namespaces.iter().map(ToString::to_string).collect();
        Scope::from_namespaces(&namespaces, &Health::default())
            .iter()
            .map(|scope| scope.api::<Secret>(&client).resource_url().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn from_namespaces_none_returns_every_namespace() {
        // Act
        let actual = secrets(&[]);

        // Assert
        assert_eq!(actual, ["/api/v1/secrets"]);
    }

    #[tokio::test]
    async fn from_namespaces_repeated_returns_each_once() {
        // Act
        let actual = secrets(&["shop", "blog", "shop"]);

        // Assert
        assert_eq!(
            actual,
            [
                "/api/v1/namespaces/blog/secrets",
                "/api/v1/namespaces/shop/secrets"
            ]
        );
    }
}
