use std::{path::PathBuf, process::ExitCode};

use clap::{Args, ValueEnum};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::tor::{Control, ControlError};

#[derive(Args, Debug)]
pub struct TorCheckArgs {
    /// Condition to check
    #[arg(value_enum)]
    pub condition: TorCheckArgsCondition,

    /// Tor's control port, as HOST:PORT or unix:PATH
    #[arg(long, env)]
    pub tor_control_port: TorCheckArgsTorControlPort,
}

#[derive(ValueEnum, Debug, Clone)]
pub enum TorCheckArgsCondition {
    /// Tor has bootstrapped to 100%
    Bootstrapped,

    /// Tor has enough directory information to build circuits
    EnoughDirInfo,

    /// Tor answers on its control port
    Responsive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorCheckArgsTorControlPort {
    Tcp(String),
    Unix(PathBuf),
}

impl std::str::FromStr for TorCheckArgsTorControlPort {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(path) = s.strip_prefix("unix:") {
            if path.is_empty() {
                return Err("expected a path after unix:".to_string());
            }
            return Ok(Self::Unix(path.into()));
        }

        if s.is_empty() {
            return Err("expected HOST:PORT or unix:PATH".to_string());
        }

        Ok(Self::Tcp(s.to_string()))
    }
}

pub async fn run(args: &TorCheckArgs) -> ExitCode {
    match condition(args).await {
        Ok(message) => {
            tracing::info!(condition =? args.condition, detail =% message, "tor check passed");
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::warn!(condition =? args.condition, error =% error, "tor check failed");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Checks the condition once, returning what Tor reported.
///
/// # Errors
///
/// Returns an error if Tor can't be reached or the condition doesn't hold.
pub async fn condition(args: &TorCheckArgs) -> Result<String, ControlError> {
    match &args.tor_control_port {
        TorCheckArgsTorControlPort::Tcp(address) => {
            control_condition(Control::connect_tcp(address).await?, &args.condition).await
        }
        TorCheckArgsTorControlPort::Unix(path) => {
            control_condition(Control::connect_unix(path).await?, &args.condition).await
        }
    }
}

async fn control_condition<S: AsyncRead + AsyncWrite + Unpin>(
    mut control: Control<S>,
    condition: &TorCheckArgsCondition,
) -> Result<String, ControlError> {
    control.authenticate().await?;

    match condition {
        TorCheckArgsCondition::Bootstrapped => {
            let phase = control.bootstrap_phase().await?;
            if phase.progress < 100 {
                return Err(format!("tor is bootstrapping: {phase}").into());
            }
            Ok(format!("tor has bootstrapped: {phase}"))
        }
        TorCheckArgsCondition::EnoughDirInfo => {
            if !control.enough_dir_info().await? {
                return Err("tor does not have enough directory information"
                    .to_string()
                    .into());
            }
            Ok("tor has enough directory information".to_string())
        }
        TorCheckArgsCondition::Responsive => {
            let version = control.version().await?;
            Ok(format!("tor is responsive: {version}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::TorCheckArgsTorControlPort;

    #[test]
    fn tor_check_args_tor_control_port_empty_returns_error() {
        // Act
        let actual = "".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(Err("expected HOST:PORT or unix:PATH".to_string()), actual);
    }

    #[test]
    fn tor_check_args_tor_control_port_host_port_returns_tcp() {
        // Act
        let actual = "example:1".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(
            Ok(TorCheckArgsTorControlPort::Tcp("example:1".to_string())),
            actual
        );
    }

    #[test]
    fn tor_check_args_tor_control_port_unix_empty_returns_error() {
        // Act
        let actual = "unix:".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(Err("expected a path after unix:".to_string()), actual);
    }

    #[test]
    fn tor_check_args_tor_control_port_unix_path_returns_unix() {
        // Act
        let actual = "unix:/example/control".parse::<TorCheckArgsTorControlPort>();

        // Assert
        assert_eq!(
            Ok(TorCheckArgsTorControlPort::Unix(PathBuf::from(
                "/example/control"
            ))),
            actual
        );
    }
}
