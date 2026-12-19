use std::ops::Deref;

use super::{
    Error, ExpandedSecretKey, HiddenServicePublicKey, Result, hidden_service_public_key::Data,
};

#[derive(PartialEq, Eq)]
pub struct PublicKey(ed25519_dalek::VerifyingKey);

impl Deref for PublicKey {
    type Target = ed25519_dalek::VerifyingKey;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<&ExpandedSecretKey> for PublicKey {
    fn from(value: &ExpandedSecretKey) -> Self {
        Self(ed25519_dalek::VerifyingKey::from(&**value))
    }
}

impl TryFrom<&HiddenServicePublicKey> for PublicKey {
    type Error = Error;

    fn try_from(value: &HiddenServicePublicKey) -> Result<Self, Self::Error> {
        match &**value {
            Data::Ed25519V1Type0(data) => ed25519_dalek::VerifyingKey::from_bytes(data)
                .map(Self)
                .map_err(Error::SignatureError),
        }
    }
}
