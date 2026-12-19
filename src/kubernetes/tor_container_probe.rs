use k8s_openapi::api::core::v1::{ExecAction, Probe};

const TOR_OPERATOR: &str = "/opt/tor-operator/tor-operator";

/// Fills in what the customer's probe leaves unset: a probe with its own handler is kept as it is.
pub(crate) fn tor_container_liveness_probe(value: Option<Probe>) -> Probe {
    tor_check_probe(value, "responsive", 6)
}

/// Fills in what the customer's probe leaves unset: a probe with its own handler is kept as it is.
pub(crate) fn tor_container_readiness_probe(value: Option<Probe>) -> Probe {
    tor_check_probe(value, "bootstrapped", 3)
}

fn tor_check_probe(value: Option<Probe>, condition: &str, failure_threshold: i32) -> Probe {
    let mut value = value.unwrap_or_default();

    if value.exec.is_some()
        || value.grpc.is_some()
        || value.http_get.is_some()
        || value.tcp_socket.is_some()
    {
        return value;
    }

    value.exec = Some(ExecAction {
        command: Some(vec![
            TOR_OPERATOR.to_string(),
            "internal".to_string(),
            "tor".to_string(),
            "check".to_string(),
            condition.to_string(),
        ]),
    });

    if value.failure_threshold.is_none() {
        value.failure_threshold = Some(failure_threshold);
    }

    if value.period_seconds.is_none() {
        value.period_seconds = Some(10);
    }

    if value.success_threshold.is_none() {
        value.success_threshold = Some(1);
    }

    if value.timeout_seconds.is_none() {
        value.timeout_seconds = Some(5);
    }

    value
}

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::{ExecAction, Probe, TCPSocketAction};
    use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

    use super::{tor_container_liveness_probe, tor_container_readiness_probe};

    fn tor_check(condition: &str) -> ExecAction {
        ExecAction {
            command: Some(vec![
                "/opt/tor-operator/tor-operator".to_string(),
                "internal".to_string(),
                "tor".to_string(),
                "check".to_string(),
                condition.to_string(),
            ]),
        }
    }

    #[test]
    fn tor_container_liveness_probe_customer_handler_returns_kept() {
        // Arrange
        let value = Probe {
            failure_threshold: Some(1),
            tcp_socket: Some(TCPSocketAction {
                port: IntOrString::Int(9050),
                ..Default::default()
            }),
            ..Default::default()
        };

        // Act
        let actual = tor_container_liveness_probe(Some(value.clone()));

        // Assert
        assert_eq!(value, actual);
    }

    #[test]
    fn tor_container_liveness_probe_customer_thresholds_returns_filled() {
        // Arrange
        let value = Probe {
            failure_threshold: Some(10),
            initial_delay_seconds: Some(30),
            ..Default::default()
        };

        // Act
        let actual = tor_container_liveness_probe(Some(value));

        // Assert
        assert_eq!(
            Probe {
                exec: Some(tor_check("responsive")),
                failure_threshold: Some(10),
                initial_delay_seconds: Some(30),
                period_seconds: Some(10),
                success_threshold: Some(1),
                timeout_seconds: Some(5),
                ..Default::default()
            },
            actual
        );
    }

    #[test]
    fn tor_container_liveness_probe_none_returns_tor_check_responsive() {
        // Act
        let actual = tor_container_liveness_probe(None);

        // Assert
        assert_eq!(
            Probe {
                exec: Some(tor_check("responsive")),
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
    fn tor_container_readiness_probe_none_returns_tor_check_bootstrapped() {
        // Act
        let actual = tor_container_readiness_probe(None);

        // Assert
        assert_eq!(
            Probe {
                exec: Some(tor_check("bootstrapped")),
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
