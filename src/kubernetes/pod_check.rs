//! Checks that a generated pod agrees with the objects it mounts, so a name
//! or path changed in one place and not the other fails a test.

use std::{collections::BTreeSet, path::Path};

use k8s_openapi::api::core::v1::{ConfigMap, Container, PodSpec, Secret, Volume};

use super::pod_layout::TOR_TMP_DIR_ENV;

/// Panics, naming the mismatch, unless every volume the pod mounts exists, every
/// key it projects from `config_maps` or `secrets` exists, and every absolute
/// path a container is given is in one of its mounts and, in a projected
/// volume, names a projected file. Every `emptyDir` must have a `sizeLimit`. A container with a read-only root must have
/// a writable volume at each path it writes to.
pub(crate) fn assert_pod_consistent(
    pod: &PodSpec,
    config_maps: &[&ConfigMap],
    secrets: &[&Secret],
) {
    let volumes = pod.volumes.as_deref().unwrap_or_default();
    for volume in volumes {
        assert_volume_keys_exist(volume, config_maps, secrets);
        assert!(
            volume
                .empty_dir
                .as_ref()
                .is_none_or(|f| f.size_limit.is_some()),
            "volume {:?} is an emptyDir without a sizeLimit",
            volume.name,
        );
    }

    let containers = pod
        .containers
        .iter()
        .chain(pod.init_containers.iter().flatten());
    for container in containers {
        for path in container_paths(container) {
            assert_path_mounted(container, volumes, path);
        }
        if read_only_root(container) {
            for path in written_paths(container) {
                assert_path_mounted(container, volumes, path);
                assert_path_writable(container, path);
            }
        }
    }
}

/// Panics, naming the setting, unless the pod meets the `restricted` Pod Security Standard and
/// mounts no service account token, and every container has a read-only root.
pub(crate) fn assert_pod_hardened(pod: &PodSpec) {
    assert_eq!(
        pod.automount_service_account_token,
        Some(false),
        "automountServiceAccountToken"
    );

    let context = pod.security_context.clone().unwrap_or_default();
    assert_eq!(context.run_as_non_root, Some(true), "runAsNonRoot");
    assert_eq!(
        context.seccomp_profile.map(|profile| profile.type_),
        Some("RuntimeDefault".to_string()),
        "seccompProfile"
    );

    let containers = pod
        .containers
        .iter()
        .chain(pod.init_containers.iter().flatten());
    for container in containers {
        let name = &container.name;
        let context = container.security_context.clone().unwrap_or_default();
        assert_eq!(
            context.allow_privilege_escalation,
            Some(false),
            "{name}: allowPrivilegeEscalation"
        );
        assert_eq!(
            context
                .capabilities
                .and_then(|capabilities| capabilities.drop),
            Some(vec!["ALL".to_string()]),
            "{name}: capabilities"
        );
        assert_eq!(
            context.read_only_root_filesystem,
            Some(true),
            "{name}: readOnlyRootFilesystem"
        );
    }
}

fn assert_path_writable(container: &Container, path: &str) {
    let mount = container
        .volume_mounts
        .iter()
        .flatten()
        .filter(|mount| Path::new(path).starts_with(&mount.mount_path))
        .max_by_key(|mount| mount.mount_path.len());
    assert!(
        mount.is_some_and(|mount| mount.read_only != Some(true)),
        "container {:?} writes to {path:?} with a read-only root, but no writable volume is mounted there",
        container.name,
    );
}

fn assert_path_mounted(container: &Container, volumes: &[Volume], path: &str) {
    let mount = container
        .volume_mounts
        .iter()
        .flatten()
        .filter(|mount| Path::new(path).starts_with(&mount.mount_path))
        .max_by_key(|mount| mount.mount_path.len())
        .unwrap_or_else(|| {
            panic!(
                "container {:?} uses {path:?}, which isn't in any of its mounts",
                container.name
            )
        });

    let volume = volumes
        .iter()
        .find(|volume| volume.name == mount.name)
        .unwrap_or_else(|| {
            panic!(
                "container {:?} mounts volume {:?}, which the pod doesn't have",
                container.name, mount.name
            )
        });

    let Some(projected) = projected_paths(volume) else {
        return;
    };
    let Ok(file) = Path::new(path).strip_prefix(&mount.mount_path) else {
        return;
    };
    if file.as_os_str().is_empty() {
        return;
    }
    assert!(
        projected.contains(file.to_string_lossy().as_ref()),
        "container {:?} uses {path:?}, which volume {:?} doesn't project",
        container.name,
        volume.name,
    );
}

fn assert_volume_keys_exist(volume: &Volume, config_maps: &[&ConfigMap], secrets: &[&Secret]) {
    if let Some(source) = &volume.config_map {
        let config_map = config_maps
            .iter()
            .find(|config_map| config_map.metadata.name.as_deref() == Some(source.name.as_str()))
            .unwrap_or_else(|| {
                panic!(
                    "volume {:?} mounts ConfigMap {:?}, which wasn't generated",
                    volume.name, source.name
                )
            });
        let data = config_map.data.as_ref();
        for item in source.items.iter().flatten() {
            assert!(
                data.is_some_and(|data| data.contains_key(&item.key)),
                "volume {:?} projects key {:?}, which ConfigMap {:?} doesn't have",
                volume.name,
                item.key,
                source.name,
            );
        }
    }

    if let Some(source) = &volume.secret {
        let secret = secrets
            .iter()
            .find(|secret| secret.metadata.name == source.secret_name)
            .unwrap_or_else(|| {
                panic!(
                    "volume {:?} mounts Secret {:?}, which wasn't generated",
                    volume.name, source.secret_name
                )
            });
        let data = secret.data.as_ref();
        for item in source.items.iter().flatten() {
            assert!(
                data.is_some_and(|data| data.contains_key(&item.key)),
                "volume {:?} projects key {:?}, which Secret {:?} doesn't have",
                volume.name,
                item.key,
                source.secret_name,
            );
        }
    }
}

/// The absolute paths a container is given: its command and arguments, its
/// probes' commands, and a `unix:` control port.
fn container_paths(container: &Container) -> impl Iterator<Item = &str> {
    let probe_commands = [
        &container.liveness_probe,
        &container.readiness_probe,
        &container.startup_probe,
    ]
    .into_iter()
    .flatten()
    .filter_map(|probe| probe.exec.as_ref())
    .flat_map(|exec| exec.command.iter().flatten());
    let control_ports = container
        .env
        .iter()
        .flatten()
        .filter_map(|env| env.value.as_deref())
        .filter_map(|value| value.strip_prefix("unix:"));

    container
        .command
        .iter()
        .flatten()
        .chain(container.args.iter().flatten())
        .chain(probe_commands)
        .map(String::as_str)
        .chain(control_ports)
        .filter(|value| value.starts_with('/'))
}

fn read_only_root(container: &Container) -> bool {
    container
        .security_context
        .as_ref()
        .and_then(|f| f.read_only_root_filesystem)
        == Some(true)
}

/// The paths a container writes to: its `TOR_TMP_DIR`, and tor's control directory.
fn written_paths(container: &Container) -> impl Iterator<Item = &str> {
    let tmp_dir = container
        .env
        .iter()
        .flatten()
        .filter(|env| env.name == TOR_TMP_DIR_ENV)
        .filter_map(|env| env.value.as_deref());
    let control_dir = container
        .args
        .iter()
        .flat_map(|args| args.windows(2))
        .filter(|pair| pair[0] == "--control-dir")
        .map(|pair| pair[1].as_str());
    tmp_dir.chain(control_dir)
}

/// The files a `ConfigMap` or Secret volume projects, or `None` for any other volume.
fn projected_paths(volume: &Volume) -> Option<BTreeSet<&str>> {
    let items = volume
        .config_map
        .as_ref()
        .map(|source| &source.items)
        .or_else(|| volume.secret.as_ref().map(|source| &source.items))?;
    Some(
        items
            .iter()
            .flatten()
            .map(|item| item.path.as_str())
            .collect(),
    )
}
