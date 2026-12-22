use k8s_openapi::{
    api::core::v1::{Container, EmptyDirVolumeSource, KeyToPath, SecretVolumeSource, Volume},
    apimachinery::pkg::api::resource::Quantity,
};

use super::vec_get_or_insert;

/// The `medium` of an `emptyDir` volume that is in the node's memory, not on its disk.
const MEMORY_MEDIUM: &str = "Memory";

fn empty_dir<'a>(
    volumes: &'a mut Vec<Volume>,
    name: &str,
    size_limit: &str,
) -> &'a mut EmptyDirVolumeSource {
    let volume = vec_get_or_insert(volumes, |f| f.name == name);
    volume.name = name.to_string();
    let empty_dir = volume
        .empty_dir
        .get_or_insert_with(EmptyDirVolumeSource::default);
    empty_dir
        .size_limit
        .get_or_insert_with(|| Quantity(size_limit.to_string()));
    empty_dir
}

/// Sets the volume `name` to an empty directory, limited to `size_limit` unless the volume sets
/// its own limit. A volume with another source, such as a `PersistentVolumeClaim`, is kept.
pub(crate) fn empty_dir_volume(volumes: &mut Vec<Volume>, name: &str, size_limit: &str) {
    let without_source = Volume {
        name: name.to_string(),
        ..Default::default()
    };
    if volumes.iter().any(|volume| {
        volume.name == name && volume.empty_dir.is_none() && *volume != without_source
    }) {
        return;
    }
    empty_dir(volumes, name, size_limit);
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

/// Sets the volume `name` to an empty directory in memory, whatever medium the volume sets, so
/// that what is written to it never reaches the node's disk. Limited to `size_limit` unless the
/// volume sets its own limit, which also counts towards its containers' memory.
pub(crate) fn memory_volume(volumes: &mut Vec<Volume>, name: &str, size_limit: &str) {
    empty_dir(volumes, name, size_limit).medium = Some(MEMORY_MEDIUM.to_string());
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
    use k8s_openapi::api::core::v1::{PersistentVolumeClaimVolumeSource, VolumeMount};

    use super::*;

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
    fn empty_dir_volume_customer_source_returns_kept() {
        // Arrange
        let customer = Volume {
            name: "tmp-tor".to_string(),
            persistent_volume_claim: Some(PersistentVolumeClaimVolumeSource {
                claim_name: "tor-data".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut volumes = vec![customer.clone()];

        // Act
        empty_dir_volume(&mut volumes, "tmp-tor", "64Mi");

        // Assert
        let actual = volumes;
        assert_eq!(actual, vec![customer]);
    }

    #[test]
    fn empty_dir_volume_customer_volume_returns_kept_in_place() {
        // Arrange
        let mut volumes = vec![
            Volume {
                empty_dir: Some(EmptyDirVolumeSource {
                    medium: Some("Memory".to_string()),
                    ..Default::default()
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
                        medium: Some("Memory".to_string()),
                        size_limit: Some(Quantity("64Mi".to_string())),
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
    fn memory_volume_customer_disk_volume_returns_in_memory() {
        // Arrange
        let mut volumes = vec![Volume {
            empty_dir: Some(EmptyDirVolumeSource {
                medium: Some(String::new()),
                size_limit: Some(Quantity("2Mi".to_string())),
            }),
            name: "var-lib-tor".to_string(),
            ..Default::default()
        }];

        // Act
        memory_volume(&mut volumes, "var-lib-tor", "1Mi");

        // Assert
        let actual = volumes;
        assert_eq!(
            actual,
            vec![Volume {
                empty_dir: Some(EmptyDirVolumeSource {
                    medium: Some("Memory".to_string()),
                    size_limit: Some(Quantity("2Mi".to_string())),
                }),
                name: "var-lib-tor".to_string(),
                ..Default::default()
            }]
        );
    }

    #[test]
    fn memory_volume_empty_returns_appended_in_memory() {
        // Arrange
        let mut volumes = vec![];

        // Act
        memory_volume(&mut volumes, "var-lib-tor", "1Mi");

        // Assert
        let actual = volumes;
        assert_eq!(
            actual,
            vec![Volume {
                empty_dir: Some(EmptyDirVolumeSource {
                    medium: Some("Memory".to_string()),
                    size_limit: Some(Quantity("1Mi".to_string())),
                }),
                name: "var-lib-tor".to_string(),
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
