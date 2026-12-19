use super::{Error, Result};

const VERSION_LENGTH: usize = 32;

/// What a key file of tor starts with, to say which kind of key follows.
pub(super) type Version = [u8; VERSION_LENGTH];

/// Reads the key from the bytes of a key file.
pub(super) fn parse<const N: usize>(
    bytes: &[u8],
    version: &Version,
    kind: &str,
) -> Result<[u8; N]> {
    let Some((found, key)) = bytes.split_first_chunk() else {
        return Err(Error::ParseError(format!(
            "expected {VERSION_LENGTH} byte version, found {} bytes",
            bytes.len()
        )));
    };

    if found != version {
        return Err(Error::ParseError("unrecognized version".to_string()));
    }

    key.try_into().map_err(|_| {
        Error::ParseError(format!(
            "expected {N} byte {kind}, found {} bytes",
            key.len()
        ))
    })
}
