use std::{
    io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use clap::Args;
use k8s_openapi::jiff::{SignedDuration, Timestamp, civil::DateTime, tz::TimeZone};
use tokio::time::timeout;

use crate::{
    kubernetes::pod::layout::ONIONBALANCE_STATUS_SOCKET,
    tor::{get_onionbalance_status, newest_descriptor_age},
};

/// Inside the probe's 5 s timeout.
const READ_TIMEOUT: Duration = Duration::from_secs(4);

/// How long Onion Balance can go without receiving any `OnionService`'s descriptor. It asks every
/// minute, but tor asks each of the 6 or so directories of an address at most once in 15 minutes
/// (`REND_HID_SERV_DIR_REQUERY_PERIOD`), so about 10 minutes without one is normal.
const MAX_DESCRIPTOR_AGE: SignedDuration = SignedDuration::from_mins(20);

#[derive(Args, Debug, PartialEq, Eq)]
pub struct OnionbalanceCheckArgs {
    /// Onion Balance's status socket
    #[arg(long)]
    pub status_socket: PathBuf,
}

/// The arguments that check the Onion Balance of the container.
pub(crate) fn container_args() -> Vec<String> {
    [
        "internal",
        "onionbalance",
        "check",
        "--status-socket",
        ONIONBALANCE_STATUS_SOCKET,
    ]
    .map(str::to_string)
    .to_vec()
}

pub async fn run(args: &OnionbalanceCheckArgs) -> ExitCode {
    let status = read_status(&args.status_socket).await;
    let now = Timestamp::now().to_zoned(TimeZone::UTC).datetime();
    match check(status, now) {
        Ok(message) => {
            tracing::info!(detail =% message, "onionbalance check passed");
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::warn!(error =% error, "onionbalance check failed");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Checks that Onion Balance still receives the descriptors of its `OnionServices`, given what
/// its status socket answered at `now`, in UTC. Before it opens the socket or receives a first
/// descriptor, there is nothing to check.
fn check(status: io::Result<String>, now: DateTime) -> Result<String, String> {
    let status = match status {
        Ok(status) => status,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.kind() == io::ErrorKind::ConnectionRefused =>
        {
            return Ok("Onion Balance has not opened its status socket yet".to_string());
        }
        Err(error) => return Err(format!("could not read Onion Balance's status: {error}")),
    };

    let age = newest_descriptor_age(&status, now)
        .map_err(|error| format!("Onion Balance's status is malformed: {error}"))?;
    match age {
        None => Ok("Onion Balance has not received a descriptor yet".to_string()),
        Some(age) if age > MAX_DESCRIPTOR_AGE => Err(format!(
            "Onion Balance last received a descriptor {}s ago",
            age.as_secs()
        )),
        Some(age) => Ok(format!(
            "Onion Balance received a descriptor {}s ago",
            age.as_secs()
        )),
    }
}

async fn read_status(socket: &Path) -> io::Result<String> {
    timeout(READ_TIMEOUT, get_onionbalance_status(socket)).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cli::{InternalCommands, OnionbalanceCommands, parse_internal},
        kubernetes::pod::layout::TOR_OPERATOR_BINARY,
    };

    const NOW: DateTime = DateTime::constant(2026, 12, 19, 21, 31, 0, 0);

    fn received(at: &str) -> String {
        format!(
            r#"{{"services": [{{"instances": [{{"descriptorReceived": "{at}", "introPointsNum": 3}}]}}]}}"#
        )
    }

    #[test]
    fn check_malformed_status_returns_error() {
        // Act
        let actual = check(Ok("{}".into()), NOW);

        // Assert
        assert!(
            actual
                .unwrap_err()
                .starts_with("Onion Balance's status is malformed: ")
        );
    }

    #[test]
    fn check_missing_socket_returns_not_opened() {
        // Act
        let actual = check(Err(io::ErrorKind::NotFound.into()), NOW);

        // Assert
        assert_eq!(
            actual,
            Ok("Onion Balance has not opened its status socket yet".into())
        );
    }

    #[test]
    fn check_nothing_received_returns_not_received() {
        // Arrange
        let status =
            r#"{"services": [{"instances": [{"onionAddress": "a.onion", "received": null}]}]}"#;

        // Act
        let actual = check(Ok(status.into()), NOW);

        // Assert
        assert_eq!(
            actual,
            Ok("Onion Balance has not received a descriptor yet".into())
        );
    }

    #[test]
    fn check_received_at_the_limit_returns_its_age() {
        // Act
        let actual = check(Ok(received("2026-12-19 21:11:00")), NOW);

        // Assert
        assert_eq!(
            actual,
            Ok("Onion Balance received a descriptor 1200s ago".into())
        );
    }

    #[test]
    fn check_received_too_long_ago_returns_error() {
        // Act
        let actual = check(Ok(received("2026-12-19 21:10:59")), NOW);

        // Assert
        assert_eq!(
            actual,
            Err("Onion Balance last received a descriptor 1201s ago".into())
        );
    }

    #[test]
    fn check_unanswered_socket_returns_error() {
        // Act
        let actual = check(Err(io::ErrorKind::TimedOut.into()), NOW);

        // Assert
        assert!(
            actual
                .unwrap_err()
                .starts_with("could not read Onion Balance's status: ")
        );
    }

    #[test]
    fn container_args_returns_parsed() {
        // Arrange
        let command_line = std::iter::once(TOR_OPERATOR_BINARY.to_string()).chain(container_args());

        // Act
        let InternalCommands::Onionbalance(OnionbalanceCommands::Check(actual)) =
            parse_internal(command_line)
        else {
            panic!("not onionbalance check");
        };

        // Assert
        assert_eq!(
            actual,
            OnionbalanceCheckArgs {
                status_socket: ONIONBALANCE_STATUS_SOCKET.into(),
            }
        );
    }
}
