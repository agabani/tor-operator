use std::{path::PathBuf, process::ExitCode};

use clap::{Args, ValueEnum};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{
    kubernetes::pod::layout::TOR_CONTROL_PORT_ENV,
    tor::{Control, ControlError},
};

#[derive(Args, Debug, PartialEq, Eq)]
pub struct TorCheckArgs {
    /// Condition to check
    #[arg(value_enum)]
    pub condition: TorCheckArgsCondition,

    /// Tor's control port, as HOST:PORT or unix:PATH
    #[arg(long, env = TOR_CONTROL_PORT_ENV)]
    pub tor_control_port: TorCheckArgsTorControlPort,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorCheckArgsCondition {
    /// Tor has connected to the Tor network since it started, or is idle until a client needs it
    BootstrappedOrIdle,

    /// Tor has enough directory information and has built a circuit
    CircuitEstablished,

    /// Tor has enough directory information to build circuits, or is still trying to get it
    ConnectedOrConnecting,

    /// Tor answers on its control port
    ControlPortResponsive,

    /// Tor has enough directory information to build circuits
    EnoughDirInfo,
}

impl From<TorCheckArgsCondition> for String {
    fn from(value: TorCheckArgsCondition) -> Self {
        ValueEnum::to_possible_value(&value)
            .expect("no variant is skipped")
            .get_name()
            .into()
    }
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
        TorCheckArgsCondition::BootstrappedOrIdle => {
            if control.bootstrapped().await? {
                return Ok("tor has connected to the Tor network".to_string());
            }
            if control.idle().await? {
                return Ok("tor is idle until a client needs it".to_string());
            }
            Err("tor has not connected to the Tor network yet"
                .to_string()
                .into())
        }
        TorCheckArgsCondition::CircuitEstablished => {
            enough_dir_info(&mut control).await?;
            if !control.circuit_established().await? {
                return Err("tor has not built a circuit".to_string().into());
            }
            Ok("tor has built a circuit".to_string())
        }
        TorCheckArgsCondition::ConnectedOrConnecting => {
            if control.enough_dir_info().await? {
                return Ok("tor has enough directory information".to_string());
            }
            if control.idle().await? {
                return Err("tor is idle without enough directory information"
                    .to_string()
                    .into());
            }
            Ok("tor is trying to get enough directory information".to_string())
        }
        TorCheckArgsCondition::ControlPortResponsive => {
            let version = control.version().await?;
            Ok(format!("tor answers on its control port: {version}"))
        }
        TorCheckArgsCondition::EnoughDirInfo => {
            enough_dir_info(&mut control).await?;
            Ok("tor has enough directory information".to_string())
        }
    }
}

async fn enough_dir_info<S: AsyncRead + AsyncWrite + Unpin>(
    control: &mut Control<S>,
) -> Result<(), ControlError> {
    if !control.enough_dir_info().await? {
        return Err("tor does not have enough directory information"
            .to_string()
            .into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{path::PathBuf, process::ExitCode, time::Duration};

    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream},
        net::TcpListener,
        time::Instant,
    };

    use super::{
        Control, TorCheckArgs, TorCheckArgsCondition, TorCheckArgsTorControlPort, condition,
        control_condition, run,
    };
    use crate::temp_dir::TempDir;

    /// The replies of a tor that accepts a connection without a password.
    pub(crate) const AUTHENTICATED: &str = concat!(
        "250-PROTOCOLINFO 1\r\n",
        "250-AUTH METHODS=NULL\r\n",
        "250-VERSION Tor=\"0.0.0\"\r\n",
        "250 OK\r\n",
        "250 OK\r\n",
    );

    async fn control(reply: &str) -> (Control<DuplexStream>, DuplexStream) {
        let (client, mut server) = tokio::io::duplex(4096);
        server
            .write_all(format!("{AUTHENTICATED}{reply}").as_bytes())
            .await
            .unwrap();
        (
            Control::new(client, Instant::now() + Duration::from_secs(60)),
            server,
        )
    }

    #[tokio::test]
    async fn condition_tcp_unreachable_returns_error() {
        // Arrange
        let address = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();
        let args = TorCheckArgs {
            condition: TorCheckArgsCondition::ControlPortResponsive,
            tor_control_port: TorCheckArgsTorControlPort::Tcp(address.clone()),
        };

        // Act
        let actual = condition(&args).await.unwrap_err().to_string();

        // Assert
        assert!(
            actual.starts_with(&format!(
                "could not connect to tor's control port {address}: "
            )),
            "{actual}"
        );
    }

    #[tokio::test]
    async fn condition_unix_missing_returns_error() {
        // Arrange
        let dir = TempDir::new("tor-check-unix-missing");
        let path = dir.0.join("control.sock");
        let args = TorCheckArgs {
            condition: TorCheckArgsCondition::ControlPortResponsive,
            tor_control_port: TorCheckArgsTorControlPort::Unix(path.clone()),
        };

        // Act
        let actual = condition(&args).await.unwrap_err().to_string();

        // Assert
        assert!(
            actual.starts_with(&format!(
                "could not connect to tor's control socket {}: ",
                path.display()
            )),
            "{actual}"
        );
    }

    #[tokio::test]
    async fn control_condition_bootstrapped_or_idle_bootstrapped_returns_message() {
        // Arrange
        let (control, _server) = control(
            "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=100 TAG=done SUMMARY=\"Done\"\r\n250 OK\r\n",
        )
        .await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::BootstrappedOrIdle).await;

        // Assert
        assert_eq!("tor has connected to the Tor network", actual.unwrap());
    }

    #[tokio::test]
    async fn control_condition_bootstrapped_or_idle_not_bootstrapped_idle_returns_message() {
        // Arrange
        let (control, _server) = control(concat!(
            "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=0 TAG=starting SUMMARY=\"Starting\"\r\n250 OK\r\n",
            "250-dormant=1\r\n250 OK\r\n",
        ))
        .await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::BootstrappedOrIdle).await;

        // Assert
        assert_eq!("tor is idle until a client needs it", actual.unwrap());
    }

    #[tokio::test]
    async fn control_condition_bootstrapped_or_idle_not_bootstrapped_returns_error() {
        // Arrange
        let (control, _server) = control(concat!(
            "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=0 TAG=starting SUMMARY=\"Starting\"\r\n250 OK\r\n",
            "250-dormant=0\r\n250 OK\r\n",
        ))
        .await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::BootstrappedOrIdle).await;

        // Assert
        assert_eq!(
            "tor has not connected to the Tor network yet",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn control_condition_circuit_established_returns_message() {
        // Arrange
        let (control, _server) = control(concat!(
            "250-status/enough-dir-info=1\r\n250 OK\r\n",
            "250-status/circuit-established=1\r\n250 OK\r\n",
        ))
        .await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::CircuitEstablished).await;

        // Assert
        assert_eq!("tor has built a circuit", actual.unwrap());
    }

    #[tokio::test]
    async fn control_condition_circuit_established_without_enough_dir_info_returns_error() {
        // Arrange
        let (control, _server) = control("250-status/enough-dir-info=0\r\n250 OK\r\n").await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::CircuitEstablished).await;

        // Assert
        assert_eq!(
            "tor does not have enough directory information",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn control_condition_circuit_not_established_returns_error() {
        // Arrange
        let (control, _server) = control(concat!(
            "250-status/enough-dir-info=1\r\n250 OK\r\n",
            "250-status/circuit-established=0\r\n250 OK\r\n",
        ))
        .await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::CircuitEstablished).await;

        // Assert
        assert_eq!(
            "tor has not built a circuit",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn control_condition_connected_or_connecting_enough_dir_info_returns_message() {
        // Arrange
        let (control, _server) = control("250-status/enough-dir-info=1\r\n250 OK\r\n").await;

        // Act
        let actual =
            control_condition(control, &TorCheckArgsCondition::ConnectedOrConnecting).await;

        // Assert
        assert_eq!("tor has enough directory information", actual.unwrap());
    }

    #[tokio::test]
    async fn control_condition_connected_or_connecting_not_enough_dir_info_idle_returns_error() {
        // Arrange
        let (control, _server) = control(concat!(
            "250-status/enough-dir-info=0\r\n250 OK\r\n",
            "250-dormant=1\r\n250 OK\r\n",
        ))
        .await;

        // Act
        let actual =
            control_condition(control, &TorCheckArgsCondition::ConnectedOrConnecting).await;

        // Assert
        assert_eq!(
            "tor is idle without enough directory information",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn control_condition_connected_or_connecting_not_enough_dir_info_returns_message() {
        // Arrange
        let (control, _server) = control(concat!(
            "250-status/enough-dir-info=0\r\n250 OK\r\n",
            "250-dormant=0\r\n250 OK\r\n",
        ))
        .await;

        // Act
        let actual =
            control_condition(control, &TorCheckArgsCondition::ConnectedOrConnecting).await;

        // Assert
        assert_eq!(
            "tor is trying to get enough directory information",
            actual.unwrap()
        );
    }

    #[tokio::test]
    async fn control_condition_control_port_responsive_returns_version() {
        // Arrange
        let (control, _server) = control("250-version=0.4.9.18\r\n250 OK\r\n").await;

        // Act
        let actual =
            control_condition(control, &TorCheckArgsCondition::ControlPortResponsive).await;

        // Assert
        assert_eq!("tor answers on its control port: 0.4.9.18", actual.unwrap());
    }

    #[tokio::test]
    async fn control_condition_enough_dir_info_returns_message() {
        // Arrange
        let (control, _server) = control("250-status/enough-dir-info=1\r\n250 OK\r\n").await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::EnoughDirInfo).await;

        // Assert
        assert_eq!("tor has enough directory information", actual.unwrap());
    }

    #[tokio::test]
    async fn control_condition_not_enough_dir_info_returns_error() {
        // Arrange
        let (control, _server) = control("250-status/enough-dir-info=0\r\n250 OK\r\n").await;

        // Act
        let actual = control_condition(control, &TorCheckArgsCondition::EnoughDirInfo).await;

        // Assert
        assert_eq!(
            "tor does not have enough directory information",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn run_control_port_responsive_returns_success() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = TorCheckArgs {
            condition: TorCheckArgsCondition::ControlPortResponsive,
            tor_control_port: TorCheckArgsTorControlPort::Tcp(
                listener.local_addr().unwrap().to_string(),
            ),
        };
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream
                .write_all(format!("{AUTHENTICATED}250-version=0.4.9.18\r\n250 OK\r\n").as_bytes())
                .await
                .unwrap();
            let mut requests = String::new();
            stream.read_to_string(&mut requests).await.unwrap();
        });

        // Act
        let actual = run(&args).await;

        // Assert
        assert_eq!(ExitCode::SUCCESS, actual);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn run_unreachable_returns_failure() {
        // Arrange
        let args = TorCheckArgs {
            condition: TorCheckArgsCondition::ControlPortResponsive,
            tor_control_port: TorCheckArgsTorControlPort::Tcp(
                TcpListener::bind("127.0.0.1:0")
                    .await
                    .unwrap()
                    .local_addr()
                    .unwrap()
                    .to_string(),
            ),
        };

        // Act
        let actual = run(&args).await;

        // Assert
        assert_eq!(ExitCode::FAILURE, actual);
    }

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
