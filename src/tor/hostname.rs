use ed25519_dalek::PUBLIC_KEY_LENGTH;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_256};

use super::{Error, PublicKey};

const ONION_DOMAIN_LENGTH: usize = 56;

/// The version of onion addresses, which is part of the address.
const VERSION: u8 = 3;

const ONION_TLD: &str = ".onion";

/// An onion address, such as `<56 characters>.onion`. Any string deserializes, so that a malformed
/// one is reported in a status rather than stopping the watch; `is_valid` checks it.
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(transparent)]
pub struct Hostname(#[schemars(regex(pattern = r"^[a-z2-7]{56}\.onion$"))] String);

impl Hostname {
    #[must_use]
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The address of the key in `tests/fixtures/hidden_service`.
    #[cfg(test)]
    pub(crate) fn example() -> Self {
        let hostname = std::fs::read("./tests/fixtures/hidden_service/hostname").unwrap();
        Self::try_from(&hostname).unwrap()
    }

    /// Whether it is a version 3 onion address, written in lowercase, whose checksum matches.
    pub(crate) fn is_valid(&self) -> bool {
        let Some(domain) = self.0.strip_suffix(ONION_TLD) else {
            return false;
        };
        if domain.len() != ONION_DOMAIN_LENGTH || domain.bytes().any(|b| b.is_ascii_uppercase()) {
            return false;
        }
        let domain = domain.to_ascii_uppercase();
        let Some(data) = base32::decode(base32::Alphabet::Rfc4648 { padding: false }, &domain)
        else {
            return false;
        };
        let Some((public_key, rest)) = data.split_first_chunk::<PUBLIC_KEY_LENGTH>() else {
            return false;
        };
        rest == [&checksum(public_key)[..], &[VERSION]].concat()
    }
}

fn checksum(public_key: &[u8]) -> [u8; 2] {
    let digest = Sha3_256::new()
        .chain_update(b".onion checksum")
        .chain_update(public_key)
        .chain_update([VERSION])
        .finalize();
    [digest[0], digest[1]]
}

/// Whether an onion address is anywhere in `text`, with or without its `.onion`.
pub(crate) fn contains_onion_address(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphabetic() && !('2'..='7').contains(&c))
        .any(|word| word.len() >= ONION_DOMAIN_LENGTH)
}

impl std::fmt::Display for Hostname {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<&PublicKey> for Hostname {
    fn from(value: &PublicKey) -> Self {
        let public_key = value.as_bytes().as_slice();
        let data = [public_key, &checksum(public_key), &[VERSION]].concat();

        let address = base32::encode(base32::Alphabet::Rfc4648 { padding: false }, &data)
            .to_ascii_lowercase();

        Self::new(format!("{address}{ONION_TLD}"))
    }
}

impl TryFrom<&[u8]> for Hostname {
    type Error = Error;

    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        let hostname = String::from_utf8_lossy(value);
        let hostname = hostname.trim();

        let Some((domain, tld)) = hostname.split_once('.') else {
            return Err(Error::ParseError("missing TLD".to_string()));
        };

        if tld != "onion" {
            // Without the TLD, which is the onion address in `www.<address>.onion`.
            return Err(Error::ParseError("unsupported TLD".to_string()));
        }

        if domain.len() != ONION_DOMAIN_LENGTH {
            return Err(Error::ParseError(format!(
                "expected {ONION_DOMAIN_LENGTH} byte domain, found {} bytes",
                domain.len()
            )));
        }

        Ok(Self(hostname.into()))
    }
}

impl TryFrom<&Vec<u8>> for Hostname {
    type Error = Error;

    fn try_from(value: &Vec<u8>) -> Result<Self, Self::Error> {
        value.as_slice().try_into()
    }
}

impl From<&Hostname> for Vec<u8> {
    fn from(value: &Hostname) -> Self {
        value.0.clone().into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_valid_address_returns_true() {
        // Act
        let actual = Hostname::example().is_valid();

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_valid_changed_address_returns_false() {
        // Arrange
        let address = Hostname::example().to_string();
        let values = [
            String::new(),
            address.to_ascii_uppercase(),
            address.replacen(".onion", "", 1),
            address.replacen(
                &address[..1],
                if &address[..1] == "a" { "b" } else { "a" },
                1,
            ),
        ];

        // Act
        let actual = values.map(|value| Hostname::new(value).is_valid());

        // Assert
        assert_eq!(actual, [false; 4]);
    }

    #[test]
    fn try_from_malformed_returns_what_is_wrong() {
        // Arrange
        let values: [Vec<u8>; 3] = [
            b"example".to_vec(),
            b"www.example.onion".to_vec(),
            b"example.onion".to_vec(),
        ];

        // Act
        let actual = values.map(|value| Hostname::try_from(&value).err().unwrap().to_string());

        // Assert
        assert_eq!(
            actual,
            [
                "parse error: missing TLD",
                "parse error: unsupported TLD",
                "parse error: expected 56 byte domain, found 7 bytes",
            ]
        );
    }
}
