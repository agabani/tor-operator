use k8s_openapi::api::core::v1::{ExecAction, Probe};

use super::layout::TOR_OPERATOR_BINARY;
use crate::commands::internal::{onionbalance_check, tor_check::TorCheckArgsCondition};

/// Fills in what the customer's probe leaves unset: a probe with its own handler is kept as it is.
pub(crate) fn onionbalance_container_liveness_probe(value: Option<Probe>) -> Probe {
    exec_probe(value, onionbalance_check::container_args(), 3)
}

/// Fills in what the customer's probe leaves unset, checking `condition`: a probe with its own
/// handler is kept as it is.
pub(crate) fn tor_container_liveness_probe(
    value: Option<Probe>,
    condition: TorCheckArgsCondition,
) -> Probe {
    exec_probe(value, tor_check_args(condition), 6)
}

/// Fills in what the customer's probe leaves unset, checking `condition`: a probe with its own
/// handler is kept as it is.
pub(crate) fn tor_container_readiness_probe(
    value: Option<Probe>,
    condition: TorCheckArgsCondition,
) -> Probe {
    exec_probe(value, tor_check_args(condition), 3)
}

fn exec_probe(value: Option<Probe>, args: Vec<String>, failure_threshold: i32) -> Probe {
    let mut value = value.unwrap_or_default();

    if value.exec.is_some()
        || value.grpc.is_some()
        || value.http_get.is_some()
        || value.tcp_socket.is_some()
    {
        return value;
    }

    value.exec = Some(ExecAction {
        command: Some(
            std::iter::once(TOR_OPERATOR_BINARY.to_string())
                .chain(args)
                .collect(),
        ),
    });

    value.failure_threshold.get_or_insert(failure_threshold);
    value.period_seconds.get_or_insert(10);
    value.success_threshold.get_or_insert(1);
    value.timeout_seconds.get_or_insert(5);

    value
}

fn tor_check_args(condition: TorCheckArgsCondition) -> Vec<String> {
    vec![
        "internal".into(),
        "tor".into(),
        "check".into(),
        condition.into(),
    ]
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        api::core::v1::TCPSocketAction, apimachinery::pkg::util::intstr::IntOrString,
    };

    use super::*;
    use crate::{
        cli::{InternalCommands, TorCommands, parse_internal},
        commands::internal::tor_check::{TorCheckArgs, TorCheckArgsTorControlPort},
        kubernetes::pod::layout::{CONTROL_PORT, CONTROL_SOCKET},
    };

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
    fn onionbalance_container_liveness_probe_none_returns_onionbalance_check() {
        // Act
        let actual = onionbalance_container_liveness_probe(None);

        // Assert
        assert_eq!(
            Probe {
                exec: Some(ExecAction {
                    command: Some(vec![
                        "/opt/tor-operator/tor-operator".to_string(),
                        "internal".to_string(),
                        "onionbalance".to_string(),
                        "check".to_string(),
                        "--status-socket".to_string(),
                        "/run/onionbalance/status".to_string(),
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
        let actual = tor_container_liveness_probe(
            Some(value.clone()),
            TorCheckArgsCondition::ControlPortResponsive,
        );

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
        let actual =
            tor_container_liveness_probe(Some(value), TorCheckArgsCondition::ControlPortResponsive);

        // Assert
        assert_eq!(
            Probe {
                exec: Some(tor_check("control-port-responsive")),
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
    fn tor_container_liveness_probe_none_returns_parsed_control_port_responsive_check() {
        // Arrange
        let command =
            tor_container_liveness_probe(None, TorCheckArgsCondition::ControlPortResponsive)
                .exec
                .and_then(|f| f.command)
                .unwrap();

        // Act
        let actual = parse_tor_check(command);

        // Assert
        assert_eq!(
            actual,
            TorCheckArgs {
                condition: TorCheckArgsCondition::ControlPortResponsive,
                tor_control_port: TorCheckArgsTorControlPort::Unix(CONTROL_SOCKET.into()),
            }
        );
    }

    #[test]
    fn tor_container_liveness_probe_none_returns_tor_check_control_port_responsive() {
        // Act
        let actual =
            tor_container_liveness_probe(None, TorCheckArgsCondition::ControlPortResponsive);

        // Assert
        assert_eq!(
            Probe {
                exec: Some(tor_check("control-port-responsive")),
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
        let actual = tor_container_readiness_probe(
            Some(value.clone()),
            TorCheckArgsCondition::CircuitEstablished,
        );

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
    fn tor_container_readiness_probe_none_returns_parsed_circuit_established_check() {
        // Arrange
        let command =
            tor_container_readiness_probe(None, TorCheckArgsCondition::CircuitEstablished)
                .exec
                .and_then(|f| f.command)
                .unwrap();

        // Act
        let actual = parse_tor_check(command);

        // Assert
        assert_eq!(
            actual,
            TorCheckArgs {
                condition: TorCheckArgsCondition::CircuitEstablished,
                tor_control_port: TorCheckArgsTorControlPort::Unix(CONTROL_SOCKET.into()),
            }
        );
    }

    #[test]
    fn tor_container_readiness_probe_none_returns_tor_check_circuit_established() {
        // Act
        let actual = tor_container_readiness_probe(None, TorCheckArgsCondition::CircuitEstablished);

        // Assert
        assert_eq!(
            Probe {
                exec: Some(tor_check("circuit-established")),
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
