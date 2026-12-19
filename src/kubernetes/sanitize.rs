use super::truncate::truncate;

const MAX_MESSAGE_BYTES: usize = 1024;

/// Makes text from the API server safe to relay into status and Events.
pub(super) fn sanitize(message: &str) -> String {
    let message = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();

    truncate(&message, MAX_MESSAGE_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_control_characters_returns_them_as_spaces() {
        // Arrange
        let message = "denied:\n\u{1b}[31mmissing label";

        // Act
        let actual = sanitize(message);

        // Assert
        assert_eq!(actual, "denied:  [31mmissing label");
    }

    #[test]
    fn sanitize_long_message_returns_it_truncated() {
        // Arrange
        let message = "a".repeat(2000);

        // Act
        let actual = sanitize(&message);

        // Assert
        assert_eq!(actual, format!("{}…", "a".repeat(1021)));
    }
}
