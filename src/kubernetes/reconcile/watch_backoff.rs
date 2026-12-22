use std::time::Duration;

use kube::runtime::utils::Backoff;

use super::jitter::jitter;

const FIRST_DELAY: Duration = Duration::from_secs(1);

const MAX_DELAY: Duration = Duration::from_secs(5);

/// How long a controller waits after one of its watches fails, give or take a tenth.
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
        Some(jitter(delay))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kubernetes::reconcile::jitter::tests::assert_jittered;

    #[test]
    fn next_repeated_returns_longer_delays_up_to_the_maximum() {
        // Arrange
        let backoff = WatchBackoff::default();

        // Act
        let actual = backoff.take(5);

        // Assert
        for (delay, seconds) in actual.zip([1, 2, 4, 5, 5]) {
            assert_jittered(delay, Duration::from_secs(seconds));
        }
    }

    #[test]
    fn reset_after_failures_returns_the_first_delay_again() {
        // Arrange
        let mut backoff = WatchBackoff::default();
        backoff.nth(3);

        // Act
        backoff.reset();
        let actual = backoff.next().unwrap();

        // Assert
        assert_jittered(actual, FIRST_DELAY);
    }
}
