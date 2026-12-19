use std::{
    env, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::Args;

#[derive(Args, Debug, PartialEq, Eq)]
pub struct BinaryCopyArgs {
    /// Path to copy the executable to
    pub path: PathBuf,
}

pub async fn run(args: &BinaryCopyArgs) -> ExitCode {
    let path = args.path.display();

    match copy(&args.path).await {
        Ok(()) => {
            tracing::info!(path =% path, "binary copied");
            println!("copied tor-operator to {path}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(path =% path, error =% error, "binary copy failed");
            eprintln!("could not copy tor-operator to {path}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Copies the running executable to `path`, replacing any file already there.
///
/// # Errors
///
/// Returns an error if the running executable can't be found or read, or `path` can't be
/// written.
pub async fn copy(path: &Path) -> io::Result<()> {
    copy_file(&env::current_exe()?, path).await
}

async fn copy_file(source: &Path, destination: &Path) -> io::Result<()> {
    let mut temporary = destination.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = Path::new(&temporary);

    tokio::fs::copy(source, temporary).await?;
    set_executable(temporary).await?;
    tokio::fs::rename(temporary, destination).await
}

#[cfg(unix)]
async fn set_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).await
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> impl Future<Output = io::Result<()>> {
    std::future::ready(Ok(()))
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    fn directory(name: &str) -> PathBuf {
        let directory =
            env::temp_dir().join(format!("tor-operator-binary-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[tokio::test]
    async fn copy_file_destination_exists_returns_replaced() {
        // Arrange
        let directory = directory("destination-exists");
        let source = directory.join("source");
        let destination = directory.join("destination");
        fs::write(&source, b"new").unwrap();
        fs::write(&destination, b"old").unwrap();

        // Act
        copy_file(&source, &destination).await.unwrap();

        // Assert
        let actual = fs::read(&destination).unwrap();
        assert_eq!(actual, b"new");
        assert!(!directory.join("destination.tmp").exists());
        fs::remove_dir_all(&directory).unwrap();
    }

    #[tokio::test]
    async fn copy_file_destination_missing_returns_copied() {
        // Arrange
        let directory = directory("destination-missing");
        let source = directory.join("source");
        let destination = directory.join("destination");
        fs::write(&source, b"binary").unwrap();

        // Act
        copy_file(&source, &destination).await.unwrap();

        // Assert
        let actual = fs::read(&destination).unwrap();
        assert_eq!(actual, b"binary");
        assert!(!directory.join("destination.tmp").exists());
        fs::remove_dir_all(&directory).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn copy_file_source_not_executable_returns_executable() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange
        let directory = directory("source-not-executable");
        let source = directory.join("source");
        let destination = directory.join("destination");
        fs::write(&source, b"binary").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();

        // Act
        copy_file(&source, &destination).await.unwrap();

        // Assert
        let actual = fs::metadata(&destination).unwrap().permissions().mode() & 0o777;
        assert_eq!(actual, 0o755);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[tokio::test]
    async fn copy_file_source_missing_returns_not_found() {
        // Arrange
        let directory = directory("source-missing");
        let source = directory.join("source");
        let destination = directory.join("destination");

        // Act
        let actual = copy_file(&source, &destination).await.unwrap_err().kind();

        // Assert
        assert_eq!(actual, io::ErrorKind::NotFound);
        assert!(!destination.exists());
        fs::remove_dir_all(&directory).unwrap();
    }

    #[tokio::test]
    async fn run_destination_directory_missing_returns_failure() {
        // Arrange
        let directory = directory("run-destination-directory-missing");
        let args = BinaryCopyArgs {
            path: directory.join("missing").join("tor-operator"),
        };

        // Act
        let actual = run(&args).await;

        // Assert
        assert_eq!(actual, ExitCode::FAILURE);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[tokio::test]
    async fn run_destination_missing_returns_success() {
        // Arrange
        let directory = directory("run-destination-missing");
        let args = BinaryCopyArgs {
            path: directory.join("tor-operator"),
        };

        // Act
        let actual = run(&args).await;

        // Assert
        assert_eq!(actual, ExitCode::SUCCESS);
        assert_eq!(
            fs::metadata(&args.path).unwrap().len(),
            fs::metadata(env::current_exe().unwrap()).unwrap().len()
        );
        fs::remove_dir_all(&directory).unwrap();
    }
}
