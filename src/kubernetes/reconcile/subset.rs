use k8s_openapi::ByteString;

use crate::kubernetes::status::DEFAULT_PROGRESS_DEADLINE_SECONDS;

pub(crate) trait Subset {
    fn is_subset(&self, superset: &Self) -> bool;
}

impl Subset for std::collections::BTreeMap<String, ByteString> {
    fn is_subset(&self, superset: &Self) -> bool {
        self.iter()
            .all(|(key, value)| Some(value) == superset.get(key))
    }
}

impl Subset for std::collections::BTreeMap<String, String> {
    fn is_subset(&self, superset: &Self) -> bool {
        self.iter()
            .all(|(key, value)| Some(value) == superset.get(key))
    }
}

impl<T: Default + Subset> Subset for Option<T> {
    fn is_subset(&self, superset: &Self) -> bool {
        match (self, superset) {
            (None, _) => true,
            (Some(subset), None) => subset.is_subset(&T::default()),
            (Some(subset), Some(superset)) => subset.is_subset(superset),
        }
    }
}

impl Subset for kube::core::ObjectMeta {
    fn is_subset(&self, superset: &Self) -> bool {
        self.annotations.is_subset(&superset.annotations)
            && self.labels.is_subset(&superset.labels)
            && self.name == superset.name
            && self.owner_references == superset.owner_references
    }
}

impl Subset for k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscalerSpec {
    fn is_subset(&self, superset: &Self) -> bool {
        self == superset
    }
}

impl Subset for k8s_openapi::api::apps::v1::DeploymentSpec {
    fn is_subset(&self, superset: &Self) -> bool {
        let progress_deadline_seconds = |spec: &Self| {
            spec.progress_deadline_seconds
                .unwrap_or(DEFAULT_PROGRESS_DEADLINE_SECONDS)
        };

        // Kubernetes fills in fields of a live template, such as a container's `resources`, so
        // these can differ when nothing has changed. The Deployment is then only applied again.
        progress_deadline_seconds(self) == progress_deadline_seconds(superset)
            && self.replicas == superset.replicas
            && self.selector == superset.selector
            && self.template == superset.template
    }
}

impl Subset for k8s_openapi::api::core::v1::ServiceSpec {
    fn is_subset(&self, superset: &Self) -> bool {
        // Kubernetes fills both in, and adds the second version of a Service that prefers two.
        let ip_families = self.ip_families.as_deref().unwrap_or_default();
        let live_ip_families = superset.ip_families.as_deref().unwrap_or_default();

        live_ip_families.starts_with(ip_families)
            && (self.ip_family_policy.is_none()
                || self.ip_family_policy == superset.ip_family_policy)
            && self.ports == superset.ports
            && self.selector == superset.selector
            && self.type_ == superset.type_
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use k8s_openapi::{
        api::{
            apps::v1::DeploymentSpec,
            core::v1::{PodSpec, PodTemplateSpec, ServicePort, ServiceSpec},
        },
        apimachinery::pkg::apis::meta::v1::OwnerReference,
    };
    use kube::core::ObjectMeta;

    use super::*;

    fn labels(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect()
    }

    fn object_meta(labels: BTreeMap<String, String>, owner: &str) -> ObjectMeta {
        ObjectMeta {
            labels: Some(labels),
            name: Some("web".into()),
            owner_references: Some(vec![OwnerReference {
                name: owner.into(),
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    fn service_spec(port: i32, cluster_ip: Option<&str>) -> ServiceSpec {
        ServiceSpec {
            cluster_ip: cluster_ip.map(Into::into),
            ports: Some(vec![ServicePort {
                port,
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    #[test]
    fn btree_map_changed_value_returns_false() {
        // Arrange
        let desired = labels(&[("app", "web")]);
        let live = labels(&[("app", "shop")]);

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn btree_map_extra_live_entry_returns_true() {
        // Arrange
        let desired = labels(&[("app", "web")]);
        let live = labels(&[("app", "web"), ("team", "shop")]);

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn btree_map_missing_live_entry_returns_false() {
        // Arrange
        let desired = labels(&[("app", "web"), ("team", "shop")]);
        let live = labels(&[("app", "web")]);

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn deployment_spec_changed_progress_deadline_returns_false() {
        // Arrange
        let desired = DeploymentSpec {
            progress_deadline_seconds: Some(300),
            ..Default::default()
        };
        let live = DeploymentSpec {
            progress_deadline_seconds: Some(900),
            ..Default::default()
        };

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn deployment_spec_changed_replicas_returns_false() {
        // Arrange
        let desired = DeploymentSpec {
            replicas: Some(3),
            ..Default::default()
        };
        let live = DeploymentSpec {
            replicas: Some(1),
            ..Default::default()
        };

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn deployment_spec_changed_template_returns_false() {
        // Arrange
        let desired = DeploymentSpec {
            template: PodTemplateSpec {
                spec: Some(PodSpec {
                    hostname: Some("new".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        let live = DeploymentSpec::default();

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn deployment_spec_default_progress_deadline_returns_true() {
        // Arrange
        let desired = DeploymentSpec::default();
        let live = DeploymentSpec {
            progress_deadline_seconds: Some(600),
            ..Default::default()
        };

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn object_meta_changed_owner_returns_false() {
        // Arrange
        let desired = object_meta(labels(&[("app", "web")]), "web");
        let live = object_meta(labels(&[("app", "web")]), "shop");

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn object_meta_server_added_fields_returns_true() {
        // Arrange
        let desired = ObjectMeta {
            annotations: Some(labels(&[("tor.agabani.co.uk/torrc-hash", "sha256:abc")])),
            ..object_meta(labels(&[("app", "web")]), "web")
        };
        let live = ObjectMeta {
            annotations: Some(labels(&[
                ("deployment.kubernetes.io/revision", "2"),
                ("tor.agabani.co.uk/torrc-hash", "sha256:abc"),
            ])),
            resource_version: Some("7".into()),
            uid: Some("4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11".into()),
            ..object_meta(labels(&[("app", "web"), ("team", "shop")]), "web")
        };

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn option_btree_map_empty_desired_and_none_live_returns_true() {
        // Arrange
        let desired = Some(labels(&[]));
        let live = None;

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn option_btree_map_entries_desired_and_none_live_returns_false() {
        // Arrange
        let desired = Some(labels(&[("app", "web")]));
        let live = None;

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn option_btree_map_none_desired_and_entries_live_returns_true() {
        // Arrange
        let desired = None::<BTreeMap<String, String>>;
        let live = Some(labels(&[("deployment.kubernetes.io/revision", "2")]));

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn service_spec_changed_port_returns_false() {
        // Arrange
        let desired = service_spec(9050, None);
        let live = service_spec(1080, Some("10.0.0.1"));

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn service_spec_changed_selector_returns_false() {
        // Arrange
        let desired = ServiceSpec {
            selector: Some(labels(&[("app", "web")])),
            ..Default::default()
        };
        let live = ServiceSpec {
            selector: Some(labels(&[("app", "shop")])),
            ..Default::default()
        };

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn service_spec_other_ip_families_returns_false() {
        // Arrange
        let spec = ServiceSpec {
            ip_families: Some(vec!["IPv6".into()]),
            ip_family_policy: None,
            ..Default::default()
        };
        let live = ServiceSpec {
            ip_families: Some(vec!["IPv4".into()]),
            ip_family_policy: Some("SingleStack".into()),
            ..Default::default()
        };

        // Act
        let actual = spec.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn service_spec_other_ip_family_policy_returns_false() {
        // Arrange
        let spec = ServiceSpec {
            ip_families: None,
            ip_family_policy: Some("SingleStack".into()),
            ..Default::default()
        };
        let live = ServiceSpec {
            ip_families: Some(vec!["IPv4".into(), "IPv6".into()]),
            ip_family_policy: Some("RequireDualStack".into()),
            ..Default::default()
        };

        // Act
        let actual = spec.is_subset(&live);

        // Assert
        assert!(!actual);
    }

    #[test]
    fn service_spec_second_ip_family_added_by_kubernetes_returns_true() {
        // Arrange
        let spec = ServiceSpec {
            ip_families: Some(vec!["IPv4".into()]),
            ip_family_policy: Some("PreferDualStack".into()),
            ..Default::default()
        };
        let live = ServiceSpec {
            ip_families: Some(vec!["IPv4".into(), "IPv6".into()]),
            ip_family_policy: Some("PreferDualStack".into()),
            ..Default::default()
        };

        // Act
        let actual = spec.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn service_spec_server_assigned_cluster_ip_returns_true() {
        // Arrange
        let desired = service_spec(9050, None);
        let live = service_spec(9050, Some("10.0.0.1"));

        // Act
        let actual = desired.is_subset(&live);

        // Assert
        assert!(actual);
    }

    #[test]
    fn service_spec_unset_ip_families_returns_true() {
        // Arrange
        let spec = ServiceSpec {
            ip_families: None,
            ip_family_policy: None,
            ..Default::default()
        };
        let live = ServiceSpec {
            ip_families: Some(vec!["IPv4".into(), "IPv6".into()]),
            ip_family_policy: Some("RequireDualStack".into()),
            ..Default::default()
        };

        // Act
        let actual = spec.is_subset(&live);

        // Assert
        assert!(actual);
    }
}
