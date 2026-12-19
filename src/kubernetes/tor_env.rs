use k8s_openapi::api::core::v1::EnvVar;

use super::pod_layout::CONTROL_PORT;

const DEFAULTS: [(&str, &str); 2] = [
    ("TOR_TMP_DIR", "/tmp/tor"),
    ("TOR_CONTROL_PORT", CONTROL_PORT),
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
    use k8s_openapi::api::core::v1::EnvVar;

    use super::tor_env;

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
