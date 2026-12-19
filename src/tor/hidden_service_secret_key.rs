use super::{
    Error, ExpandedSecretKey, Result,
    key_file::{self, Version},
};

const VERSION: &Version = b"== ed25519v1-secret: type0 ==\0\0\0";

/// The key in tor's `hs_ed25519_secret_key` file.
pub struct HiddenServiceSecretKey([u8; 64]);

impl HiddenServiceSecretKey {
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

impl From<&ExpandedSecretKey> for HiddenServiceSecretKey {
    fn from(value: &ExpandedSecretKey) -> Self {
        Self(value.to_bytes())
    }
}

impl TryFrom<&[u8]> for HiddenServiceSecretKey {
    type Error = Error;

    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        key_file::parse(value, VERSION, "secret key").map(Self)
    }
}

impl TryFrom<&Vec<u8>> for HiddenServiceSecretKey {
    type Error = Error;

    fn try_from(value: &Vec<u8>) -> Result<Self, Self::Error> {
        value.as_slice().try_into()
    }
}

impl From<&HiddenServiceSecretKey> for Vec<u8> {
    fn from(value: &HiddenServiceSecretKey) -> Self {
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
            HiddenServiceSecretKey::try_from(&value)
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
                "parse error: expected 64 byte secret key, found 3 bytes",
            ]
        );
    }
}
