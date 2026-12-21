use std::collections::BTreeMap;

use hmac::{Hmac, KeyInit as _, Mac as _};
use k8s_openapi::ByteString;
use sha2::{Digest as _, Sha256};

use super::constants::TOR_AGABANI_CO_UK;
use crate::{hex::hex, tor::KeyId};

/// A hash of what pods read when they start, which goes in their template's annotations, so that
/// a change to it restarts them.
///
/// For pods with an onion service's key, it is keyed with the key's [`KeyId`], so that someone
/// who sees the pod can't check it against the configuration of a guessed onion address.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ConfigHash(String);

impl ConfigHash {
    pub(crate) fn new(data: Option<&BTreeMap<String, ByteString>>, key_id: Option<&KeyId>) -> Self {
        let message = framed(data.into_iter().flatten());
        Self(match key_id {
            Some(key_id) => {
                let mut mac = Hmac::<Sha256>::new_from_slice(key_id.as_bytes())
                    .expect("HMAC accepts keys of any length");
                mac.update(&message);
                format!("hmac-sha256:{}", hex(&mac.finalize().into_bytes()))
            }
            None => format!("sha256:{}", hex(&Sha256::digest(&message))),
        })
    }

    /// `extra`, with the hash in place of any annotation of the same key.
    pub(crate) fn annotations(
        &self,
        extra: Option<&BTreeMap<String, String>>,
    ) -> BTreeMap<String, String> {
        let mut annotations = extra.cloned().unwrap_or_default();
        annotations.insert(format!("{TOR_AGABANI_CO_UK}/config-hash"), self.0.clone());
        annotations
    }
}

/// Each name and value, after its length, so that no two different sets of files give the same
/// bytes.
fn framed<'a>(files: impl Iterator<Item = (&'a String, &'a ByteString)>) -> Vec<u8> {
    let mut message = Vec::new();
    for (name, value) in files {
        for part in [name.as_bytes(), value.0.as_slice()] {
            message.extend_from_slice(&(part.len() as u64).to_be_bytes());
            message.extend_from_slice(part);
        }
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tor::ExpandedSecretKey;

    fn data(files: &[(&str, &str)]) -> BTreeMap<String, ByteString> {
        files
            .iter()
            .map(|(name, value)| ((*name).into(), ByteString(value.as_bytes().to_vec())))
            .collect()
    }

    #[test]
    fn annotations_same_key_returns_hash() {
        // Arrange
        let hash = ConfigHash::new(None, None);
        let extra = BTreeMap::from([
            ("team".into(), "shop".into()),
            ("tor.agabani.co.uk/config-hash".into(), "user".into()),
        ]);

        // Act
        let actual = hash.annotations(Some(&extra));

        // Assert
        assert_eq!(
            actual,
            BTreeMap::from([
                ("team".into(), "shop".into()),
                ("tor.agabani.co.uk/config-hash".into(), hash.0),
            ])
        );
    }

    #[test]
    fn new_another_key_id_returns_another_hash() {
        // Arrange
        let data = data(&[("torrc", "SocksPort 0")]);
        let key_id = KeyId::from(&ExpandedSecretKey::generate());

        // Act
        let actual = ConfigHash::new(Some(&data), Some(&key_id));

        // Assert
        let other = KeyId::from(&ExpandedSecretKey::generate());
        assert_ne!(actual, ConfigHash::new(Some(&data), Some(&other)));
    }

    #[test]
    fn new_bytes_moved_between_files_returns_another_hash() {
        // Act
        let actual = ConfigHash::new(Some(&data(&[("a", "bc"), ("d", "")])), None);

        // Assert
        assert_ne!(
            actual,
            ConfigHash::new(Some(&data(&[("a", "b"), ("cd", "")])), None)
        );
    }

    #[test]
    fn new_key_id_returns_hmac() {
        // Arrange
        let key_id = KeyId::from(&ExpandedSecretKey::generate());

        // Act
        let actual = ConfigHash::new(Some(&data(&[("torrc", "SocksPort 0")])), Some(&key_id));

        // Assert
        assert!(actual.0.starts_with("hmac-sha256:"), "{actual:?}");
        assert_ne!(
            actual,
            ConfigHash::new(Some(&data(&[("torrc", "SocksPort 0")])), None)
        );
    }

    #[test]
    fn new_no_key_id_returns_sha_256_of_the_framed_files() {
        // Act
        let actual = ConfigHash::new(Some(&data(&[("a", "b")])), None);

        // Assert
        let framed = [&1_u64.to_be_bytes()[..], b"a", &1_u64.to_be_bytes(), b"b"].concat();
        assert_eq!(
            actual,
            ConfigHash(format!("sha256:{}", hex(&Sha256::digest(&framed))))
        );
    }
}
