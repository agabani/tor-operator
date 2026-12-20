use std::time::Duration;

use kube::runtime::utils::Backoff;

const FIRST_DELAY: Duration = Duration::from_secs(1);

const MAX_DELAY: Duration = Duration::from_secs(5);

/// How long a controller waits after one of its watches fails.
///
/// All its watches wait together, and after an outage of the Kubernetes API each can fail in turn.
/// With kube's own delays of up to a minute, changes then go unnoticed for minutes.
pub(super) struct WatchBackoff(Duration);

impl Default for WatchBackoff {
    fn default() -> Self {
        Self(FIRST_DELAY)
    }
}

impl Backoff for WatchBackoff {
    fn reset(&mut self) {
        *self = Self::default();
    }
}

impl Iterator for WatchBackoff {
    type Item = Duration;

    fn next(&mut self) -> Option<Duration> {
        let delay = self.0;
        self.0 = (delay * 2).min(MAX_DELAY);
        Some(delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_repeated_returns_longer_delays_up_to_the_maximum() {
        // Arrange
        let backoff = WatchBackoff::default();

        // Act
        let actual = backoff.take(5).map(|delay| delay.as_secs());

        // Assert
        assert_eq!(actual.collect::<Vec<_>>(), [1, 2, 4, 5, 5]);
    }

    #[test]
    fn reset_after_failures_returns_the_first_delay_again() {
        // Arrange
        let mut backoff = WatchBackoff::default();
        backoff.nth(3);

        // Act
        backoff.reset();

        // Assert
        assert_eq!(backoff.next(), Some(FIRST_DELAY));
    }
}
