use std::fmt::Write as _;

/// `bytes` as lowercase hexadecimal, two digits each.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").expect("writing to a String is infallible");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_bytes_returns_two_lowercase_digits_each() {
        // Act
        let actual = hex(&[0x00, 0x0f, 0xab]);

        // Assert
        assert_eq!(actual, "000fab");
    }
}
