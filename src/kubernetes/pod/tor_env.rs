use k8s_openapi::api::core::v1::{Container, EnvVar};

use super::{
    layout::{
        CONTROL_PORT, TMP_HIDDEN_SERVICE_DIR, TOR_CONTROL_PORT_ENV, TOR_TMP_DIR, TOR_TMP_DIR_ENV,
    },
    volume_mount,
};

const DEFAULTS: [(&str, &str); 2] = [
    (TOR_TMP_DIR_ENV, TOR_TMP_DIR),
    (TOR_CONTROL_PORT_ENV, CONTROL_PORT),
];

/// Mounts the volume `name`, writable, at the directory above [`TMP_HIDDEN_SERVICE_DIR`] in the
/// container's `TOR_TMP_DIR`, so that `tor run` can create the directory itself, owned by tor's user.
pub(crate) fn hidden_service_mount(container: &mut Container, name: &str) {
    let (parent, _) = TMP_HIDDEN_SERVICE_DIR
        .rsplit_once('/')
        .expect("the hidden service directory is in a directory");
    let path = format!("{}/{parent}", tor_tmp_dir(container));
    volume_mount(container, name, &path, false);
}

/// Mounts the volume `name`, writable, at the container's `TOR_TMP_DIR`.
pub(crate) fn tor_tmp_dir_mount(container: &mut Container, name: &str) {
    let path = tor_tmp_dir(container);
    volume_mount(container, name, &path, false);
}

pub(crate) fn tor_env(env: Vec<EnvVar>) -> Vec<EnvVar> {
    env_with_defaults(env, &DEFAULTS)
}

/// Adds the variables that `env` doesn't set.
pub(super) fn env_with_defaults(mut env: Vec<EnvVar>, defaults: &[(&str, &str)]) -> Vec<EnvVar> {
    for (name, value) in defaults {
        if env.iter().any(|f| f.name == *name) {
            continue;
        }

        env.push(EnvVar {
            name: (*name).to_string(),
            value: Some((*value).to_string()),
            value_from: None,
        });
    }

    env
}

/// The container's `TOR_TMP_DIR`, or [`TOR_TMP_DIR`] if the container takes its value from
/// elsewhere, such as a Secret.
fn tor_tmp_dir(container: &Container) -> String {
    container
        .env
        .iter()
        .flatten()
        .find(|env| env.name == TOR_TMP_DIR_ENV)
        .and_then(|env| env.value.clone())
        .unwrap_or_else(|| TOR_TMP_DIR.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use clap::CommandFactory as _;
    use k8s_openapi::api::core::v1::{Container, EnvVar, EnvVarSource};

    use super::{DEFAULTS, hidden_service_mount, tor_env, tor_tmp_dir_mount};
    use crate::cli::CliArgs;

    #[test]
    fn hidden_service_mount_value_returns_the_directory_above_the_hidden_service_in_it() {
        // Arrange
        let mut container = Container {
            env: Some(vec![EnvVar {
                name: "TOR_TMP_DIR".to_string(),
                value: Some("/scratch".to_string()),
                value_from: None,
            }]),
            ..Default::default()
        };

        // Act
        hidden_service_mount(&mut container, "var-lib-tor");

        // Assert
        let actual = container
            .volume_mounts
            .unwrap_or_default()
            .into_iter()
            .map(|f| (f.name, f.mount_path, f.read_only))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![(
                "var-lib-tor".to_string(),
                "/scratch/var/lib/tor".to_string(),
                Some(false)
            )]
        );
    }

    #[test]
    fn tor_env_defaults_returns_every_variable_container_commands_read() {
        // Arrange
        let cli = CliArgs::command();
        let internal = cli.find_subcommand("internal").unwrap();

        // Act
        let actual = [["onionbalance", "run"], ["tor", "check"], ["tor", "run"]]
            .into_iter()
            .flat_map(|[group, command]| {
                internal
                    .find_subcommand(group)
                    .and_then(|f| f.find_subcommand(command))
                    .unwrap()
                    .get_arguments()
                    .filter_map(|f| f.get_env())
                    .map(|f| f.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .collect::<BTreeSet<_>>();

        // Assert
        assert_eq!(actual, DEFAULTS.map(|(name, _)| name.to_string()).into());
    }

    #[test]
    fn tor_env_empty_returns_tor_tmp_dir_and_tor_control_port() {
        // Arrange
        let value = vec![EnvVar {
            name: "OTHER".to_string(),
            value: Some("other".to_string()),
            value_from: None,
        }];

        // Act
        let actual = tor_env(value);

        // Assert
        assert_eq!(
            vec![
                EnvVar {
                    name: "OTHER".to_string(),
                    value: Some("other".to_string()),
                    value_from: None,
                },
                EnvVar {
                    name: "TOR_TMP_DIR".to_string(),
                    value: Some("/tmp/tor".to_string()),
                    value_from: None,
                },
                EnvVar {
                    name: "TOR_CONTROL_PORT".to_string(),
                    value: Some("unix:/run/tor/control/socket".to_string()),
                    value_from: None,
                },
            ],
            actual
        );
    }

    #[test]
    fn tor_env_set_returns_unchanged() {
        // Arrange
        let value = vec![
            EnvVar {
                name: "TOR_CONTROL_PORT".to_string(),
                value: Some("unix:/custom".to_string()),
                value_from: None,
            },
            EnvVar {
                name: "TOR_TMP_DIR".to_string(),
                value: Some("/custom".to_string()),
                value_from: None,
            },
        ];

        // Act
        let actual = tor_env(value.clone());

        // Assert
        assert_eq!(value, actual);
    }

    #[test]
    fn tor_tmp_dir_mount_none_returns_tor_tmp_dir() {
        // Arrange
        let mut container = Container {
            env: None,
            ..Default::default()
        };

        // Act
        tor_tmp_dir_mount(&mut container, "tmp-tor");

        // Assert
        let actual = container
            .volume_mounts
            .unwrap_or_default()
            .into_iter()
            .map(|f| (f.name, f.mount_path, f.read_only))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![("tmp-tor".to_string(), "/tmp/tor".to_string(), Some(false))]
        );
    }

    #[test]
    fn tor_tmp_dir_mount_value_from_returns_tor_tmp_dir() {
        // Arrange
        let mut container = Container {
            env: Some(vec![EnvVar {
                name: "TOR_TMP_DIR".to_string(),
                value: None,
                value_from: Some(EnvVarSource::default()),
            }]),
            ..Default::default()
        };

        // Act
        tor_tmp_dir_mount(&mut container, "tmp-tor");

        // Assert
        let actual = container
            .volume_mounts
            .unwrap_or_default()
            .into_iter()
            .map(|f| (f.name, f.mount_path, f.read_only))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![("tmp-tor".to_string(), "/tmp/tor".to_string(), Some(false))]
        );
    }

    #[test]
    fn tor_tmp_dir_mount_value_returns_value() {
        // Arrange
        let mut container = Container {
            env: Some(vec![EnvVar {
                name: "TOR_TMP_DIR".to_string(),
                value: Some("/var/tmp/tor".to_string()),
                value_from: None,
            }]),
            ..Default::default()
        };

        // Act
        tor_tmp_dir_mount(&mut container, "tmp-tor");

        // Assert
        let actual = container
            .volume_mounts
            .unwrap_or_default()
            .into_iter()
            .map(|f| (f.name, f.mount_path, f.read_only))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![(
                "tmp-tor".to_string(),
                "/var/tmp/tor".to_string(),
                Some(false)
            )]
        );
    }
}
