use k8s_openapi::api::core::v1::{Container, EnvVar, EnvVarSource, ObjectFieldSelector};

use super::{
    ImageConfig,
    layout::{POD_NAME_ENV, TOR_METRICS_CONTAINER},
    read_only_root_filesystem,
    tor_env::env_with_defaults,
    vec_get_or_insert,
};
use crate::{commands::internal::tor_metrics, kubernetes::KubernetesResource};

/// Sets up the `tor-metrics` container, which sends tor's metrics to a collector, if `enabled`.
pub(crate) fn tor_metrics_container<'a, T: KubernetesResource>(
    containers: &'a mut Vec<Container>,
    image: &ImageConfig,
    object: &T,
    enabled: bool,
) -> Option<&'a mut Container> {
    if !enabled {
        // Settings for the operator's container: Kubernetes rejects a container without an image.
        containers.retain(|f| f.name != TOR_METRICS_CONTAINER || f.image.is_some());
        return None;
    }

    let container = vec_get_or_insert(containers, |f| f.name == TOR_METRICS_CONTAINER);
    container.name = TOR_METRICS_CONTAINER.to_string();
    container.args = Some(tor_metrics::container_args(
        &T::kind(&()),
        &object.name_any(),
        &object.namespace().unwrap_or_default(),
    ));
    container.command = None;
    container.image = Some(image.uri.clone());
    container.image_pull_policy = Some(image.pull_policy.clone());

    container.env = Some(env(
        container.env.take().unwrap_or_default(),
        &object.namespace().unwrap_or_default(),
    ));

    read_only_root_filesystem(container);
    Some(container)
}

fn env(mut env: Vec<EnvVar>, namespace: &str) -> Vec<EnvVar> {
    env.retain(|f| f.name != POD_NAME_ENV);
    // First, because Kubernetes replaces `$(POD_NAME)` only in the variables after it.
    env.insert(
        0,
        EnvVar {
            name: POD_NAME_ENV.to_string(),
            value: None,
            value_from: Some(EnvVarSource {
                field_ref: Some(ObjectFieldSelector {
                    field_path: "metadata.name".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        },
    );

    let resource_attributes =
        format!("k8s.namespace.name={namespace},k8s.pod.name=$({POD_NAME_ENV})");
    env_with_defaults(
        env,
        &[
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_RESOURCE_ATTRIBUTES", &resource_attributes),
            ("OTEL_SERVICE_NAME", TOR_METRICS_CONTAINER),
            ("RUST_LOG", "info"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::tor_proxy::TorProxy;

    fn customer_container(image: Option<&str>) -> Container {
        Container {
            name: "tor-metrics".to_string(),
            env: Some(vec![EnvVar {
                name: "OTEL_SERVICE_NAME".to_string(),
                value: Some("customer".to_string()),
                value_from: None,
            }]),
            image: image.map(String::from),
            ..Default::default()
        }
    }

    fn image() -> ImageConfig {
        ImageConfig {
            pull_policy: "pull-policy".to_string(),
            uri: "uri".to_string(),
        }
    }

    fn tor_proxy() -> TorProxy {
        TorProxy {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn tor_metrics_container_customer_env_returns_kept() {
        // Arrange
        let mut containers = vec![customer_container(None)];

        // Act
        tor_metrics_container(&mut containers, &image(), &tor_proxy(), true);

        // Assert
        let actual = containers[0].env.as_ref().unwrap();
        assert_eq!(
            actual
                .iter()
                .map(|f| (f.name.as_str(), f.value.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("POD_NAME", None),
                ("OTEL_SERVICE_NAME", Some("customer")),
                ("OTEL_METRICS_EXPORTER", Some("otlp")),
                (
                    "OTEL_RESOURCE_ATTRIBUTES",
                    Some("k8s.namespace.name=shop,k8s.pod.name=$(POD_NAME)")
                ),
                ("RUST_LOG", Some("info")),
            ]
        );
    }

    #[test]
    fn tor_metrics_container_disabled_returns_customer_container_with_image() {
        // Arrange
        let container = customer_container(Some("customer:tag"));
        let mut containers = vec![container.clone()];

        // Act
        tor_metrics_container(&mut containers, &image(), &tor_proxy(), false);

        // Assert
        assert_eq!(containers, [container]);
    }

    #[test]
    fn tor_metrics_container_disabled_returns_no_settings_without_image() {
        // Arrange
        let mut containers = vec![customer_container(None)];

        // Act
        tor_metrics_container(&mut containers, &image(), &tor_proxy(), false);

        // Assert
        assert_eq!(containers, []);
    }

    #[test]
    fn tor_metrics_container_enabled_returns_the_operator_image_for_the_resource() {
        // Arrange
        let mut containers = vec![];

        // Act
        tor_metrics_container(&mut containers, &image(), &tor_proxy(), true);

        // Assert
        let actual = &containers[0];
        assert_eq!(actual.image.as_deref(), Some("uri"));
        assert_eq!(
            actual.args,
            Some(tor_metrics::container_args("TorProxy", "web", "shop"))
        );
    }
}
