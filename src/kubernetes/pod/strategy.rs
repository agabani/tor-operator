use k8s_openapi::{
    api::apps::v1::{DeploymentStrategy, RollingUpdateDeployment},
    apimachinery::pkg::util::intstr::IntOrString,
};

/// Starts stopping a pod before its replacement starts, so that two pods run with one key only
/// while the old one drains.
pub(crate) fn stop_before_start() -> DeploymentStrategy {
    DeploymentStrategy {
        rolling_update: Some(RollingUpdateDeployment {
            max_surge: Some(IntOrString::Int(0)),
            max_unavailable: Some(IntOrString::Int(1)),
        }),
        type_: Some("RollingUpdate".into()),
    }
}
