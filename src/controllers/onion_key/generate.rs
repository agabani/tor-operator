use std::collections::BTreeMap;

use k8s_openapi::{ByteString, api::core::v1::Secret};
use kube::{Resource, ResourceExt, core::ObjectMeta};

use super::{crd::OnionKey, error::SecretError};
use crate::{
    Result,
    kubernetes::{Annotations, Labels, Subset},
    tor::{
        ExpandedSecretKey, HOSTNAME_FILE, HiddenServicePublicKey, HiddenServiceSecretKey, Hostname,
        PUBLIC_KEY_FILE, PublicKey, SECRET_KEY_FILE,
    },
};

/// A change to make to the `OnionKey`'s Secret.
pub(super) enum SecretChange {
    /// A new random key was generated because of the problem, so the onion
    /// address is new.
    Generated(Secret, SecretError),
    /// The Secret is rewritten without changing the key.
    Updated(Secret),
}

/// only returns a secret if a change needs to be made...
#[expect(
    clippy::too_many_lines,
    reason = "checks each part of the Secret in turn; kept flat on purpose"
)]
pub(super) fn generate_secret(
    object: &OnionKey,
    secret: Option<&Secret>,
    annotations: &Annotations,
    labels: &Labels,
) -> Result<Result<(Hostname, Option<SecretChange>), SecretError>> {
    fn generate(
        object: &OnionKey,
        annotations: &Annotations,
        labels: &Labels,
        public_key: &PublicKey,
        secret_key: &ExpandedSecretKey,
        hostname: &Hostname,
    ) -> Result<Secret> {
        Ok(Secret {
            metadata: ObjectMeta {
                name: Some(object.secret_name().into()),
                annotations: Some(
                    annotations
                        .clone()
                        .append_reverse(object.secret_annotations())
                        .into(),
                ),
                labels: Some(labels.clone().append_reverse(object.secret_labels()).into()),
                owner_references: Some(vec![
                    object
                        .controller_owner_ref(&())
                        .ok_or(crate::Error::MissingObjectKey("uid"))?,
                ]),
                ..Default::default()
            },
            data: Some(BTreeMap::from([
                (HOSTNAME_FILE.into(), ByteString(Vec::<u8>::from(hostname))),
                (
                    PUBLIC_KEY_FILE.into(),
                    ByteString(Vec::<u8>::from(&HiddenServicePublicKey::from(public_key))),
                ),
                (
                    SECRET_KEY_FILE.into(),
                    ByteString(Vec::<u8>::from(&HiddenServiceSecretKey::from(secret_key))),
                ),
            ])),
            ..Default::default()
        })
    }

    let auto_generate = object.auto_generate();

    let Some(secret) = secret else {
        if !auto_generate {
            return Ok(Err(SecretError::NotFound));
        }

        tracing::info!("generating secret key");
        let secret_key = ExpandedSecretKey::generate();

        tracing::info!("generating public key");
        let public_key = PublicKey::from(&secret_key);

        tracing::info!("generating hostname");
        let hostname = Hostname::from(&public_key);

        let secret = generate(
            object,
            annotations,
            labels,
            &public_key,
            &secret_key,
            &hostname,
        )?;
        return Ok(Ok((
            hostname,
            Some(SecretChange::Generated(secret, SecretError::NotFound)),
        )));
    };

    let secret_key = secret
        .data
        .as_ref()
        .ok_or(SecretError::SecretKeyMissing)
        .and_then(|f| f.get(SECRET_KEY_FILE).ok_or(SecretError::SecretKeyMissing))
        .and_then(|f| {
            HiddenServiceSecretKey::try_from(&f.0).map_err(SecretError::SecretKeyMalformed)
        })
        .and_then(|f| ExpandedSecretKey::try_from(&f).map_err(SecretError::SecretKeyMalformed));

    let secret_key = match secret_key {
        Ok(secret_key) => secret_key,
        Err(validation) => {
            if !auto_generate {
                return Ok(Err(validation));
            }

            tracing::info!("generating secret key");
            let secret_key = ExpandedSecretKey::generate();

            tracing::info!("generating public key");
            let public_key = PublicKey::from(&secret_key);

            tracing::info!("generating hostname");
            let hostname = Hostname::from(&public_key);

            let secret = generate(
                object,
                annotations,
                labels,
                &public_key,
                &secret_key,
                &hostname,
            )?;
            return Ok(Ok((
                hostname,
                Some(SecretChange::Generated(secret, validation)),
            )));
        }
    };

    let public_key = secret
        .data
        .as_ref()
        .ok_or(SecretError::PublicKeyMissing)
        .and_then(|f| f.get(PUBLIC_KEY_FILE).ok_or(SecretError::PublicKeyMissing))
        .and_then(|f| {
            HiddenServicePublicKey::try_from(&f.0).map_err(SecretError::PublicKeyMalformed)
        })
        .and_then(|f| PublicKey::try_from(&f).map_err(SecretError::PublicKeyMalformed))
        .and_then(|f| {
            if f == PublicKey::from(&secret_key) {
                Ok(f)
            } else {
                Err(SecretError::PublicKeyMismatch)
            }
        });

    let public_key = match public_key {
        Ok(public_key) => public_key,
        Err(validation) => {
            if !auto_generate {
                return Ok(Err(validation));
            }

            tracing::info!("generating public key");
            let public_key = PublicKey::from(&secret_key);

            tracing::info!("generating hostname");
            let hostname = Hostname::from(&public_key);

            let secret = generate(
                object,
                annotations,
                labels,
                &public_key,
                &secret_key,
                &hostname,
            )?;
            return Ok(Ok((hostname, Some(SecretChange::Updated(secret)))));
        }
    };

    let hostname = secret
        .data
        .as_ref()
        .ok_or(SecretError::HostnameMissing)
        .and_then(|f| f.get(HOSTNAME_FILE).ok_or(SecretError::HostnameMissing))
        .and_then(|f| Hostname::try_from(&f.0).map_err(SecretError::HostnameMalformed))
        .and_then(|f| {
            if f == Hostname::from(&public_key) {
                Ok(f)
            } else {
                Err(SecretError::HostnameMismatch)
            }
        });

    let hostname = match hostname {
        Ok(hostname) => hostname,
        Err(validation) => {
            if !auto_generate {
                return Ok(Err(validation));
            }

            tracing::info!("generating hostname");
            let hostname = Hostname::from(&public_key);

            let secret = generate(
                object,
                annotations,
                labels,
                &public_key,
                &secret_key,
                &hostname,
            )?;
            return Ok(Ok((hostname, Some(SecretChange::Updated(secret)))));
        }
    };

    if !auto_generate {
        return Ok(Ok((hostname, None)));
    }

    let desired = generate(
        object,
        annotations,
        labels,
        &public_key,
        &secret_key,
        &hostname,
    )?;

    if desired.annotations().is_subset(secret.annotations())
        && desired.labels().is_subset(secret.labels())
    {
        return Ok(Ok((hostname, None)));
    }

    Ok(Ok((hostname, Some(SecretChange::Updated(desired)))))
}

/// The Secret the operator generates for `object`, for checking what other kinds mount from it.
#[cfg(test)]
pub(crate) fn generated_secret(object: &OnionKey) -> Secret {
    let mut object = object.clone();
    object.spec.auto_generate = true;
    match generate_secret(&object, None, &Annotations::default(), &Labels::default()) {
        Ok(Ok((_, Some(SecretChange::Generated(secret, _))))) => secret,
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
    ) -> Result<(Hostname, Option<SecretChange>), SecretError> {
        generate_secret(
            object,
            secret,
            &Annotations::new(),
            &object.try_labels().unwrap(),
        )
        .unwrap()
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
    fn generate_secret_auto_generate_changed_secret_labels_returns_the_same_key_rewritten() {
        // Arrange
        let mut object = onion_key(true);
        let secret = written_secret(&object);
        object.spec.secret.labels = Some(BTreeMap::from([("team".into(), "shop".into())]));

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((hostname, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten with the same key");
        };
        assert_eq!(hostname.to_string(), fixture_hostname());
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
        let Ok((
            hostname,
            Some(SecretChange::Generated(secret, SecretError::SecretKeyMalformed(_))),
        )) = actual
        else {
            panic!("expected a new key for the malformed secret key");
        };
        assert_ne!(hostname.to_string(), fixture_hostname());
        assert_eq!(
            secret_data(&secret, "hostname"),
            hostname.to_string().into_bytes()
        );
    }

    #[test]
    fn generate_secret_auto_generate_missing_public_key_returns_the_same_key_rewritten() {
        // Arrange
        let object = onion_key(true);
        let secret = secret(&[
            ("hostname", fixture("hostname")),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((hostname, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten with the same key");
        };
        assert_eq!(hostname.to_string(), fixture_hostname());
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
        let Ok((hostname, None)) = actual else {
            panic!("expected the Secret left unchanged");
        };
        assert_eq!(hostname.to_string(), fixture_hostname());
    }

    #[test]
    fn generate_secret_auto_generate_without_secret_returns_a_new_key() {
        // Arrange
        let object = onion_key(true);

        // Act
        let actual = run(&object, None);

        // Assert
        let Ok((hostname, Some(SecretChange::Generated(secret, SecretError::NotFound)))) = actual
        else {
            panic!("expected a new key for the missing Secret");
        };
        assert_eq!(secret.metadata.name.as_deref(), Some("web-key"));
        assert_eq!(
            secret_data(&secret, "hostname"),
            hostname.to_string().into_bytes()
        );
    }

    #[test]
    fn generate_secret_auto_generate_wrong_hostname_returns_the_same_key_rewritten() {
        // Arrange
        let object = onion_key(true);
        let secret = secret(&[
            ("hostname", other_hostname()),
            ("hs_ed25519_public_key", fixture("hs_ed25519_public_key")),
            ("hs_ed25519_secret_key", fixture("hs_ed25519_secret_key")),
        ]);

        // Act
        let actual = run(&object, Some(&secret));

        // Assert
        let Ok((hostname, Some(SecretChange::Updated(secret)))) = actual else {
            panic!("expected the Secret rewritten with the same key");
        };
        assert_eq!(hostname.to_string(), fixture_hostname());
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
        let Ok((hostname, None)) = actual else {
            panic!("expected the valid Secret left unchanged");
        };
        assert_eq!(hostname.to_string(), fixture_hostname());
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
