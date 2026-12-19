use k8s_openapi::api::core::v1::EnvVar;

use super::pod_layout::{CONTROL_PORT, TOR_CONTROL_PORT_ENV, TOR_TMP_DIR, TOR_TMP_DIR_ENV};

const DEFAULTS: [(&str, &str); 2] = [
    (TOR_TMP_DIR_ENV, TOR_TMP_DIR),
    (TOR_CONTROL_PORT_ENV, CONTROL_PORT),
];

pub(crate) fn tor_env(mut value: Vec<EnvVar>) -> Vec<EnvVar> {
    for (name, default) in DEFAULTS {
        if value.iter().any(|env| env.name == name) {
            continue;
        }

        value.push(EnvVar {
            name: name.to_string(),
            value: Some(default.to_string()),
            value_from: None,
        });
    }

    value
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use clap::CommandFactory as _;
    use k8s_openapi::api::core::v1::EnvVar;

    use super::{DEFAULTS, tor_env};
    use crate::cli::CliArgs;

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
}
