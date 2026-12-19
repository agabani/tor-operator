use std::{fmt::Display, time::Duration};

/// Runs `attempt` every `interval` until it succeeds, calling `on_change` with
/// each failure that differs from the one before.
pub(super) async fn retry<T, E: Display>(
    interval: Duration,
    mut attempt: impl AsyncFnMut() -> Result<T, E>,
    mut on_change: impl FnMut(&str),
) -> T {
    let mut reported = String::new();

    loop {
        match attempt().await {
            Ok(value) => return value,
            Err(error) => {
                let error = error.to_string();
                if error != reported {
                    on_change(&error);
                    reported = error;
                }
            }
        }

        tokio::time::sleep(interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retry_failing_first_returns_the_later_success() {
        // Arrange
        let mut attempts = [Err("closed"), Ok("ready")].into_iter();

        // Act
        let actual = retry(Duration::ZERO, async || attempts.next().unwrap(), |_| {}).await;

        // Assert
        assert_eq!(actual, "ready");
    }

    #[tokio::test]
    async fn retry_repeated_error_returns_only_changes_reported() {
        // Arrange
        let mut attempts = [Err("closed"), Err("closed"), Err("refused"), Ok(())].into_iter();
        let mut actual = vec![];

        // Act
        retry(
            Duration::ZERO,
            async || attempts.next().unwrap(),
            |error| actual.push(error.to_string()),
        )
        .await;

        // Assert
        assert_eq!(actual, ["closed", "refused"]);
    }
}
