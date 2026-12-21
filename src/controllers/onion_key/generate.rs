use std::collections::BTreeMap;

use k8s_openapi::{ByteString, api::core::v1::Secret};
use kube::{ResourceExt, core::ObjectMeta};

use super::{crd::OnionKey, error::SecretError};
use crate::{
    kubernetes::{Labels, Subset},
    tor::{
        ExpandedSecretKey, HOSTNAME_FILE, HiddenServicePublicKey, HiddenServiceSecretKey, Hostname,
        KeyId, PUBLIC_KEY_FILE, PublicKey, SECRET_KEY_FILE,
    },
};

/// What the `OnionKey`'s status says about its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) hostname: Hostname,
    pub(super) id: KeyId,
}

/// A change to make to the `OnionKey`'s Secret.
pub(super) enum SecretChange {
    /// A new random key was generated because of the problem, so the onion
    /// address is new.
    Generated(Secret, SecretError),
    /// The Secret is rewritten without changing the key.
    Updated(Secret),
}

/// The `OnionKey`'s key, and the change its Secret needs, if any.
///
/// The secret key decides everything: the public key and the hostname follow from it.
pub(super) fn generate_secret(
    object: &OnionKey,
    secret: Option<&Secret>,
    labels: &Labels,
) -> Result<(Key, Option<SecretChange>), SecretError> {
    let stored = secret
        .ok_or(SecretError::NotFound)
        .and_then(|secret| Ok((secret, stored_secret_key(secret)?)));

    let (secret, secret_key) = match stored {
        Ok(stored) => stored,
        Err(cause) if object.auto_generate() => {
            let (key, desired) = desired_secret(object, labels, &ExpandedSecretKey::generate());
            return Ok((key, Some(SecretChange::Generated(desired, cause))));
        }
        Err(error) => return Err(error),
    };

    let stored_hostname = stored_hostname(secret, &secret_key);

    if !object.auto_generate() {
        let key = Key {
            hostname: stored_hostname?,
            id: KeyId::from(&secret_key),
        };
        return Ok((key, None));
    }

    let (key, desired) = desired_secret(object, labels, &secret_key);

    if stored_hostname.is_ok()
        && desired.annotations().is_subset(secret.annotations())
        && desired.labels().is_subset(secret.labels())
    {
        return Ok((key, None));
    }

    Ok((key, Some(SecretChange::Updated(desired))))
}

/// The Secret for a secret key, and the key it holds.
fn desired_secret(
    object: &OnionKey,
    labels: &Labels,
    secret_key: &ExpandedSecretKey,
) -> (Key, Secret) {
    let public_key = PublicKey::from(secret_key);
    let hostname = Hostname::from(&public_key);

    let secret = Secret {
        metadata: ObjectMeta {
            name: Some(object.secret_name().into()),
            annotations: object.secret_annotations().cloned(),
            labels: Some(labels.merged_with(object.secret_labels())),
            ..Default::default()
        },
        data: Some(BTreeMap::from([
            (HOSTNAME_FILE.into(), ByteString(Vec::from(&hostname))),
            (
                PUBLIC_KEY_FILE.into(),
                ByteString(Vec::from(&HiddenServicePublicKey::from(&public_key))),
            ),
            (
                SECRET_KEY_FILE.into(),
                ByteString(Vec::from(&HiddenServiceSecretKey::from(secret_key))),
            ),
        ])),
        ..Default::default()
    };

    let key = Key {
        hostname,
        id: KeyId::from(secret_key),
    };
    (key, secret)
}

fn stored_file<'a>(secret: &'a Secret, name: &str) -> Option<&'a Vec<u8>> {
    secret.data.as_ref()?.get(name).map(|file| &file.0)
}

/// The hostname in the Secret, if it and the public key both belong to the secret key.
fn stored_hostname(
    secret: &Secret,
    secret_key: &ExpandedSecretKey,
) -> Result<Hostname, SecretError> {
    let public_key = stored_file(secret, PUBLIC_KEY_FILE).ok_or(SecretError::PublicKeyMissing)?;
    let public_key =
        HiddenServicePublicKey::try_from(public_key).map_err(SecretError::PublicKeyMalformed)?;
    let public_key = PublicKey::try_from(&public_key).map_err(SecretError::PublicKeyMalformed)?;
    if public_key != PublicKey::from(secret_key) {
        return Err(SecretError::PublicKeyMismatch);
    }

    let hostname = stored_file(secret, HOSTNAME_FILE).ok_or(SecretError::HostnameMissing)?;
    let hostname = Hostname::try_from(hostname).map_err(SecretError::HostnameMalformed)?;
    if hostname != Hostname::from(&public_key) {
        return Err(SecretError::HostnameMismatch);
    }

    Ok(hostname)
}

fn stored_secret_key(secret: &Secret) -> Result<ExpandedSecretKey, SecretError> {
    let secret_key = stored_file(secret, SECRET_KEY_FILE).ok_or(SecretError::SecretKeyMissing)?;
    HiddenServiceSecretKey::try_from(secret_key)
        .map(|secret_key| ExpandedSecretKey::from(&secret_key))
        .map_err(SecretError::SecretKeyMalformed)
}

/// The Secret the operator generates for `object`, for checking what other kinds mount from it.
#[cfg(test)]
pub(crate) fn generated_secret(object: &OnionKey) -> Secret {
    let mut object = object.clone();
    object.spec.auto_generate = true;
    match generate_secret(&object, None, &Labels::default()) {
        Ok((_, Some(SecretChange::Generated(secret, _)))) => secret,
        _ => panic!("a new OnionKey generates a Secret"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        controllers::onion_key::{OnionKeySpec, OnionKeySpecSecret},
        kubernetes::Object,
    };

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("./tests/fixtures/hidden_service/{name}")).unwrap()
    }

    fn fixture_hostname() -> String {
        String::from_utf8(fixture("hostname"))
            .unwrap()
            .trim()
            .into()
    }

    fn onion_key(auto_generate: bool) -> OnionKey {
        OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                uid: Some("4b1f5ed4-1c0b-4c32-9d3e-2a0f6f1c7e11".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        }
    }

    fn other_hostname() -> Vec<u8> {
        Hostname::from(&PublicKey::from(&ExpandedSecretKey::generate()))
            .to_string()
            .into_bytes()
    }

    fn other_public_key() -> Vec<u8> {
        Vec::from(&HiddenServicePublicKey::from(&PublicKey::from(
            &ExpandedSecretKey::generate(),
        )))
    }

    fn run(
        object: &OnionKey,
        secret: Option<&Secret>,
    ) -> Result<(Key, Option<SecretChange>), SecretError> {
        generate_secret(object, secret, &object.try_labels().unwrap())
    }

    fn secret(entries: &[(&str, Vec<u8>)]) -> Secret {
        Secret {
            data: Some(
                entries
                    .iter()
                    .map(|(key, value)| ((*key).into(), ByteString(value.clone())))
                    .collect(),
            ),
            ..Default::default()
        }
    }

    fn secret_data(secret: &Secret, key: &str) -> Vec<u8> {
        secret.data.as_ref().unwrap()[key].0.clone()
    }

    fn written_secret(object: &OnionKey) -> Secret {
        Secret {
            metadata: ObjectMeta {
                labels: Some(object.try_labels().unwrap().into()),
                ..Default::default()
            },
            ..valid_secret()
        }
    }

    fn valid_secret() -> Secret {
        secret(&[
            ("hostname", fixture("hostname")),
            ("hs_ed25519_public_key", fixture("hs_ed25519_public_key")),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ])
    }

    #[test]
    fn generate_secret_auto_generate_changed_secret_annotations_returns_them_rewritten() {
        // Arrange
        let mut object = onion_key(true);
        let secret = written_secret(&object);
        object.spec.secret.annotations = Some(BTreeMap::from([("team".into(), "shop".into())]));

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((_, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten");
        };
        assert_eq!(secret.annotations()["team"], "shop");
    }

    #[test]
    fn generate_secret_auto_generate_changed_secret_labels_returns_the_same_key_rewritten() {
        // Arrange
        let mut object = onion_key(true);
        let secret = written_secret(&object);
        object.spec.secret.labels = Some(BTreeMap::from([("team".into(), "shop".into())]));

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((key, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten with the same key");
        };
        assert_eq!(key.hostname.to_string(), fixture_hostname());
        assert_eq!(secret.labels()["team"], "shop");
        assert_eq!(
            secret_data(&secret, "hs_ed25519_secret_key"),
            fixture("hs_ed25519_secret_key")
        );
    }

    #[test]
    fn generate_secret_auto_generate_malformed_secret_key_returns_a_new_key() {
        // Arrange
        let object = onion_key(true);
        let secret = secret(&[
            ("hostname", fixture("hostname")),
            ("hs_ed25519_public_key", fixture("hs_ed25519_public_key")),
            ("hs_ed25519_secret_key", b"not a key".to_vec()),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((key, Some(SecretChange::Generated(secret, SecretError::SecretKeyMalformed(_))))) =
            actual
        else {
            panic!("expected a new key for the malformed secret key");
        };
        assert_ne!(key.hostname.to_string(), fixture_hostname());
        assert_eq!(
            secret_data(&secret, "hostname"),
            key.hostname.to_string().into_bytes()
        );
    }

    #[test]
    fn generate_secret_auto_generate_missing_public_key_returns_the_same_key_rewritten() {
        // Arrange
        let object = onion_key(true);
        let mut secret = written_secret(&object);
        secret
            .data
            .as_mut()
            .unwrap()
            .remove("hs_ed25519_public_key");

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((key, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten with the same key");
        };
        assert_eq!(key.hostname.to_string(), fixture_hostname());
        assert_eq!(
            secret_data(&secret, "hs_ed25519_public_key"),
            fixture("hs_ed25519_public_key")
        );
    }

    #[test]
    fn generate_secret_auto_generate_valid_secret_returns_its_hostname_unchanged() {
        // Arrange
        let object = onion_key(true);

        // Act
        let actual = run(&object, Some(&written_secret(&object)));

        // Assert
        let Ok((key, None)) = actual else {
            panic!("expected the Secret left unchanged");
        };
        assert_eq!(key.hostname.to_string(), fixture_hostname());
    }

    #[test]
    fn generate_secret_auto_generate_without_secret_returns_a_new_key() {
        // Arrange
        let object = onion_key(true);

        // Act
        let actual = run(&object, None);

        // Assert
        let Ok((key, Some(SecretChange::Generated(secret, SecretError::NotFound)))) = actual else {
            panic!("expected a new key for the missing Secret");
        };
        assert_eq!(secret.metadata.name.as_deref(), Some("web-key"));
        assert_eq!(
            secret_data(&secret, "hostname"),
            key.hostname.to_string().into_bytes()
        );
    }

    #[test]
    fn generate_secret_auto_generate_without_secret_returns_the_id_of_the_new_key() {
        // Arrange
        let object = onion_key(true);

        // Act
        let actual = run(&object, None);

        // Assert
        let Ok((key, Some(SecretChange::Generated(secret, SecretError::NotFound)))) = actual else {
            panic!("expected a new key");
        };
        let secret_key =
            HiddenServiceSecretKey::try_from(&secret_data(&secret, "hs_ed25519_secret_key"))
                .unwrap();
        assert_eq!(key.id, KeyId::from(&ExpandedSecretKey::from(&secret_key)));
    }

    #[test]
    fn generate_secret_auto_generate_wrong_hostname_returns_the_same_key_rewritten() {
        // Arrange
        let object = onion_key(true);
        let mut secret = written_secret(&object);
        let hostname = ByteString(other_hostname());
        secret
            .data
            .as_mut()
            .unwrap()
            .insert("hostname".into(), hostname);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((key, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten with the same key");
        };
        assert_eq!(key.hostname.to_string(), fixture_hostname());
        assert_eq!(
            secret_data(&secret, "hs_ed25519_secret_key"),
            fixture("hs_ed25519_secret_key")
        );
    }

    #[test]
    fn generate_secret_malformed_hostname_returns_hostname_malformed() {
        // Arrange
        let object = onion_key(false);
        let secret = secret(&[
            ("hostname", b"example.onion".to_vec()),
            ("hs_ed25519_public_key", fixture("hs_ed25519_public_key")),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Err(SecretError::HostnameMalformed(_)) = actual else {
            panic!("expected HostnameMalformed");
        };
    }

    #[test]
    fn generate_secret_malformed_public_key_returns_public_key_malformed() {
        // Arrange
        let object = onion_key(false);
        let secret = secret(&[
            ("hostname", fixture("hostname")),
            ("hs_ed25519_public_key", b"not a key".to_vec()),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Err(SecretError::PublicKeyMalformed(_)) = actual else {
            panic!("expected PublicKeyMalformed");
        };
    }

    #[test]
    fn generate_secret_missing_secret_key_returns_secret_key_missing() {
        // Arrange
        let object = onion_key(false);
        let secret = secret(&[
            ("hostname", fixture("hostname")),
            ("hs_ed25519_public_key", fixture("hs_ed25519_public_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Err(SecretError::SecretKeyMissing) = actual else {
            panic!("expected SecretKeyMissing");
        };
    }

    #[test]
    fn generate_secret_other_public_key_returns_public_key_mismatch() {
        // Arrange
        let object = onion_key(false);
        let secret = secret(&[
            ("hostname", fixture("hostname")),
            ("hs_ed25519_public_key", other_public_key()),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Err(SecretError::PublicKeyMismatch) = actual else {
            panic!("expected PublicKeyMismatch");
        };
    }

    #[test]
    fn generate_secret_valid_secret_returns_its_hostname_unchanged() {
        // Arrange
        let object = onion_key(false);

        // Act
        let actual = run(&object, Some(&valid_secret()));

        // Assert
        let Ok((key, None)) = actual else {
            panic!("expected the valid Secret left unchanged");
        };
        assert_eq!(key.hostname.to_string(), fixture_hostname());
    }

    #[test]
    fn generate_secret_valid_secret_returns_the_id_of_its_secret_key() {
        // Arrange
        let object = onion_key(false);

        // Act
        let actual = run(&object, Some(&valid_secret()));

        // Assert
        let Ok((key, None)) = actual else {
            panic!("expected the valid Secret left unchanged");
        };
        let secret_key =
            HiddenServiceSecretKey::try_from(&fixture("hs_ed25519_secret_key")).unwrap();
        assert_eq!(key.id, KeyId::from(&ExpandedSecretKey::from(&secret_key)));
    }

    #[test]
    fn generate_secret_without_secret_returns_not_found() {
        // Arrange
        let object = onion_key(false);

        // Act
        let actual = run(&object, None);

        // Assert
        let Err(SecretError::NotFound) = actual else {
            panic!("expected NotFound");
        };
    }

    #[test]
    fn generate_secret_wrong_hostname_returns_hostname_mismatch() {
        // Arrange
        let object = onion_key(false);
        let secret = secret(&[
            ("hostname", other_hostname()),
            ("hs_ed25519_public_key", fixture("hs_ed25519_public_key")),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Err(SecretError::HostnameMismatch) = actual else {
            panic!("expected HostnameMismatch");
        };
    }
}
