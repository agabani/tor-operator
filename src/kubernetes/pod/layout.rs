//! Where things are in the pods the operator creates. The pod builders, the
//! generated configuration and the containers' commands all read these, so
//! they can't disagree.

/// Where the files of the configuration's Secret are mounted.
pub(crate) const CONFIGS_MOUNT: &str = "/etc/configs";

/// Where the `OnionKey`'s Secret is mounted.
pub(crate) const SECRETS_MOUNT: &str = "/etc/secrets";

/// Where the volume shared by tor and the containers that control it is mounted.
pub(crate) const RUN_TOR_MOUNT: &str = "/run/tor";

/// Where the volume shared by Onion Balance and the container that reads its status is mounted.
pub(crate) const RUN_ONIONBALANCE_MOUNT: &str = "/run/onionbalance";

/// Where Onion Balance answers with its status, in [`RUN_ONIONBALANCE_MOUNT`].
pub(crate) const ONIONBALANCE_STATUS_SOCKET: &str = "/run/onionbalance/status";

/// Where the init container copies the operator's binary.
pub(crate) const TOR_OPERATOR_MOUNT: &str = "/opt/tor-operator";

/// The operator's binary, in [`TOR_OPERATOR_MOUNT`].
pub(crate) const TOR_OPERATOR_BINARY: &str = "/opt/tor-operator/tor-operator";

/// tor's control directory, in [`RUN_TOR_MOUNT`].
pub(crate) const CONTROL_DIR: &str = "/run/tor/control";

/// [`CONTROL_SOCKET`], as `TOR_CONTROL_PORT` gives it to the containers that control tor.
pub(crate) const CONTROL_PORT: &str = "unix:/run/tor/control/socket";

/// tor's control socket, in [`CONTROL_DIR`].
pub(crate) const CONTROL_SOCKET: &str = "/run/tor/control/socket";

/// tor's control cookie, in [`CONTROL_DIR`].
pub(crate) const COOKIE_AUTH_FILE: &str = "/run/tor/control/cookie";

/// Where tor serves its metrics, which only containers of its own pod can reach. On loopback, as
/// every connection within a pod is: the pod has `127.0.0.1` whatever the pod network's IP versions,
/// and tor's metrics can't use a Unix socket.
pub(crate) const METRICS_ADDRESS: &str = "127.0.0.1:9035";

/// The configuration Secret's key of the Onion Balance configuration.
pub(crate) const CONFIG_YAML_KEY: &str = "config.yaml";

/// The configuration Secret's key of the `OnionBalance` instance configuration.
pub(crate) const OB_CONFIG_KEY: &str = "ob_config";

/// The configuration Secret's key of the torrc template.
pub(crate) const TORRC_KEY: &str = "torrc";

/// tor's `DataDirectory`, in `TOR_TMP_DIR`.
pub(crate) const TMP_DATA_DIR: &str = "home/.tor";

/// tor's `HiddenServiceDir`, in `TOR_TMP_DIR`.
pub(crate) const TMP_HIDDEN_SERVICE_DIR: &str = "var/lib/tor/hidden_service";

/// The Onion Balance configuration, in `TOR_TMP_DIR`, with its environment variables substituted.
pub(crate) const TMP_ONIONBALANCE_CONFIG: &str = "usr/local/etc/onionbalance/config.yaml";

/// The torrc, in `TOR_TMP_DIR`, with its environment variables substituted.
pub(crate) const TMP_TORRC: &str = "usr/local/etc/tor/torrc";

/// The container that runs Onion Balance, which a Deployment's own container of the same name configures.
pub(crate) const ONIONBALANCE_CONTAINER: &str = "onionbalance";

/// The container that runs tor, which a Deployment's own container of the same name configures.
pub(crate) const TOR_CONTAINER: &str = "tor";

/// The container that sends tor's metrics, which a Deployment's own container of the same name configures.
pub(crate) const TOR_METRICS_CONTAINER: &str = "tor-metrics";

/// The init container that copies the operator's binary into [`TOR_OPERATOR_VOLUME`].
pub(crate) const TOR_OPERATOR_CONTAINER: &str = "tor-operator";

/// The volume of an `OnionService`'s or `TorProxy`'s configuration Secret, at [`CONFIGS_MOUNT`].
pub(crate) const CONFIGS_VOLUME: &str = "etc-configs";

/// The volume in memory that holds the `tor` container's [`TMP_HIDDEN_SERVICE_DIR`], with the
/// onion service's keys, mounted at the directory above it.
pub(crate) const HIDDEN_SERVICE_VOLUME: &str = "var-lib-tor";

/// The volume of an `OnionBalance`'s configuration Secret for Onion Balance, at [`CONFIGS_MOUNT`].
pub(crate) const ONIONBALANCE_CONFIGS_VOLUME: &str = "etc-configs-onionbalance";

/// The volume tor's control socket and cookie are shared through, at [`RUN_TOR_MOUNT`].
pub(crate) const RUN_TOR_VOLUME: &str = "run-tor";

/// The volume Onion Balance's status socket is shared through, at [`RUN_ONIONBALANCE_MOUNT`].
pub(crate) const RUN_ONIONBALANCE_VOLUME: &str = "run-onionbalance";

/// The volume the `onionbalance` container writes to, at its `TOR_TMP_DIR`.
pub(crate) const ONIONBALANCE_TMP_VOLUME: &str = "tmp-onionbalance";

/// The volume of the `OnionKey`'s Secret, at [`SECRETS_MOUNT`].
pub(crate) const SECRETS_VOLUME: &str = "etc-secrets";

/// The volume of an `OnionBalance`'s configuration Secret for tor, at [`CONFIGS_MOUNT`].
pub(crate) const TOR_CONFIGS_VOLUME: &str = "etc-configs-tor";

/// The volume the operator's binary is copied to, at [`TOR_OPERATOR_MOUNT`].
pub(crate) const TOR_OPERATOR_VOLUME: &str = "opt-tor-operator";

/// The volume the `tor` container writes to, at its `TOR_TMP_DIR`.
pub(crate) const TOR_TMP_VOLUME: &str = "tmp-tor";

/// The `sizeLimit` of [`HIDDEN_SERVICE_VOLUME`], which holds a few small files.
pub(crate) const HIDDEN_SERVICE_SIZE_LIMIT: &str = "1Mi";

/// The `sizeLimit` of [`TOR_TMP_VOLUME`]: tor's data directory settles around 10 MB and briefly
/// doubles when tor rewrites its caches.
pub(crate) const TOR_TMP_SIZE_LIMIT: &str = "256Mi";

/// The `sizeLimit` of the other `emptyDir` volumes, which hold the operator's binary or a few
/// small files.
pub(crate) const VOLUME_SIZE_LIMIT: &str = "64Mi";

/// The environment variable that tells a container its pod's name.
pub(crate) const POD_NAME_ENV: &str = "POD_NAME";

/// The environment variable that tells a container where tor's control port is.
pub(crate) const TOR_CONTROL_PORT_ENV: &str = "TOR_CONTROL_PORT";

/// The directory tor and Onion Balance write to, unless a container sets [`TOR_TMP_DIR_ENV`].
pub(crate) const TOR_TMP_DIR: &str = "/tmp/tor";

/// The environment variable that tells a container, and a torrc template, where [`TOR_TMP_DIR`] is.
pub(crate) const TOR_TMP_DIR_ENV: &str = "TOR_TMP_DIR";

/// `path`, in `TOR_TMP_DIR`, for a file whose environment variables are substituted.
pub(crate) fn tmp_path(path: &str) -> String {
    format!("${{{TOR_TMP_DIR_ENV}}}/{path}")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn control_files_in_control_dir_returns_true() {
        // Act
        let actual = [CONTROL_SOCKET, COOKIE_AUTH_FILE]
            .map(|path| Path::new(path).parent() == Some(Path::new(CONTROL_DIR)));

        // Assert
        assert_eq!(actual, [true, true]);
    }

    #[test]
    fn control_port_returns_control_socket() {
        // Act
        let actual = CONTROL_PORT.strip_prefix("unix:");

        // Assert
        assert_eq!(actual, Some(CONTROL_SOCKET));
    }
}
