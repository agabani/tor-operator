use k8s_openapi::api::core::v1::{Container, SecurityContext};

#[must_use]
fn container_security_context(value: Option<SecurityContext>) -> SecurityContext {
    let mut value = value.unwrap_or_default();

    if value.allow_privilege_escalation.is_none() {
        value.allow_privilege_escalation = Some(false);
    }

    let capabilities = value.capabilities.get_or_insert_with(Default::default);

    if capabilities.drop.is_none() {
        capabilities.drop = Some(vec!["ALL".to_string()]);
    }

    value
}

/// Fills in the unset security settings of each container.
pub(crate) fn secure_containers(containers: &mut [Container]) {
    for container in containers {
        container.security_context = Some(container_security_context(
            container.security_context.take(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::Capabilities;

    use super::*;

    #[test]
    fn container_security_context_customer_add_returns_drop_filled() {
        // Arrange
        let value = SecurityContext {
            capabilities: Some(Capabilities {
                add: Some(vec!["NET_BIND_SERVICE".into()]),
                ..Default::default()
            }),
            ..Default::default()
        };

        // Act
        let actual = container_security_context(Some(value));

        // Assert
        assert_eq!(
            SecurityContext {
                allow_privilege_escalation: Some(false),
                capabilities: Some(Capabilities {
                    add: Some(vec!["NET_BIND_SERVICE".into()]),
                    drop: Some(vec!["ALL".into()]),
                }),
                ..Default::default()
            },
            actual
        );
    }

    #[test]
    fn container_security_context_customer_values_returns_kept() {
        // Arrange
        let value = SecurityContext {
            allow_privilege_escalation: Some(true),
            capabilities: Some(Capabilities {
                drop: Some(vec!["NET_RAW".into()]),
                ..Default::default()
            }),
            read_only_root_filesystem: Some(true),
            run_as_user: Some(1000),
            ..Default::default()
        };

        // Act
        let actual = container_security_context(Some(value.clone()));

        // Assert
        assert_eq!(value, actual);
    }

    #[test]
    fn container_security_context_none_returns_defaults() {
        // Arrange
        let value = None;

        // Act
        let actual = container_security_context(value);

        // Assert
        assert_eq!(
            SecurityContext {
                allow_privilege_escalation: Some(false),
                capabilities: Some(Capabilities {
                    drop: Some(vec!["ALL".into()]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            actual
        );
    }
}
