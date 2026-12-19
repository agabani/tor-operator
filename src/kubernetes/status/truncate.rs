/// Shortens `value` to at most `max_bytes` bytes, ending it with `…` when cut.
///
/// Cuts on a character boundary, so the result is always valid UTF-8.
pub(super) fn truncate(value: &str, max_bytes: usize) -> String {
    const ELLIPSIS: &str = "…";

    if value.len() <= max_bytes {
        return value.to_string();
    }

    let mut end = max_bytes.saturating_sub(ELLIPSIS.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }

    format!("{}{ELLIPSIS}", &value[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_within_the_limit_returns_the_value() {
        // Arrange
        let value = "exceeded quota";

        // Act
        let actual = truncate(value, 14);

        // Assert
        assert_eq!(actual, "exceeded quota");
    }

    #[test]
    fn truncate_over_the_limit_returns_the_start_and_an_ellipsis() {
        // Arrange
        let value = "exceeded quota";

        // Act
        let actual = truncate(value, 11);

        // Assert
        assert_eq!(actual, "exceeded…");
    }

    #[test]
    fn truncate_inside_a_character_returns_cut_before_it() {
        // Arrange
        let value = "quota: €10";

        // Act
        let actual = truncate(value, 11);

        // Assert
        assert_eq!(actual, "quota: …");
    }
}
