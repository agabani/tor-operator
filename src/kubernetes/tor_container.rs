use k8s_openapi::api::core::v1::Container;

use super::{
    DeploymentSettings, ImageConfig, secure_containers, tor_container_liveness_probe,
    tor_container_readiness_probe, tor_env, vec_get_or_insert, volume_mount,
};

/// The files of an `OnionKey`'s Secret that tor reads for an onion service.
pub(crate) const HIDDEN_SERVICE_FILES: [&str; 3] =
    ["hostname", "hs_ed25519_public_key", "hs_ed25519_secret_key"];

/// Copies the onion service's keys, from the `etc-secrets` volume, to where tor reads them.
pub(crate) const HIDDEN_SERVICE_SETUP: [&str; 3] = [
    "mkdir -p $TOR_TMP_DIR/var/lib/tor/hidden_service",
    "chmod 700 $TOR_TMP_DIR/var/lib/tor/hidden_service",
    "cp -L /etc/secrets/* $TOR_TMP_DIR/var/lib/tor/hidden_service",
];

/// Sets up the `tor` container, which runs `setup` and then tor with the generated torrc.
pub(crate) fn tor_container<'a>(
    containers: &'a mut Vec<Container>,
    image: &ImageConfig,
    setup: &[&str],
) -> &'a mut Container {
    let container = vec_get_or_insert(containers, |f| f.name == "tor");
    container.name = "tor".to_string();
    container.args = Some(vec!["-c".into(), tor_script(setup)]);
    container.command = Some(vec!["/bin/bash".into()]);
    container.env = Some(tor_env(container.env.take().unwrap_or_default()));
    container.image = Some(image.uri.clone());
    container.image_pull_policy = Some(image.pull_policy.clone());
    container.liveness_probe = Some(tor_container_liveness_probe(
        container.liveness_probe.take(),
    ));
    container.readiness_probe = Some(tor_container_readiness_probe(
        container.readiness_probe.take(),
    ));
    container
}

/// The init containers: the Deployment's own, and `tor-operator`, which copies its binary to the
/// `opt-tor-operator` volume for the `tor` container's probes.
pub(crate) fn tor_operator_init_containers(
    settings: &DeploymentSettings,
    image: &ImageConfig,
) -> Vec<Container> {
    let mut containers = settings.init_containers.clone().unwrap_or_default();

    let container = vec_get_or_insert(&mut containers, |f| f.name == "tor-operator");
    container.name = "tor-operator".to_string();
    container.args = Some(vec![
        "internal".into(),
        "binary".into(),
        "copy".into(),
        "/opt/tor-operator/tor-operator".into(),
    ]);
    container.command = Some(vec!["tor-operator".into()]);
    container.image = Some(image.uri.clone());
    container.image_pull_policy = Some(image.pull_policy.clone());
    volume_mount(container, "opt-tor-operator", "/opt/tor-operator", false);

    secure_containers(&mut containers);
    containers
}

fn tor_script(setup: &[&str]) -> String {
    let mut commands = vec!["mkdir -p -m 700 $TOR_TMP_DIR"];
    commands.extend_from_slice(setup);
    commands.extend_from_slice(&[
        // torrc
        "mkdir -p $TOR_TMP_DIR/usr/local/etc/tor",
        "envsubst < /etc/configs/torrc > $TOR_TMP_DIR/usr/local/etc/tor/torrc",
        // data directory
        "mkdir -p $TOR_TMP_DIR/home/.tor",
        "chmod 700 $TOR_TMP_DIR/home/.tor",
        // control socket
        "mkdir -p /run/tor/control",
        "chmod 700 /run/tor/control",
        // executable
        "tor -f $TOR_TMP_DIR/usr/local/etc/tor/torrc",
    ]);
    commands.join(" && ")
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::core::v1::{Capabilities, EnvVar, ResourceRequirements, SecurityContext, VolumeMount},
        apimachinery::pkg::api::resource::Quantity,
    };

    use super::*;

    fn image() -> ImageConfig {
        ImageConfig {
            pull_policy: "pull-policy".to_string(),
            uri: "uri".to_string(),
        }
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
        let actual = tor_container(&mut containers, &image(), &[]).env.clone();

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
    fn tor_container_setup_returns_setup_before_tor() {
        // Arrange
        let mut containers = vec![];

        // Act
        let actual = tor_container(&mut containers, &image(), &["echo setup"])
            .args
            .clone();

        // Assert
        assert_eq!(
            actual,
            Some(vec![
                "-c".to_string(),
                [
                    "mkdir -p -m 700 $TOR_TMP_DIR",
                    "echo setup",
                    "mkdir -p $TOR_TMP_DIR/usr/local/etc/tor",
                    "envsubst < /etc/configs/torrc > $TOR_TMP_DIR/usr/local/etc/tor/torrc",
                    "mkdir -p $TOR_TMP_DIR/home/.tor",
                    "chmod 700 $TOR_TMP_DIR/home/.tor",
                    "mkdir -p /run/tor/control",
                    "chmod 700 /run/tor/control",
                    "tor -f $TOR_TMP_DIR/usr/local/etc/tor/torrc",
                ]
                .join(" && "),
            ])
        );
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
                command: Some(vec!["tor-operator".to_string()]),
                image: Some("uri".to_string()),
                image_pull_policy: Some("pull-policy".to_string()),
                name: "tor-operator".to_string(),
                security_context: Some(SecurityContext {
                    allow_privilege_escalation: Some(false),
                    capabilities: Some(Capabilities {
                        drop: Some(vec!["ALL".to_string()]),
                        ..Default::default()
                    }),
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
