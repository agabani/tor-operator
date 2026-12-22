//! What the operator puts in the pods it makes.

#[cfg(test)]
mod check;
mod container_probe;
mod container_security_context;
mod drain;
mod image_config;
pub(crate) mod layout;
mod security_context;
mod strategy;
mod tor_container;
mod tor_env;
mod tor_metrics_container;
mod vec_get_or_insert;
mod volumes;

#[cfg(test)]
pub(crate) use check::{assert_pod_consistent, assert_pod_hardened};
pub(crate) use container_probe::{
    onionbalance_container_liveness_probe, tor_container_liveness_probe,
    tor_container_readiness_probe,
};
pub(crate) use container_security_context::{read_only_root_filesystem, secure_containers};
pub(crate) use drain::{drain, drain_grace_period_seconds};
pub(crate) use image_config::{ImageConfig, default_image};
pub(crate) use security_context::pod_security_context;
pub(crate) use strategy::stop_before_start;
pub(crate) use tor_container::{tor_container, tor_operator_init_containers};
pub(crate) use tor_env::{hidden_service_mount, tor_env, tor_tmp_dir_mount};
pub(crate) use tor_metrics_container::tor_metrics_container;
pub(crate) use vec_get_or_insert::vec_get_or_insert;
pub(crate) use volumes::{empty_dir_volume, memory_volume, secret_volume, volume_mount};
