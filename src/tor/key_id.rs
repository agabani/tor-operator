use hmac::{Hmac, KeyInit as _, Mac as _};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use super::ExpandedSecretKey;
use crate::hex::hex;

/// What the secret key is used for when it makes a [`KeyId`], so that no other use of the key can
/// give the same value.
const LABEL: &[u8] = b"tor-operator key id";

/// Identifies an onion service's secret key: it changes when the key does, and can't be worked
/// out from the onion address.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(transparent)]
pub(crate) struct KeyId(String);

impl KeyId {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl From<&ExpandedSecretKey> for KeyId {
    fn from(value: &ExpandedSecretKey) -> Self {
        let mut mac = Hmac::<Sha256>::new_from_slice(&value.to_bytes())
            .expect("HMAC accepts keys of any length");
        mac.update(LABEL);
        Self(hex(&mac.finalize().into_bytes()))
    }
}
