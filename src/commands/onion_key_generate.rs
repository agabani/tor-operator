use std::{borrow::Cow, path::PathBuf};

use clap::Args;
use tokio::io::AsyncWriteExt as _;

use crate::tor::{
    ExpandedSecretKey, HiddenServicePublicKey, HiddenServiceSecretKey, Hostname, PublicKey,
};

#[derive(Args, Debug)]
pub struct OnionKeyGenerateArgs {
    /// Output the Onion Keys into a directory
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

/// Writes a new onion key's hostname, public key and secret key to a directory.
///
/// # Errors
///
/// Returns an error if a file can't be written.
pub async fn run(
    args: &OnionKeyGenerateArgs,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let expanded_secret_key = ExpandedSecretKey::generate();
    let public_key = PublicKey::from(&expanded_secret_key);

    let hostname = Hostname::from(&public_key);
    let hidden_service_public_key = HiddenServicePublicKey::from(&public_key);
    let hidden_service_secret_key = HiddenServiceSecretKey::from(&expanded_secret_key);

    let directory = args
        .output
        .as_ref()
        .map_or_else(Default::default, Cow::Borrowed);

    tokio::fs::write(directory.join("hostname"), Vec::<u8>::from(&hostname)).await?;

    tokio::fs::write(
        directory.join("hs_ed25519_public_key"),
        Vec::<u8>::from(&hidden_service_public_key),
    )
    .await?;

    let mut options = tokio::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);

    let mut secret_key = options
        .open(directory.join("hs_ed25519_secret_key"))
        .await?;
    #[cfg(unix)]
    secret_key
        .set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .await?;
    secret_key
        .write_all(&Vec::<u8>::from(&hidden_service_secret_key))
        .await?;
    secret_key.flush().await?;

    Ok(())
}
