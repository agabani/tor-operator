use std::{
    io,
    path::PathBuf,
    process::{Command, ExitCode},
};

use clap::Args;

use super::{
    container_setup::{env_var, private_dir_if_missing, substitute_file},
    tor_check::{TorCheckArgs, TorCheckArgsCondition, TorCheckArgsTorControlPort},
    tor_wait,
};
use crate::{
    commands::shutdown_signal::shutdown_signal,
    kubernetes::pod::layout::{
        CONFIG_YAML_KEY, CONFIGS_MOUNT, CONTROL_SOCKET, TMP_ONIONBALANCE_CONFIG,
        TOR_CONTROL_PORT_ENV, TOR_TMP_DIR_ENV,
    },
};

#[derive(Args, Debug, PartialEq, Eq)]
pub struct OnionbalanceRunArgs {
    /// Onion Balance configuration, written to `TOR_TMP_DIR` with its environment variables substituted
    #[arg(long)]
    pub config: PathBuf,

    /// tor's control socket, which Onion Balance controls tor through
    #[arg(long)]
    pub control_socket: PathBuf,

    /// Tor's control port, as HOST:PORT or unix:PATH, waited on until tor has enough directory information
    #[arg(long, env = TOR_CONTROL_PORT_ENV)]
    pub tor_control_port: TorCheckArgsTorControlPort,

    /// Directory Onion Balance writes to
    #[arg(long, env = TOR_TMP_DIR_ENV)]
    pub tor_tmp_dir: PathBuf,
}

/// The `onionbalance` container's arguments.
pub(crate) fn container_args() -> Vec<String> {
    [
        "internal",
        "onionbalance",
        "run",
        "--config",
        &format!("{CONFIGS_MOUNT}/{CONFIG_YAML_KEY}"),
        "--control-socket",
        CONTROL_SOCKET,
    ]
    .map(str::to_string)
    .to_vec()
}

/// Creates Onion Balance's files and waits until tor has enough directory
/// information, then returns the command that starts Onion Balance, or nothing if told to stop.
///
/// # Errors
///
/// Returns an error, naming the path, if a file can't be read, copied or written,
/// or if waiting for tor fails.
pub async fn run(args: &OnionbalanceRunArgs) -> io::Result<Option<Command>> {
    run_until(args, shutdown_signal()).await
}

async fn run_until(
    args: &OnionbalanceRunArgs,
    stop: impl Future<Output = ()>,
) -> io::Result<Option<Command>> {
    let config = prepare(args, env_var).await?;

    let check = TorCheckArgs {
        condition: TorCheckArgsCondition::EnoughDirInfo,
        tor_control_port: args.tor_control_port.clone(),
    };
    let waited = tokio::select! {
        waited = tor_wait::run(&check) => waited,
        () = stop => return Ok(None),
    };
    if waited != ExitCode::SUCCESS {
        return Err(io::Error::other("tor wait failed"));
    }

    let mut command = Command::new("onionbalance");
    command
        .args(["-v", "info", "-c"])
        .arg(config)
        .arg("-s")
        .arg(&args.control_socket);
    Ok(Some(command))
}

async fn prepare(
    args: &OnionbalanceRunArgs,
    lookup: impl Fn(&str) -> Option<String>,
) -> io::Result<PathBuf> {
    let tmp_dir = private_dir_if_missing(&args.tor_tmp_dir).await?;
    let config = tmp_dir.join(TMP_ONIONBALANCE_CONFIG);
    substitute_file(&args.config, &config, lookup).await?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use tokio::time::timeout;

    use super::*;
    use crate::{
        cli::{InternalCommands, OnionbalanceCommands, parse_internal},
        kubernetes::pod::layout::TOR_OPERATOR_BINARY,
        temp_dir::TempDir,
    };

    #[test]
    fn container_args_returns_parsed() {
        // Arrange
        let command_line = std::iter::once(TOR_OPERATOR_BINARY.to_string())
            .chain(container_args())
            .chain([
                "--tor-control-port".to_string(),
                "unix:/run/tor/control/socket".to_string(),
                "--tor-tmp-dir".to_string(),
                "/tmp/tor".to_string(),
            ]);

        // Act
        let InternalCommands::Onionbalance(OnionbalanceCommands::Run(actual)) =
            parse_internal(command_line)
        else {
            panic!("not onionbalance run");
        };

        // Assert
        assert_eq!(
            actual,
            OnionbalanceRunArgs {
                config: "/etc/configs/config.yaml".into(),
                control_socket: "/run/tor/control/socket".into(),
                tor_control_port: TorCheckArgsTorControlPort::Unix(
                    "/run/tor/control/socket".into()
                ),
                tor_tmp_dir: "/tmp/tor".into(),
            }
        );
    }

    #[tokio::test]
    async fn prepare_config_returns_substituted() {
        // Arrange
        let dir = TempDir::new("onionbalance-run-prepare");
        fs::write(
            dir.0.join("config.yaml"),
            "status-socket-location: ${TOR_TMP_DIR}/s",
        )
        .unwrap();
        let tmp_dir = dir.0.join("tmp");
        let args = OnionbalanceRunArgs {
            config: dir.0.join("config.yaml"),
            control_socket: "/run/tor/control/socket".into(),
            tor_control_port: TorCheckArgsTorControlPort::Unix("/run/tor/control/socket".into()),
            tor_tmp_dir: tmp_dir.clone(),
        };
        let lookup = |name: &str| (name == "TOR_TMP_DIR").then(|| "/tmp/tor".to_string());

        // Act
        let actual = prepare(&args, lookup).await.unwrap();

        // Assert
        assert_eq!(
            actual,
            tmp_dir.join("usr/local/etc/onionbalance/config.yaml")
        );
        assert_eq!(
            fs::read_to_string(&actual).unwrap(),
            "status-socket-location: /tmp/tor/s"
        );
    }

    #[tokio::test]
    async fn run_until_told_to_stop_returns_nothing_to_start() {
        // Arrange
        let dir = TempDir::new("onionbalance-run-stop");
        fs::write(dir.0.join("config.yaml"), "").unwrap();
        let args = OnionbalanceRunArgs {
            config: dir.0.join("config.yaml"),
            control_socket: "/run/tor/control/socket".into(),
            tor_control_port: TorCheckArgsTorControlPort::Unix(dir.0.join("socket")),
            tor_tmp_dir: dir.0.join("tmp"),
        };

        // Act
        let actual = timeout(
            Duration::from_secs(5),
            run_until(&args, std::future::ready(())),
        )
        .await
        .expect("to stop instead of waiting for tor");

        // Assert
        assert!(actual.unwrap().is_none());
    }
}
