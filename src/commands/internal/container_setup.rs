//! What a container does before it hands over to tor or Onion Balance.

use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

use tokio::fs;

use super::envsubst::envsubst;

/// Copies `from` to `to`, following a link and keeping its permissions, which can make `to`
/// read-only: a restarted container finds its earlier copy and replaces it.
pub(crate) async fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Err(error) = fs::remove_file(to).await
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(context(to, &error));
    }

    fs::copy(from, to)
        .await
        .map(|_| ())
        .map_err(|error| context(from, &error))
}

/// Copies the files in `from`, following links and skipping hidden names such
/// as a Secret volume's `..data`, to `to`, keeping their permissions.
pub(crate) async fn copy_files(from: &Path, to: &Path) -> io::Result<()> {
    let mut entries = fs::read_dir(from)
        .await
        .map_err(|error| context(from, &error))?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|error| context(from, &error))?
    {
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }

        let path = entry.path();
        if fs::metadata(&path)
            .await
            .map_err(|error| context(&path, &error))?
            .is_dir()
        {
            return Err(context(
                &path,
                &io::Error::other("is a directory, not a file"),
            ));
        }
        copy_file(&path, &to.join(entry.file_name())).await?;
    }
    Ok(())
}

/// Adds the path to an error, which otherwise only says what went wrong.
fn context(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// An environment variable's value, as `envsubst` reads it.
pub(crate) fn env_var(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

/// Replaces the process with `command`, returning only if that fails, or, where a
/// process can't be replaced, runs it and exits with its exit code.
#[must_use]
pub fn exec(command: &mut Command) -> io::Error {
    #[cfg(unix)]
    let error = {
        use std::os::unix::process::CommandExt as _;
        command.exec()
    };
    #[cfg(not(unix))]
    let error = match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => error,
    };
    context(command.get_program().as_ref(), &error)
}

/// Creates `path`, and the directories above it, readable only by its owner.
pub(crate) async fn private_dir(path: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(path)
        .await
        .map_err(|error| context(path, &error))?;
    #[cfg(unix)]
    {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt as _};
        fs::set_permissions(path, Permissions::from_mode(0o700))
            .await
            .map_err(|error| context(path, &error))?;
    }
    Ok(path.to_path_buf())
}

/// Creates `path`, and the directories above it, readable only by its owner,
/// unless it exists, as `mkdir -p -m 700` does.
pub(crate) async fn private_dir_if_missing(path: &Path) -> io::Result<PathBuf> {
    if fs::metadata(path)
        .await
        .is_ok_and(|metadata| metadata.is_dir())
    {
        return Ok(path.to_path_buf());
    }
    private_dir(path).await
}

/// Writes `from` to `to`, with its environment variables substituted, creating
/// the directories above `to`.
pub(crate) async fn substitute_file(
    from: &Path,
    to: &Path,
    lookup: impl Fn(&str) -> Option<String>,
) -> io::Result<()> {
    let template = fs::read_to_string(from)
        .await
        .map_err(|error| context(from, &error))?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(|error| context(parent, &error))?;
    }
    fs::write(to, envsubst(&template, lookup))
        .await
        .map_err(|error| context(to, &error))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    /// A new, empty directory for one test, removed when dropped.
    pub(crate) struct TempDir(pub(crate) PathBuf);

    impl TempDir {
        pub(crate) fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("tor-operator-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn copy_file_read_only_destination_returns_replaced() {
        // Arrange
        let dir = TempDir::new("copy-file-read-only-destination");
        let (from, to) = (dir.0.join("from"), dir.0.join("to"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        let mut permissions = fs::metadata(&to).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&to, permissions).unwrap();

        // Act
        copy_file(&from, &to).await.unwrap();

        // Assert
        let actual = fs::read_to_string(&to).unwrap();
        assert_eq!(actual, "new");
    }

    #[tokio::test]
    async fn copy_files_directory_returns_error() {
        // Arrange
        let dir = TempDir::new("copy-files-directory");
        fs::create_dir_all(dir.0.join("from/nested")).unwrap();
        fs::create_dir_all(dir.0.join("to")).unwrap();

        // Act
        let actual = copy_files(&dir.0.join("from"), &dir.0.join("to")).await;

        // Assert
        assert!(actual.unwrap_err().to_string().contains("nested"));
    }

    #[tokio::test]
    async fn copy_files_hidden_returns_skipped() {
        // Arrange
        let dir = TempDir::new("copy-files-hidden");
        fs::create_dir_all(dir.0.join("from/..data")).unwrap();
        fs::write(dir.0.join("from/hostname"), "a.onion").unwrap();
        fs::write(dir.0.join("from/.hidden"), "x").unwrap();
        fs::create_dir_all(dir.0.join("to")).unwrap();

        // Act
        copy_files(&dir.0.join("from"), &dir.0.join("to"))
            .await
            .unwrap();

        // Assert
        let actual = fs::read_dir(dir.0.join("to"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(actual, vec!["hostname"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn copy_files_symlink_returns_target_contents_and_mode() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        // Arrange
        let dir = TempDir::new("copy-files-symlink");
        fs::create_dir_all(dir.0.join("from/..2026")).unwrap();
        fs::write(dir.0.join("from/..2026/hostname"), "a.onion").unwrap();
        fs::set_permissions(
            dir.0.join("from/..2026/hostname"),
            fs::Permissions::from_mode(0o400),
        )
        .unwrap();
        symlink("..2026", dir.0.join("from/..data")).unwrap();
        symlink("..data/hostname", dir.0.join("from/hostname")).unwrap();
        fs::create_dir_all(dir.0.join("to")).unwrap();

        // Act
        copy_files(&dir.0.join("from"), &dir.0.join("to"))
            .await
            .unwrap();

        // Assert
        let target = dir.0.join("to/hostname");
        let actual = (
            fs::read_to_string(&target).unwrap(),
            fs::symlink_metadata(&target).unwrap().is_file(),
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        );
        assert_eq!(actual, ("a.onion".to_string(), true, 0o400));
    }

    #[test]
    fn exec_missing_program_returns_error_naming_it() {
        // Act
        let actual = exec(&mut Command::new("tor-operator-missing-program"));

        // Assert
        assert!(
            actual
                .to_string()
                .starts_with("tor-operator-missing-program: "),
            "{actual}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn private_dir_existing_returns_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange
        let dir = TempDir::new("private-dir-existing");
        let path = dir.0.join("a/b");
        fs::create_dir_all(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();

        // Act
        private_dir(&path).await.unwrap();

        // Assert
        let actual = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(actual, 0o700);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn private_dir_if_missing_existing_returns_unchanged() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange
        let dir = TempDir::new("private-dir-if-missing-existing");
        let path = dir.0.join("a");
        fs::create_dir_all(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o777)).unwrap();

        // Act
        private_dir_if_missing(&path).await.unwrap();

        // Assert
        let actual = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(actual, 0o777);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn private_dir_if_missing_missing_returns_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange
        let dir = TempDir::new("private-dir-if-missing-missing");
        let path = dir.0.join("a/b");

        // Act
        private_dir_if_missing(&path).await.unwrap();

        // Assert
        let actual = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(actual, 0o700);
    }

    #[tokio::test]
    async fn substitute_file_missing_returns_error_with_path() {
        // Arrange
        let dir = TempDir::new("substitute-file-missing");

        // Act
        let actual =
            substitute_file(&dir.0.join("torrc"), &dir.0.join("out/torrc"), |_| None).await;

        // Assert
        assert!(actual.unwrap_err().to_string().contains("torrc"));
    }

    #[tokio::test]
    async fn substitute_file_template_returns_substituted() {
        // Arrange
        let dir = TempDir::new("substitute-file-template");
        fs::write(
            dir.0.join("torrc"),
            "DataDirectory ${TOR_TMP_DIR}/home/.tor",
        )
        .unwrap();

        // Act
        substitute_file(&dir.0.join("torrc"), &dir.0.join("out/torrc"), |name| {
            (name == "TOR_TMP_DIR").then(|| "/tmp/tor".to_string())
        })
        .await
        .unwrap();

        // Assert
        let actual = fs::read_to_string(dir.0.join("out/torrc")).unwrap();
        assert_eq!(actual, "DataDirectory /tmp/tor/home/.tor");
    }
}
