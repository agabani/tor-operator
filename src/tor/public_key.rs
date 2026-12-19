use ed25519_dalek::VerifyingKey;

use super::{Error, ExpandedSecretKey, HiddenServicePublicKey, Result};

/// The public key of an onion service, which its hostname is made from.
#[derive(PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

impl PublicKey {
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        self.0.as_bytes()
    }
}

impl From<&ExpandedSecretKey> for PublicKey {
    fn from(value: &ExpandedSecretKey) -> Self {
        Self(value.as_dalek().into())
    }
}

impl TryFrom<&HiddenServicePublicKey> for PublicKey {
    type Error = Error;

    fn try_from(value: &HiddenServicePublicKey) -> Result<Self, Self::Error> {
        VerifyingKey::from_bytes(value.as_bytes())
            .map(Self)
            .map_err(Error::SignatureError)
    }
}
