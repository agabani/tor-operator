use k8s_openapi::{
    api::core::v1::{
        ConfigMapVolumeSource, Container, EmptyDirVolumeSource, KeyToPath, SecretVolumeSource,
        Volume,
    },
    apimachinery::pkg::api::resource::Quantity,
};

use super::vec_get_or_insert;

/// Sets the volume `name` to the `ConfigMap`'s `keys`, each readable only by its owner.
pub(crate) fn config_map_volume(
    volumes: &mut Vec<Volume>,
    name: &str,
    config_map_name: String,
    keys: &[&str],
) {
    let volume = vec_get_or_insert(volumes, |f| f.name == name);
    volume.name = name.to_string();
    volume.config_map = Some(ConfigMapVolumeSource {
        default_mode: Some(0o400),
        items: Some(key_to_paths(keys)),
        name: config_map_name,
        optional: Some(false),
    });
}

/// Sets the volume `name` to an empty directory, limited to `size_limit` unless the volume sets
/// its own limit.
pub(crate) fn empty_dir_volume(volumes: &mut Vec<Volume>, name: &str, size_limit: &str) {
    let volume = vec_get_or_insert(volumes, |f| f.name == name);
    volume.name = name.to_string();
    volume
        .empty_dir
        .get_or_insert_with(EmptyDirVolumeSource::default)
        .size_limit
        .get_or_insert_with(|| Quantity(size_limit.to_string()));
}

fn key_to_paths(keys: &[&str]) -> Vec<KeyToPath> {
    keys.iter()
        .map(|key| KeyToPath {
            key: (*key).to_string(),
            mode: Some(0o400),
            path: (*key).to_string(),
        })
        .collect()
}

/// Sets the volume `name` to the Secret's `keys`, each readable only by its owner.
pub(crate) fn secret_volume(
    volumes: &mut Vec<Volume>,
    name: &str,
    secret_name: String,
    keys: &[&str],
) {
    let volume = vec_get_or_insert(volumes, |f| f.name == name);
    volume.name = name.to_string();
    volume.secret = Some(SecretVolumeSource {
        default_mode: Some(0o400),
        items: Some(key_to_paths(keys)),
        optional: Some(false),
        secret_name: Some(secret_name),
    });
}

/// Mounts the volume `name` at `mount_path` in the container.
pub(crate) fn volume_mount(
    container: &mut Container,
    name: &str,
    mount_path: &str,
    read_only: bool,
) {
    let volume_mounts = container.volume_mounts.get_or_insert_with(Default::default);
    let volume_mount = vec_get_or_insert(volume_mounts, |f| f.name == name);
    volume_mount.name = name.to_string();
    volume_mount.mount_path = mount_path.to_string();
    volume_mount.read_only = Some(read_only);
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::{HostPathVolumeSource, VolumeMount};

    use super::*;

    #[test]
    fn config_map_volume_empty_returns_keys_owner_read_only() {
        // Arrange
        let mut volumes = vec![];

        // Act
        config_map_volume(
            &mut volumes,
            "etc-configs",
            "a".to_string(),
            &["torrc", "ob_config"],
        );

        // Assert
        let actual = volumes;
        assert_eq!(
            actual,
            vec![Volume {
                config_map: Some(ConfigMapVolumeSource {
                    default_mode: Some(0o400),
                    items: Some(vec![
                        KeyToPath {
                            key: "torrc".to_string(),
                            mode: Some(0o400),
                            path: "torrc".to_string(),
                        },
                        KeyToPath {
                            key: "ob_config".to_string(),
                            mode: Some(0o400),
                            path: "ob_config".to_string(),
                        },
                    ]),
                    name: "a".to_string(),
                    optional: Some(false),
                }),
                name: "etc-configs".to_string(),
                ..Default::default()
            }]
        );
    }

    #[test]
    fn empty_dir_volume_customer_size_limit_returns_kept() {
        // Arrange
        let customer = Volume {
            empty_dir: Some(EmptyDirVolumeSource {
                medium: Some("Memory".to_string()),
                size_limit: Some(Quantity("1Gi".to_string())),
            }),
            name: "run-tor".to_string(),
            ..Default::default()
        };
        let mut volumes = vec![customer.clone()];

        // Act
        empty_dir_volume(&mut volumes, "run-tor", "64Mi");

        // Assert
        let actual = volumes;
        assert_eq!(actual, vec![customer]);
    }

    #[test]
    fn empty_dir_volume_customer_volume_returns_kept_in_place() {
        // Arrange
        let mut volumes = vec![
            Volume {
                host_path: Some(HostPathVolumeSource {
                    path: "/h".to_string(),
                    type_: None,
                }),
                name: "run-tor".to_string(),
                ..Default::default()
            },
            Volume {
                name: "custom".to_string(),
                ..Default::default()
            },
        ];

        // Act
        empty_dir_volume(&mut volumes, "run-tor", "64Mi");

        // Assert
        let actual = volumes;
        assert_eq!(
            actual,
            vec![
                Volume {
                    empty_dir: Some(EmptyDirVolumeSource {
                        size_limit: Some(Quantity("64Mi".to_string())),
                        ..Default::default()
                    }),
                    host_path: Some(HostPathVolumeSource {
                        path: "/h".to_string(),
                        type_: None,
                    }),
                    name: "run-tor".to_string(),
                    ..Default::default()
                },
                Volume {
                    name: "custom".to_string(),
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn empty_dir_volume_empty_returns_appended() {
        // Arrange
        let mut volumes = vec![];

        // Act
        empty_dir_volume(&mut volumes, "run-tor", "64Mi");

        // Assert
        let actual = volumes;
        assert_eq!(
            actual,
            vec![Volume {
                empty_dir: Some(EmptyDirVolumeSource {
                    size_limit: Some(Quantity("64Mi".to_string())),
                    ..Default::default()
                }),
                name: "run-tor".to_string(),
                ..Default::default()
            }]
        );
    }

    #[test]
    fn secret_volume_empty_returns_keys_owner_read_only() {
        // Arrange
        let mut volumes = vec![];

        // Act
        secret_volume(&mut volumes, "etc-secrets", "a".to_string(), &["hostname"]);

        // Assert
        let actual = volumes;
        assert_eq!(
            actual,
            vec![Volume {
                name: "etc-secrets".to_string(),
                secret: Some(SecretVolumeSource {
                    default_mode: Some(0o400),
                    items: Some(vec![KeyToPath {
                        key: "hostname".to_string(),
                        mode: Some(0o400),
                        path: "hostname".to_string(),
                    }]),
                    optional: Some(false),
                    secret_name: Some("a".to_string()),
                }),
                ..Default::default()
            }]
        );
    }

    #[test]
    fn volume_mount_customer_mount_returns_overwritten_in_place() {
        // Arrange
        let mut container = Container {
            volume_mounts: Some(vec![
                VolumeMount {
                    mount_path: "/x".to_string(),
                    name: "run-tor".to_string(),
                    sub_path: Some("s".to_string()),
                    ..Default::default()
                },
                VolumeMount {
                    mount_path: "/c".to_string(),
                    name: "custom".to_string(),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };

        // Act
        volume_mount(&mut container, "run-tor", "/run/tor", false);

        // Assert
        let actual = container.volume_mounts;
        assert_eq!(
            actual,
            Some(vec![
                VolumeMount {
                    mount_path: "/run/tor".to_string(),
                    name: "run-tor".to_string(),
                    read_only: Some(false),
                    sub_path: Some("s".to_string()),
                    ..Default::default()
                },
                VolumeMount {
                    mount_path: "/c".to_string(),
                    name: "custom".to_string(),
                    ..Default::default()
                },
            ])
        );
    }

    #[test]
    fn volume_mount_empty_returns_appended() {
        // Arrange
        let mut container = Container::default();

        // Act
        volume_mount(&mut container, "etc-secrets", "/etc/secrets", true);

        // Assert
        let actual = container.volume_mounts;
        assert_eq!(
            actual,
            Some(vec![VolumeMount {
                mount_path: "/etc/secrets".to_string(),
                name: "etc-secrets".to_string(),
                read_only: Some(true),
                ..Default::default()
            }])
        );
    }
}
