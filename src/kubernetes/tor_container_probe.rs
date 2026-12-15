use k8s_openapi::api::core::v1::{ExecAction, Probe};

const TOR_OPERATOR: &str = "/opt/tor-operator/tor-operator";

pub fn tor_container_liveness_probe() -> Probe {
    tor_check_probe("responsive", 6)
}

pub fn tor_container_readiness_probe() -> Probe {
    tor_check_probe("bootstrapped", 3)
}

fn tor_check_probe(condition: &str, failure_threshold: i32) -> Probe {
    Probe {
        exec: Some(ExecAction {
            command: Some(vec![
                TOR_OPERATOR.to_string(),
                "tor".to_string(),
                "check".to_string(),
                condition.to_string(),
            ]),
        }),
        failure_threshold: Some(failure_threshold),
        period_seconds: Some(10),
        success_threshold: Some(1),
        timeout_seconds: Some(5),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::{ExecAction, Probe};

    use super::{tor_container_liveness_probe, tor_container_readiness_probe};

    #[test]
    fn tor_container_liveness_probe_returns_tor_check_responsive() {
        // Act
        let actual = tor_container_liveness_probe();

        // Assert
        assert_eq!(
            Probe {
                exec: Some(ExecAction {
                    command: Some(vec![
                        "/opt/tor-operator/tor-operator".to_string(),
                        "tor".to_string(),
                        "check".to_string(),
                        "responsive".to_string(),
                    ]),
                }),
                failure_threshold: Some(6),
                period_seconds: Some(10),
                success_threshold: Some(1),
                timeout_seconds: Some(5),
                ..Default::default()
            },
            actual
        );
    }

    #[test]
    fn tor_container_readiness_probe_returns_tor_check_bootstrapped() {
        // Act
        let actual = tor_container_readiness_probe();

        // Assert
        assert_eq!(
            Probe {
                exec: Some(ExecAction {
                    command: Some(vec![
                        "/opt/tor-operator/tor-operator".to_string(),
                        "tor".to_string(),
                        "check".to_string(),
                        "bootstrapped".to_string(),
                    ]),
                }),
                failure_threshold: Some(3),
                period_seconds: Some(10),
                success_threshold: Some(1),
                timeout_seconds: Some(5),
                ..Default::default()
            },
            actual
        );
    }
}
