mod config_yaml;
mod control;
mod expanded_secret_key;
mod hidden_service_files;
mod hidden_service_public_key;
mod hidden_service_secret_key;
mod hostname;
mod key_file;
mod key_id;
mod metrics;
mod ob_config;
mod onionbalance_status;
mod public_key;
mod torrc;

pub(crate) use config_yaml::{ConfigYaml, ConfigYamlService, ConfigYamlServiceInstance};
pub(crate) use control::{Control, ControlError};
pub(crate) use expanded_secret_key::ExpandedSecretKey;
pub(crate) use hidden_service_files::{
    HIDDEN_SERVICE_FILES, HOSTNAME_FILE, OB_CONFIG_FILE, PUBLIC_KEY_FILE, SECRET_KEY_FILE,
};
pub(crate) use hidden_service_public_key::HiddenServicePublicKey;
pub(crate) use hidden_service_secret_key::HiddenServiceSecretKey;
pub(crate) use hostname::{Hostname, contains_onion_address};
pub(crate) use key_id::KeyId;
pub(crate) use metrics::{Metric, MetricKind, parse_metrics};
pub(crate) use ob_config::OBConfig;
pub(crate) use onionbalance_status::{
    get_onionbalance_status, newest_descriptor_age, parse_onionbalance_status,
};
pub(crate) use public_key::PublicKey;
pub(crate) use torrc::{Torrc, TorrcTemplateError};

#[derive(Debug)]
pub enum Error {
    ParseError(String),
    SignatureError(ed25519_dalek::SignatureError),
}

impl std::error::Error for Error {}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ParseError(e) => write!(f, "parse error: {e}"),
            Self::SignatureError(e) => write!(f, "signature error: {e}"),
        }
    }
}

type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads a file that tor generated.
    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("./tests/fixtures/hidden_service/{name}")).unwrap()
    }

    fn secret_key() -> ExpandedSecretKey {
        let secret_key = HiddenServiceSecretKey::try_from(&fixture(SECRET_KEY_FILE)).unwrap();
        ExpandedSecretKey::from(&secret_key)
    }

    #[test]
    fn expanded_secret_key_generate_returns_a_new_key_each_time() {
        // Act
        let actual = [ExpandedSecretKey::generate(), ExpandedSecretKey::generate()];

        // Assert
        assert_ne!(actual[0].to_bytes(), actual[1].to_bytes());
    }

    #[test]
    fn hostname_from_public_key_returns_the_one_tor_generated() {
        // Arrange
        let public_key = PublicKey::from(&secret_key());

        // Act
        let actual = Hostname::from(&public_key);

        // Assert
        assert_eq!(actual, Hostname::try_from(&fixture(HOSTNAME_FILE)).unwrap());
    }

    #[test]
    fn key_id_from_another_key_returns_another_id() {
        // Act
        let actual = KeyId::from(&ExpandedSecretKey::generate());

        // Assert
        assert_ne!(actual, KeyId::from(&secret_key()));
    }

    /// A new value rolls every pod that has an onion address, so it mustn't change by accident.
    #[test]
    fn key_id_from_secret_key_returns_the_same_id_as_before() {
        // Act
        let actual = KeyId::from(&secret_key());

        // Assert
        assert_eq!(
            serde_json::to_value(&actual).unwrap(),
            "7aaa16b03bb685312cddfb528855e87f73cc759e22f6dde4f88e41850ecd8683"
        );
    }

    #[test]
    fn public_key_from_its_file_returns_the_same_file() {
        // Arrange
        let file = fixture(PUBLIC_KEY_FILE);
        let public_key = HiddenServicePublicKey::try_from(&file).unwrap();

        // Act
        let actual = PublicKey::try_from(&public_key).unwrap();

        // Assert
        assert_eq!(Vec::from(&HiddenServicePublicKey::from(&actual)), file);
    }

    #[test]
    fn public_key_from_secret_key_returns_the_one_tor_generated() {
        // Act
        let actual = PublicKey::from(&secret_key());

        // Assert
        assert_eq!(
            Vec::from(&HiddenServicePublicKey::from(&actual)),
            fixture(PUBLIC_KEY_FILE)
        );
    }

    #[test]
    fn secret_key_from_its_file_returns_the_same_file() {
        // Act
        let actual = secret_key();

        // Assert
        assert_eq!(
            Vec::from(&HiddenServiceSecretKey::from(&actual)),
            fixture(SECRET_KEY_FILE)
        );
    }
}
