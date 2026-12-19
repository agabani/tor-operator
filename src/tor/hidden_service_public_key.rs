use super::{
    Error, PublicKey, Result,
    key_file::{self, Version},
};

const VERSION: &Version = b"== ed25519v1-public: type0 ==\0\0\0";

/// The key in tor's `hs_ed25519_public_key` file.
pub struct HiddenServicePublicKey([u8; 32]);

impl HiddenServicePublicKey {
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl From<&PublicKey> for HiddenServicePublicKey {
    fn from(value: &PublicKey) -> Self {
        Self(*value.as_bytes())
    }
}

impl TryFrom<&[u8]> for HiddenServicePublicKey {
    type Error = Error;

    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        key_file::parse(value, VERSION, "public key").map(Self)
    }
}

impl TryFrom<&Vec<u8>> for HiddenServicePublicKey {
    type Error = Error;

    fn try_from(value: &Vec<u8>) -> Result<Self, Self::Error> {
        value.as_slice().try_into()
    }
}

impl From<&HiddenServicePublicKey> for Vec<u8> {
    fn from(value: &HiddenServicePublicKey) -> Self {
        [VERSION.as_slice(), &value.0].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_from_malformed_returns_what_is_wrong() {
        // Arrange
        let values: [Vec<u8>; 3] = [
            vec![0; 3],
            vec![0; 64],
            [VERSION.as_slice(), &[0; 3]].concat(),
        ];

        // Act
        let actual = values.map(|value| {
            HiddenServicePublicKey::try_from(&value)
                .err()
                .unwrap()
                .to_string()
        });

        // Assert
        assert_eq!(
            actual,
            [
                "parse error: expected 32 byte version, found 3 bytes",
                "parse error: unrecognized version",
                "parse error: expected 32 byte public key, found 3 bytes",
            ]
        );
    }
}
