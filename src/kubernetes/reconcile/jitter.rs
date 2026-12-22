use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    time::Duration,
};

use rand::RngExt as _;

/// How far a delay strays either way, so that what started together doesn't stay in step.
const JITTER: f64 = 0.1;

/// `delay`, give or take up to a tenth.
pub(super) fn jitter(delay: Duration) -> Duration {
    spread(delay, rand::rng().random())
}

/// `delay`, give or take up to a tenth, by the same amount each time for `key`.
pub(super) fn jitter_for(key: &str, delay: Duration) -> Duration {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a fraction needs no more precision than an f64 has"
    )]
    let fraction = hasher.finish() as f64 / u64::MAX as f64;
    spread(delay, fraction)
}

/// `delay`, moved by `fraction`: 0 for the shortest, 1 for the longest.
fn spread(delay: Duration, fraction: f64) -> Duration {
    delay.mul_f64(1.0 - JITTER + 2.0 * JITTER * fraction)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Asserts that `actual` is `expected`, give or take up to a tenth.
    pub(in crate::kubernetes::reconcile) fn assert_jittered(actual: Duration, expected: Duration) {
        assert!(
            expected.mul_f64(1.0 - JITTER) <= actual && actual <= expected.mul_f64(1.0 + JITTER),
            "{actual:?} is not {expected:?} give or take a tenth"
        );
    }

    #[test]
    fn jitter_for_other_keys_returns_other_delays_give_or_take_a_tenth() {
        // Act
        let actual: Vec<_> = (0..100)
            .map(|key| jitter_for(&key.to_string(), Duration::from_secs(10)))
            .collect();

        // Assert
        for delay in &actual {
            assert_jittered(*delay, Duration::from_secs(10));
        }
        assert!(actual.iter().any(|delay| *delay != actual[0]));
    }

    #[test]
    fn jitter_for_the_same_key_returns_the_same_delay() {
        // Act
        let actual = jitter_for("uid", Duration::from_secs(10));

        // Assert
        assert_eq!(actual, jitter_for("uid", Duration::from_secs(10)));
    }

    #[test]
    fn jitter_returns_the_delay_give_or_take_a_tenth() {
        // Act
        let actual: Vec<_> = (0..100).map(|_| jitter(Duration::from_secs(10))).collect();

        // Assert
        for delay in &actual {
            assert_jittered(*delay, Duration::from_secs(10));
        }
        assert!(actual.iter().any(|delay| *delay != actual[0]));
    }

    #[test]
    fn spread_fractions_returns_a_tenth_either_way() {
        // Act
        let actual = [0.0, 0.5, 1.0].map(|fraction| spread(Duration::from_secs(10), fraction));

        // Assert
        assert_eq!(actual, [9, 10, 11].map(Duration::from_secs));
    }
}
