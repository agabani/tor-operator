use std::collections::BTreeMap;

use k8s_openapi::{ByteString, api::core::v1::Secret};
use kube::{Resource, ResourceExt, core::ObjectMeta};

use super::{crd::OnionKey, error::SecretError};
use crate::{
    Result,
    kubernetes::{Annotations, Labels, Subset},
    tor::{ExpandedSecretKey, HiddenServicePublicKey, HiddenServiceSecretKey, Hostname, PublicKey},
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
#[allow(clippy::too_many_lines)]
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
                ("hostname".into(), ByteString(Vec::<u8>::from(hostname))),
                (
                    "hs_ed25519_public_key".into(),
                    ByteString(Vec::<u8>::from(&HiddenServicePublicKey::from(public_key))),
                ),
                (
                    "hs_ed25519_secret_key".into(),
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
        .and_then(|f| {
            f.get("hs_ed25519_secret_key")
                .ok_or(SecretError::SecretKeyMissing)
        })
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
        .and_then(|f| {
            f.get("hs_ed25519_public_key")
                .ok_or(SecretError::PublicKeyMissing)
        })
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
        .and_then(|f| f.get("hostname").ok_or(SecretError::HostnameMissing))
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

    if auto_generate
        && (!annotations.is_subset(object.annotations()) || !labels.is_subset(object.labels()))
    {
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

    Ok(Ok((hostname, None)))
}
