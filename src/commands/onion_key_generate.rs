use std::path::PathBuf;

use clap::Args;
use tokio::io::AsyncWriteExt as _;

use crate::tor::{
    ExpandedSecretKey, HOSTNAME_FILE, HiddenServicePublicKey, HiddenServiceSecretKey, Hostname,
    PUBLIC_KEY_FILE, PublicKey, SECRET_KEY_FILE,
};

#[derive(Args, Debug)]
pub struct OnionKeyGenerateArgs {
    /// Directory to write the onion key's files to. Existing files are never overwritten
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

/// Writes a new onion key's hostname, public key and secret key to a directory.
///
/// # Errors
///
/// Returns an error, without writing anything, if one of the files exists: replacing a key loses
/// its address for good. Also returns an error if a file can't be written.
pub async fn run(
    args: &OnionKeyGenerateArgs,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let expanded_secret_key = ExpandedSecretKey::generate();
    let public_key = PublicKey::from(&expanded_secret_key);

    let hostname = Hostname::from(&public_key);
    let hidden_service_public_key = HiddenServicePublicKey::from(&public_key);
    let hidden_service_secret_key = HiddenServiceSecretKey::from(&expanded_secret_key);

    let directory = args.output.clone().unwrap_or_default();
    let files = [
        (HOSTNAME_FILE, Vec::<u8>::from(&hostname)),
        (PUBLIC_KEY_FILE, Vec::<u8>::from(&hidden_service_public_key)),
        (SECRET_KEY_FILE, Vec::<u8>::from(&hidden_service_secret_key)),
    ];

    for (name, _) in &files {
        let path = directory.join(name);
        if tokio::fs::try_exists(&path).await? {
            return Err(format!(
                "{} already exists, and replacing a key loses its address: delete the key's files first, or use another directory",
                path.display()
            )
            .into());
        }
    }

    for (name, contents) in files {
        let mut options = tokio::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        if name == SECRET_KEY_FILE {
            options.mode(0o600);
        }

        let mut file = options.open(directory.join(name)).await?;
        file.write_all(&contents).await?;
        file.flush().await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::commands::internal::container_setup::tests::TempDir;

    #[tokio::test]
    async fn run_empty_directory_returns_files_of_one_key() {
        // Arrange
        let dir = TempDir::new("onion-key-generate-empty");
        let args = OnionKeyGenerateArgs {
            output: Some(dir.0.clone()),
        };

        // Act
        run(&args).await.unwrap();

        // Assert
        let read = |name: &str| fs::read(dir.0.join(name)).unwrap();
        let secret_key = HiddenServiceSecretKey::try_from(&read(SECRET_KEY_FILE)).unwrap();
        let public_key = PublicKey::from(&ExpandedSecretKey::try_from(&secret_key).unwrap());
        let actual = (read(PUBLIC_KEY_FILE), read(HOSTNAME_FILE));
        assert_eq!(
            actual,
            (
                Vec::from(&HiddenServicePublicKey::from(&public_key)),
                Vec::from(&Hostname::from(&public_key)),
            )
        );
    }

    #[tokio::test]
    async fn run_existing_secret_key_returns_error_without_writing() {
        // Arrange
        let dir = TempDir::new("onion-key-generate-existing");
        fs::write(dir.0.join(SECRET_KEY_FILE), "old").unwrap();
        let args = OnionKeyGenerateArgs {
            output: Some(dir.0.clone()),
        };

        // Act
        let error = run(&args).await.unwrap_err().to_string();

        // Assert
        let actual = (
            error.contains("hs_ed25519_secret_key already exists"),
            fs::read_to_string(dir.0.join(SECRET_KEY_FILE)).unwrap(),
            fs::read_dir(&dir.0).unwrap().count(),
        );
        assert_eq!(actual, (true, "old".to_string(), 1));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_secret_key_returns_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange
        let dir = TempDir::new("onion-key-generate-mode");
        let args = OnionKeyGenerateArgs {
            output: Some(dir.0.clone()),
        };

        // Act
        run(&args).await.unwrap();

        // Assert
        let metadata = fs::metadata(dir.0.join(SECRET_KEY_FILE)).unwrap();
        let actual = metadata.permissions().mode() & 0o777;
        assert_eq!(actual, 0o600);
    }
}
