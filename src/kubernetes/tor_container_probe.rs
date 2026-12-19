use k8s_openapi::api::core::v1::{ExecAction, Probe};

use super::pod_layout::TOR_OPERATOR_BINARY as TOR_OPERATOR;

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

    value.failure_threshold.get_or_insert(failure_threshold);
    value.period_seconds.get_or_insert(10);
    value.success_threshold.get_or_insert(1);
    value.timeout_seconds.get_or_insert(5);

    value
}

#[cfg(test)]
mod tests {
    use crate::{
        cli::{InternalCommands, TorCommands, parse_internal},
        commands::internal::tor_check::{
            TorCheckArgs, TorCheckArgsCondition, TorCheckArgsTorControlPort,
        },
        kubernetes::pod_layout::{CONTROL_PORT, CONTROL_SOCKET},
    };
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

    /// The `tor check` a probe's command runs, given the control port the `tor` container's environment sets.
    fn parse_tor_check(command: Vec<String>) -> TorCheckArgs {
        let command_line = command
            .into_iter()
            .chain(["--tor-control-port".to_string(), CONTROL_PORT.to_string()]);
        let InternalCommands::Tor(TorCommands::Check(args)) = parse_internal(command_line) else {
            panic!("not tor check");
        };
        args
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
    fn tor_container_liveness_probe_none_returns_parsed_responsive_check() {
        // Arrange
        let command = tor_container_liveness_probe(None)
            .exec
            .and_then(|f| f.command)
            .unwrap();

        // Act
        let actual = parse_tor_check(command);

        // Assert
        assert_eq!(
            actual,
            TorCheckArgs {
                condition: TorCheckArgsCondition::Responsive,
                tor_control_port: TorCheckArgsTorControlPort::Unix(CONTROL_SOCKET.into()),
            }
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
    fn tor_container_readiness_probe_customer_timings_returns_kept() {
        // Arrange
        let value = Probe {
            failure_threshold: Some(7),
            period_seconds: Some(30),
            success_threshold: Some(2),
            timeout_seconds: Some(20),
            ..Default::default()
        };

        // Act
        let actual = tor_container_readiness_probe(Some(value.clone()));

        // Assert
        assert_eq!(
            Probe {
                exec: None,
                ..actual
            },
            value
        );
    }

    #[test]
    fn tor_container_readiness_probe_none_returns_parsed_bootstrapped_check() {
        // Arrange
        let command = tor_container_readiness_probe(None)
            .exec
            .and_then(|f| f.command)
            .unwrap();

        // Act
        let actual = parse_tor_check(command);

        // Assert
        assert_eq!(
            actual,
            TorCheckArgs {
                condition: TorCheckArgsCondition::Bootstrapped,
                tor_control_port: TorCheckArgsTorControlPort::Unix(CONTROL_SOCKET.into()),
            }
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
