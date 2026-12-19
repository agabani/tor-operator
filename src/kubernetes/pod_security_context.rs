use k8s_openapi::api::core::v1::{PodSecurityContext, SeccompProfile};

use super::constants;

pub(crate) fn pod_security_context(mut value: PodSecurityContext) -> PodSecurityContext {
    value
        .fs_group
        .get_or_insert(constants::POD_SECURITY_CONTEXT_FS_GROUP);
    value
        .run_as_non_root
        .get_or_insert(constants::POD_SECURITY_CONTEXT_RUN_AS_NON_ROOT);
    value
        .run_as_user
        .get_or_insert(constants::POD_SECURITY_CONTEXT_RUN_AS_USER);
    value.seccomp_profile.get_or_insert_with(|| SeccompProfile {
        type_: constants::POD_SECURITY_CONTEXT_SECCOMP_PROFILE_TYPE.to_string(),
        ..Default::default()
    });

    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pod_security_context_customer_values_returns_kept() {
        // Arrange
        let value = PodSecurityContext {
            fs_group: Some(1),
            run_as_non_root: Some(false),
            run_as_user: Some(2),
            seccomp_profile: Some(SeccompProfile {
                localhost_profile: Some("profiles/tor.json".into()),
                type_: "Localhost".into(),
            }),
            ..Default::default()
        };

        // Act
        let actual = pod_security_context(value.clone());

        // Assert
        assert_eq!(value, actual);
    }

    #[test]
    fn pod_security_context_empty_returns_defaults() {
        // Arrange
        let value = PodSecurityContext::default();

        // Act
        let actual = pod_security_context(value);

        // Assert
        assert_eq!(
            PodSecurityContext {
                fs_group: Some(20002),
                run_as_non_root: Some(true),
                run_as_user: Some(10001),
                seccomp_profile: Some(SeccompProfile {
                    type_: "RuntimeDefault".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            actual
        );
    }
}
