use k8s_openapi::api::core::v1::EnvVar;

const DEFAULTS: [(&str, &str); 1] = [("TOR_TMP_DIR", "/tmp/tor")];

pub fn tor_env(mut value: Vec<EnvVar>) -> Vec<EnvVar> {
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
    fn tor_env_empty_returns_tor_tmp_dir() {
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
            ],
            actual
        );
    }

    #[test]
    fn tor_env_set_returns_unchanged() {
        // Arrange
        let value = vec![EnvVar {
            name: "TOR_TMP_DIR".to_string(),
            value: Some("/custom".to_string()),
            value_from: None,
        }];

        // Act
        let actual = tor_env(value.clone());

        // Assert
        assert_eq!(value, actual);
    }
}
