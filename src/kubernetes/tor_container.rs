use k8s_openapi::api::core::v1::Container;

use super::{
    DeploymentSettings, ImageConfig,
    pod_layout::{
        TOR_CONTAINER, TOR_OPERATOR_BINARY, TOR_OPERATOR_CONTAINER, TOR_OPERATOR_MOUNT,
        TOR_OPERATOR_VOLUME,
    },
    secure_containers, tor_container_liveness_probe, tor_container_readiness_probe, tor_env,
    vec_get_or_insert, volume_mount,
};

/// Sets up the `tor` container, which runs `tor-operator internal tor run` with
/// `args`, from [`crate::commands::internal::tor_run::container_args`], to set up tor's files and start tor.
pub(crate) fn tor_container<'a>(
    containers: &'a mut Vec<Container>,
    image: &ImageConfig,
    args: Vec<String>,
) -> &'a mut Container {
    let container = vec_get_or_insert(containers, |f| f.name == TOR_CONTAINER);
    container.name = TOR_CONTAINER.to_string();
    container.args = Some(args);
    container.command = Some(vec![TOR_OPERATOR_BINARY.into()]);
    container.env = Some(tor_env(container.env.take().unwrap_or_default()));
    container.image = Some(image.uri.clone());
    container.image_pull_policy = Some(image.pull_policy.clone());
    container.liveness_probe = Some(tor_container_liveness_probe(
        container.liveness_probe.take(),
    ));
    container.readiness_probe = Some(tor_container_readiness_probe(
        container.readiness_probe.take(),
    ));
    container
}

/// The init containers: the Deployment's own, and `tor-operator`, which copies its binary to the
/// `opt-tor-operator` volume for the `tor` container's probes.
pub(crate) fn tor_operator_init_containers(
    settings: &DeploymentSettings,
    image: &ImageConfig,
) -> Vec<Container> {
    let mut containers = settings.init_containers.clone().unwrap_or_default();

    let container = vec_get_or_insert(&mut containers, |f| f.name == TOR_OPERATOR_CONTAINER);
    container.name = TOR_OPERATOR_CONTAINER.to_string();
    container.args = Some(vec![
        "internal".into(),
        "binary".into(),
        "copy".into(),
        TOR_OPERATOR_BINARY.into(),
    ]);
    container.command = Some(vec!["tor-operator".into()]);
    container.image = Some(image.uri.clone());
    container.image_pull_policy = Some(image.pull_policy.clone());
    volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, false);

    secure_containers(&mut containers);
    containers
}

#[cfg(test)]
mod tests {
    use crate::{
        cli::{BinaryCommands, InternalCommands, parse_internal},
        commands::internal::binary_copy::BinaryCopyArgs,
    };
    use k8s_openapi::{
        api::core::v1::{Capabilities, EnvVar, ResourceRequirements, SecurityContext, VolumeMount},
        apimachinery::pkg::api::resource::Quantity,
    };

    use super::*;

    fn image() -> ImageConfig {
        ImageConfig {
            pull_policy: "pull-policy".to_string(),
            uri: "uri".to_string(),
        }
    }

    #[test]
    fn tor_container_customer_tor_returns_kept_in_place() {
        // Arrange
        let mut containers = vec![
            Container {
                name: "tor".to_string(),
                env: Some(vec![EnvVar {
                    name: "A".to_string(),
                    value: Some("b".to_string()),
                    value_from: None,
                }]),
                ..Default::default()
            },
            Container {
                name: "sidecar".to_string(),
                ..Default::default()
            },
        ];

        // Act
        let actual = tor_container(&mut containers, &image(), vec![]).env.clone();

        // Assert
        assert_eq!(
            actual.map(|env| env.into_iter().map(|f| f.name).collect::<Vec<_>>()),
            Some(vec![
                "A".to_string(),
                "TOR_TMP_DIR".to_string(),
                "TOR_CONTROL_PORT".to_string(),
            ])
        );
        assert_eq!(
            containers
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            vec!["tor", "sidecar"]
        );
    }

    #[test]
    fn tor_container_args_returns_tor_operator() {
        // Arrange
        let mut containers = vec![];

        // Act
        let container = tor_container(&mut containers, &image(), vec!["a".to_string()]);
        let actual = (container.command.clone(), container.args.clone());

        // Assert
        assert_eq!(
            actual,
            (
                Some(vec!["/opt/tor-operator/tor-operator".to_string()]),
                Some(vec!["a".to_string()])
            )
        );
    }

    #[test]
    fn tor_operator_init_containers_customer_tor_operator_returns_merged() {
        // Arrange
        let resources = ResourceRequirements {
            limits: Some([("memory".to_string(), Quantity("64Mi".to_string()))].into()),
            ..Default::default()
        };
        let settings = DeploymentSettings {
            init_containers: Some(vec![
                Container {
                    name: "first".to_string(),
                    ..Default::default()
                },
                Container {
                    name: "tor-operator".to_string(),
                    resources: Some(resources.clone()),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };

        // Act
        let actual = tor_operator_init_containers(&settings, &image());

        // Assert
        assert_eq!(
            actual.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            vec!["first", "tor-operator"]
        );
        assert_eq!(actual[1].resources, Some(resources));
        assert!(actual.iter().all(|f| f.security_context.is_some()));
    }

    #[test]
    fn tor_operator_init_containers_default_returns_parsed_binary_copy() {
        // Arrange
        let container = tor_operator_init_containers(&DeploymentSettings::default(), &image())
            .into_iter()
            .find(|f| f.name == TOR_OPERATOR_CONTAINER)
            .unwrap();
        let command_line = container
            .command
            .into_iter()
            .flatten()
            .chain(container.args.into_iter().flatten());

        // Act
        let InternalCommands::Binary(binary) = parse_internal(command_line) else {
            panic!("not a binary command");
        };
        let BinaryCommands::Copy(actual) = binary.command;

        // Assert
        assert_eq!(
            actual,
            BinaryCopyArgs {
                path: TOR_OPERATOR_BINARY.into()
            }
        );
    }

    #[test]
    fn tor_operator_init_containers_default_returns_tor_operator() {
        // Arrange
        let settings = DeploymentSettings::default();

        // Act
        let actual = tor_operator_init_containers(&settings, &image());

        // Assert
        assert_eq!(
            actual,
            vec![Container {
                args: Some(vec![
                    "internal".to_string(),
                    "binary".to_string(),
                    "copy".to_string(),
                    "/opt/tor-operator/tor-operator".to_string(),
                ]),
                command: Some(vec!["tor-operator".to_string()]),
                image: Some("uri".to_string()),
                image_pull_policy: Some("pull-policy".to_string()),
                name: "tor-operator".to_string(),
                security_context: Some(SecurityContext {
                    allow_privilege_escalation: Some(false),
                    capabilities: Some(Capabilities {
                        drop: Some(vec!["ALL".to_string()]),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                volume_mounts: Some(vec![VolumeMount {
                    mount_path: "/opt/tor-operator".to_string(),
                    name: "opt-tor-operator".to_string(),
                    read_only: Some(false),
                    ..Default::default()
                }]),
                ..Default::default()
            }]
        );
    }
}
