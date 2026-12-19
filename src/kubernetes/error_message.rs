use crate::Error;

use super::sanitize::sanitize;

/// For an API error, the server's message: its `Display` appends a debug dump.
pub(super) fn error_message(error: &Error) -> String {
    match error {
        Error::Kube(kube::Error::Api(status)) => sanitize(&status.message),
        error => sanitize(&error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use kube::core::Status;

    use super::*;

    #[test]
    fn error_message_api_error_returns_the_server_message() {
        // Arrange
        let error = Error::Kube(kube::Error::Api(Box::new(Status {
            code: 503,
            message: "the server is currently unable to handle the request".into(),
            reason: "ServiceUnavailable".into(),
            ..Default::default()
        })));

        // Act
        let actual = error_message(&error);

        // Assert
        assert_eq!(
            actual,
            "the server is currently unable to handle the request"
        );
    }

    #[test]
    fn error_message_other_error_returns_its_display() {
        // Arrange
        let error = Error::MissingObjectKey("uid");

        // Act
        let actual = error_message(&error);

        // Assert
        assert_eq!(actual, "missing object key: uid");
    }
}
