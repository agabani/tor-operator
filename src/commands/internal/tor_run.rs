use std::{io, path::PathBuf, process::Command};

use clap::Args;

use super::container_setup::{
    copy_file, copy_files, env_var, private_dir, private_dir_if_missing, substitute_file,
};
use crate::{
    kubernetes::pod_layout::{
        CONFIGS_MOUNT, CONTROL_DIR, TMP_DATA_DIR, TMP_HIDDEN_SERVICE_DIR, TMP_TORRC,
        TOR_TMP_DIR_ENV, TORRC_KEY,
    },
    tor::OB_CONFIG_FILE,
};

#[derive(Args, Debug, PartialEq, Eq)]
pub struct TorRunArgs {
    /// Directory tor's control socket and cookie are created in
    #[arg(long)]
    pub control_dir: PathBuf,

    /// Directory of the onion service's key files, copied to tor's `HiddenServiceDir`
    #[arg(long)]
    pub hidden_service: Option<PathBuf>,

    /// `OnionBalance` instance configuration, copied to tor's `HiddenServiceDir`
    #[arg(long, requires = "hidden_service")]
    pub ob_config: Option<PathBuf>,

    /// Directory tor writes to
    #[arg(long, env = TOR_TMP_DIR_ENV)]
    pub tor_tmp_dir: PathBuf,

    /// torrc template, written to `TOR_TMP_DIR` with its environment variables substituted
    #[arg(long)]
    pub torrc: PathBuf,
}

/// The `tor` container's arguments, for the onion service keys and `OnionBalance`
/// instance configuration mounted at these paths, if any.
pub(crate) fn container_args(hidden_service: Option<&str>, ob_config: Option<&str>) -> Vec<String> {
    let mut args = ["internal", "tor", "run", "--control-dir", CONTROL_DIR]
        .map(str::to_string)
        .to_vec();
    if let Some(hidden_service) = hidden_service {
        args.extend(["--hidden-service".to_string(), hidden_service.to_string()]);
    }
    if let Some(ob_config) = ob_config {
        args.extend(["--ob-config".to_string(), ob_config.to_string()]);
    }
    args.extend([
        "--torrc".to_string(),
        format!("{CONFIGS_MOUNT}/{TORRC_KEY}"),
    ]);
    args
}

/// Creates tor's directories and files, then returns the command that starts tor.
///
/// # Errors
///
/// Returns an error, naming the path, if a file can't be read, copied or written.
pub async fn run(args: &TorRunArgs) -> io::Result<Command> {
    let torrc = prepare(args, env_var).await?;
    let mut command = Command::new("tor");
    command.arg("-f").arg(torrc);
    Ok(command)
}

async fn prepare(
    args: &TorRunArgs,
    lookup: impl Fn(&str) -> Option<String>,
) -> io::Result<PathBuf> {
    let tmp_dir = private_dir_if_missing(&args.tor_tmp_dir).await?;

    if let Some(hidden_service) = &args.hidden_service {
        let dir = private_dir(&tmp_dir.join(TMP_HIDDEN_SERVICE_DIR)).await?;
        copy_files(hidden_service, &dir).await?;
        if let Some(ob_config) = &args.ob_config {
            copy_file(ob_config, &dir.join(OB_CONFIG_FILE)).await?;
        }
    }

    let torrc = tmp_dir.join(TMP_TORRC);
    substitute_file(&args.torrc, &torrc, lookup).await?;
    private_dir(&tmp_dir.join(TMP_DATA_DIR)).await?;
    private_dir(&args.control_dir).await?;
    Ok(torrc)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        cli::{InternalCommands, TorCommands, parse_internal},
        commands::internal::container_setup::tests::TempDir,
        kubernetes::pod_layout::TOR_OPERATOR_BINARY,
    };

    fn parse(args: Vec<String>) -> TorRunArgs {
        let command_line = std::iter::once(TOR_OPERATOR_BINARY.to_string())
            .chain(args)
            .chain(["--tor-tmp-dir".to_string(), "/tmp/tor".to_string()]);
        let InternalCommands::Tor(tor) = parse_internal(command_line) else {
            panic!("not a tor command");
        };
        let TorCommands::Run(args) = tor.command else {
            panic!("not tor run");
        };
        args
    }

    #[test]
    fn container_args_hidden_service_and_ob_config_returns_parsed() {
        // Act
        let actual = parse(container_args(
            Some("/etc/secrets"),
            Some("/etc/configs/ob_config"),
        ));

        // Assert
        assert_eq!(
            actual,
            TorRunArgs {
                control_dir: "/run/tor/control".into(),
                hidden_service: Some("/etc/secrets".into()),
                ob_config: Some("/etc/configs/ob_config".into()),
                tor_tmp_dir: "/tmp/tor".into(),
                torrc: "/etc/configs/torrc".into(),
            }
        );
    }

    #[test]
    fn container_args_none_returns_parsed() {
        // Act
        let actual = parse(container_args(None, None));

        // Assert
        assert_eq!(
            actual,
            TorRunArgs {
                control_dir: "/run/tor/control".into(),
                hidden_service: None,
                ob_config: None,
                tor_tmp_dir: "/tmp/tor".into(),
                torrc: "/etc/configs/torrc".into(),
            }
        );
    }

    #[tokio::test]
    async fn prepare_hidden_service_returns_files_in_place() {
        // Arrange
        let dir = TempDir::new("tor-run-prepare-hidden-service");
        fs::create_dir_all(dir.0.join("secrets")).unwrap();
        fs::write(dir.0.join("secrets/hostname"), "a.onion").unwrap();
        fs::write(dir.0.join("ob_config"), "MasterOnionAddress m.onion").unwrap();
        fs::write(
            dir.0.join("torrc"),
            "DataDirectory ${TOR_TMP_DIR}/home/.tor",
        )
        .unwrap();
        let tmp_dir = dir.0.join("tmp");
        let args = TorRunArgs {
            control_dir: dir.0.join("run/control"),
            hidden_service: Some(dir.0.join("secrets")),
            ob_config: Some(dir.0.join("ob_config")),
            tor_tmp_dir: tmp_dir.clone(),
            torrc: dir.0.join("torrc"),
        };
        let lookup = |name: &str| (name == "TOR_TMP_DIR").then(|| "/tmp/tor".to_string());

        // Act
        let actual = prepare(&args, lookup).await.unwrap();

        // Assert
        assert_eq!(actual, tmp_dir.join("usr/local/etc/tor/torrc"));
        assert_eq!(
            fs::read_to_string(&actual).unwrap(),
            "DataDirectory /tmp/tor/home/.tor"
        );
        let hidden_service = tmp_dir.join("var/lib/tor/hidden_service");
        assert_eq!(
            fs::read_to_string(hidden_service.join("hostname")).unwrap(),
            "a.onion"
        );
        assert_eq!(
            fs::read_to_string(hidden_service.join("ob_config")).unwrap(),
            "MasterOnionAddress m.onion"
        );
        assert!(tmp_dir.join("home/.tor").is_dir());
        assert!(dir.0.join("run/control").is_dir());
    }

    #[tokio::test]
    async fn prepare_no_hidden_service_returns_no_hidden_service_dir() {
        // Arrange
        let dir = TempDir::new("tor-run-prepare-no-hidden-service");
        fs::write(dir.0.join("torrc"), "SocksPort 0").unwrap();
        let tmp_dir = dir.0.join("tmp");
        let args = TorRunArgs {
            control_dir: dir.0.join("run/control"),
            hidden_service: None,
            ob_config: None,
            tor_tmp_dir: tmp_dir.clone(),
            torrc: dir.0.join("torrc"),
        };

        // Act
        prepare(&args, |_| None).await.unwrap();

        // Assert
        let actual = tmp_dir.join("var").exists();
        assert!(!actual);
    }

    #[tokio::test]
    async fn run_torrc_returns_tor_command() {
        // Arrange
        let dir = TempDir::new("tor-run-run");
        fs::write(dir.0.join("torrc"), "SocksPort 0").unwrap();
        let args = TorRunArgs {
            control_dir: dir.0.join("run/control"),
            hidden_service: None,
            ob_config: None,
            tor_tmp_dir: dir.0.join("tmp"),
            torrc: dir.0.join("torrc"),
        };

        // Act
        let actual = run(&args).await.unwrap();

        // Assert
        assert_eq!(actual.get_program(), "tor");
        assert_eq!(
            actual.get_args().collect::<Vec<_>>(),
            vec![
                std::ffi::OsStr::new("-f"),
                dir.0
                    .join("tmp")
                    .join("usr/local/etc/tor/torrc")
                    .as_os_str()
            ]
        );
    }
}
