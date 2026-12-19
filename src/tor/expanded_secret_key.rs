use ed25519_dalek::hazmat;
use rand::{Rng as _, SeedableRng as _};

use super::HiddenServiceSecretKey;

/// The secret key of an onion service, in the form tor stores it.
pub struct ExpandedSecretKey(hazmat::ExpandedSecretKey);

impl ExpandedSecretKey {
    /// # Panics
    ///
    /// Panics if the system entropy source cannot be used to seed the RNG.
    #[must_use]
    pub fn generate() -> Self {
        let mut csprng = rand::rngs::StdRng::try_from_rng(&mut rand::rngs::SysRng)
            .expect("failed to seed StdRng from system entropy source");

        let mut secret = ed25519_dalek::SecretKey::default();
        csprng.fill_bytes(&mut secret);
        let secret_key = ed25519_dalek::SigningKey::from_bytes(&secret);

        Self(secret_key.as_bytes().into())
    }

    #[must_use]
    pub fn as_dalek(&self) -> &hazmat::ExpandedSecretKey {
        &self.0
    }

    #[must_use]
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut output = [0_u8; 64];
        output[0..32].copy_from_slice(&self.0.scalar.to_bytes());
        output[32..64].copy_from_slice(&self.0.hash_prefix);
        output
    }
}

impl From<&HiddenServiceSecretKey> for ExpandedSecretKey {
    fn from(value: &HiddenServiceSecretKey) -> Self {
        let mut scalar = [0_u8; 32];
        let mut hash_prefix = [0_u8; 32];
        scalar.copy_from_slice(&value.as_bytes()[..32]);
        hash_prefix.copy_from_slice(&value.as_bytes()[32..]);

        Self(hazmat::ExpandedSecretKey {
            hash_prefix,
            // tor stores the scalar already clamped, and it has to be used as it is.
            scalar: curve25519_dalek::Scalar::from_bits(scalar),
        })
    }
}
