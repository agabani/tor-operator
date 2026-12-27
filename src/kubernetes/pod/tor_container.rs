use k8s_openapi::api::core::v1::Container;

use super::{
    ImageConfig, default_image,
    layout::{
        TOR_CONTAINER, TOR_OPERATOR_BINARY, TOR_OPERATOR_CONTAINER, TOR_OPERATOR_MOUNT,
        TOR_OPERATOR_VOLUME, TOR_TMP_VOLUME,
    },
    read_only_root_filesystem, secure_containers, tor_container_liveness_probe,
    tor_container_readiness_probe, tor_env, tor_tmp_dir_mount, vec_get_or_insert, volume_mount,
};
use crate::{commands::internal::tor_check::TorCheckArgsCondition, kubernetes::DeploymentSettings};

/// Sets up the `tor` container, which runs `tor-operator internal tor run` with
/// `args`, from [`crate::commands::internal::tor_run::container_args`], to set up tor's files and start tor.
/// It is alive while `liveness` holds, and ready while `readiness` holds.
pub(crate) fn tor_container<'a>(
    containers: &'a mut Vec<Container>,
    image: &ImageConfig,
    args: Vec<String>,
    liveness: TorCheckArgsCondition,
    readiness: TorCheckArgsCondition,
) -> &'a mut Container {
    let container = vec_get_or_insert(containers, |f| f.name == TOR_CONTAINER);
    container.name = TOR_CONTAINER.to_string();
    container.args = Some(args);
    container.command = Some(vec![TOR_OPERATOR_BINARY.into()]);
    container.env = Some(tor_env(container.env.take().unwrap_or_default()));
    default_image(container, image);
    container.liveness_probe = Some(tor_container_liveness_probe(
        container.liveness_probe.take(),
        liveness,
    ));
    container.readiness_probe = Some(tor_container_readiness_probe(
        container.readiness_probe.take(),
        readiness,
    ));
    tor_tmp_dir_mount(container, TOR_TMP_VOLUME);
    read_only_root_filesystem(container);
    container
}

/// The init containers: the Deployment's own, and `tor-operator`, which copies its binary to the
/// `opt-tor-operator` volume for the `tor` container's probes. It sets no command, so it runs the
/// operator image's entrypoint, as the operator's own pod does.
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
    container.command = None;
    default_image(container, image);
    volume_mount(container, TOR_OPERATOR_VOLUME, TOR_OPERATOR_MOUNT, false);
    read_only_root_filesystem(container);

    secure_containers(&mut containers);
    containers
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::core::v1::{
            Capabilities, EnvVar, ExecAction, Probe, ResourceRequirements, SecurityContext,
            VolumeMount,
        },
        apimachinery::pkg::api::resource::Quantity,
    };

    use super::*;
    use crate::{
        cli::{BinaryCommands, InternalCommands, parse_internal},
        commands::internal::binary_copy::BinaryCopyArgs,
    };

    fn image() -> ImageConfig {
        ImageConfig {
            pull_policy: "pull-policy".to_string(),
            uri: "uri".to_string(),
        }
    }

    #[test]
    fn tor_container_args_returns_tor_operator() {
        // Arrange
        let mut containers = vec![];

        // Act
        let container = tor_container(
            &mut containers,
            &image(),
            vec!["a".to_string()],
            TorCheckArgsCondition::ControlPortResponsive,
            TorCheckArgsCondition::CircuitEstablished,
        );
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
    fn tor_container_customer_readiness_probe_returns_kept() {
        // Arrange
        let probe = Probe {
            exec: Some(ExecAction {
                command: Some(vec!["customer".to_string()]),
            }),
            ..Default::default()
        };
        let mut containers = vec![Container {
            name: "tor".to_string(),
            readiness_probe: Some(probe.clone()),
            ..Default::default()
        }];

        // Act
        let actual = tor_container(
            &mut containers,
            &image(),
            vec![],
            TorCheckArgsCondition::ControlPortResponsive,
            TorCheckArgsCondition::CircuitEstablished,
        )
        .readiness_probe
        .clone();

        // Assert
        assert_eq!(actual, Some(probe));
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
        let actual = tor_container(
            &mut containers,
            &image(),
            vec![],
            TorCheckArgsCondition::ControlPortResponsive,
            TorCheckArgsCondition::CircuitEstablished,
        )
        .env
        .clone();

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
    fn tor_container_customer_tor_tmp_dir_returns_writable_mount_there() {
        // Arrange
        let mut containers = vec![Container {
            name: "tor".to_string(),
            env: Some(vec![EnvVar {
                name: "TOR_TMP_DIR".to_string(),
                value: Some("/var/tmp/tor".to_string()),
                value_from: None,
            }]),
            ..Default::default()
        }];

        // Act
        let container = tor_container(
            &mut containers,
            &image(),
            vec![],
            TorCheckArgsCondition::ControlPortResponsive,
            TorCheckArgsCondition::CircuitEstablished,
        );
        let actual = (
            container.volume_mounts.clone(),
            container
                .security_context
                .as_ref()
                .and_then(|f| f.read_only_root_filesystem),
        );

        // Assert
        assert_eq!(
            actual,
            (
                Some(vec![VolumeMount {
                    mount_path: "/var/tmp/tor".to_string(),
                    name: "tmp-tor".to_string(),
                    read_only: Some(false),
                    ..Default::default()
                }]),
                Some(true)
            )
        );
    }

    #[test]
    fn tor_container_default_returns_tor_check_probes() {
        // Arrange
        let mut containers = vec![];

        // Act
        let container = tor_container(
            &mut containers,
            &image(),
            vec![],
            TorCheckArgsCondition::ControlPortResponsive,
            TorCheckArgsCondition::CircuitEstablished,
        );
        let actual = (
            container.liveness_probe.clone(),
            container.readiness_probe.clone(),
        );

        // Assert
        assert_eq!(
            actual,
            (
                Some(tor_container_liveness_probe(
                    None,
                    TorCheckArgsCondition::ControlPortResponsive
                )),
                Some(tor_container_readiness_probe(
                    None,
                    TorCheckArgsCondition::CircuitEstablished
                ))
            )
        );
    }

    #[test]
    fn tor_operator_init_containers_customer_command_returns_entrypoint() {
        // Arrange
        let settings = DeploymentSettings {
            init_containers: Some(vec![Container {
                command: Some(vec!["/bin/sh".to_string()]),
                name: "tor-operator".to_string(),
                ..Default::default()
            }]),
            ..Default::default()
        };

        // Act
        let actual = tor_operator_init_containers(&settings, &image())[0]
            .command
            .clone();

        // Assert
        assert_eq!(actual, None);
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
        let command_line =
            std::iter::once("tor-operator".to_string()).chain(container.args.into_iter().flatten());

        // Act
        let InternalCommands::Binary(BinaryCommands::Copy(actual)) = parse_internal(command_line)
        else {
            panic!("not binary copy");
        };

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
                image: Some("uri".to_string()),
                image_pull_policy: Some("pull-policy".to_string()),
                name: "tor-operator".to_string(),
                security_context: Some(SecurityContext {
                    allow_privilege_escalation: Some(false),
                    capabilities: Some(Capabilities {
                        drop: Some(vec!["ALL".to_string()]),
                        ..Default::default()
                    }),
                    read_only_root_filesystem: Some(true),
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
