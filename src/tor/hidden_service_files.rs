/// The file tor reads an onion service's address from, in its `HiddenServiceDir`.
pub(crate) const HOSTNAME_FILE: &str = "hostname";

/// The file tor reads an onion service's public key from, in its `HiddenServiceDir`.
pub(crate) const PUBLIC_KEY_FILE: &str = "hs_ed25519_public_key";

/// The file tor reads an onion service's secret key from, in its `HiddenServiceDir`.
pub(crate) const SECRET_KEY_FILE: &str = "hs_ed25519_secret_key";

/// The file tor reads an `OnionBalance` instance's configuration from, in its `HiddenServiceDir`.
pub(crate) const OB_CONFIG_FILE: &str = "ob_config";

/// Every file tor reads from an onion service's `HiddenServiceDir`, which an `OnionKey`'s Secret holds.
pub(crate) const HIDDEN_SERVICE_FILES: [&str; 3] =
    [HOSTNAME_FILE, PUBLIC_KEY_FILE, SECRET_KEY_FILE];
