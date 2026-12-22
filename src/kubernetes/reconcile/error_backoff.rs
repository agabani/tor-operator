use std::{collections::HashMap, sync::Mutex, time::Duration};

use tokio::time::Instant;

use crate::kubernetes::KubernetesResource;

const BASE_DELAY: Duration = Duration::from_secs(5);
const MAX_DELAY: Duration = Duration::from_mins(5);
const STALE_THRESHOLD: Duration = Duration::from_mins(10);

const REPORT_AFTER_FAILURES: u32 = 2;

#[derive(Default)]
pub(crate) struct ErrorBackoff {
    failures: Mutex<HashMap<String, Failures>>,
}

/// The failures of one resource since it last succeeded.
struct Failures {
    count: u32,
    last: Instant,
}

impl ErrorBackoff {
    pub(crate) fn next_delay<R>(&self, resource: &R) -> Duration
    where
        R: KubernetesResource,
    {
        let Ok(uid) = resource.try_uid() else {
            return BASE_DELAY;
        };

        let now = Instant::now();

        let mut failures = self.failures.lock().expect("error backoff mutex poisoned");
        failures.retain(|_, entry| now.duration_since(entry.last) < STALE_THRESHOLD);

        let entry = failures.entry(uid.into()).or_insert(Failures {
            count: 0,
            last: now,
        });
        entry.count = entry.count.saturating_add(1);
        entry.last = now;
        let count = entry.count;
        drop(failures);

        BASE_DELAY
            .saturating_mul(1 << (count - 1).min(6))
            .min(MAX_DELAY)
    }

    pub(crate) fn reset<R>(&self, resource: &R)
    where
        R: KubernetesResource,
    {
        if let Ok(uid) = resource.try_uid() {
            self.failures
                .lock()
                .expect("error backoff mutex poisoned")
                .remove(uid.as_str());
        }
    }

    pub(crate) fn should_report<R>(&self, resource: &R) -> bool
    where
        R: KubernetesResource,
    {
        let Ok(uid) = resource.try_uid() else {
            return false;
        };

        self.failures
            .lock()
            .expect("error backoff mutex poisoned")
            .get(uid.as_str())
            .filter(|failures| failures.last.elapsed() < STALE_THRESHOLD)
            .is_some_and(|failures| failures.count >= REPORT_AFTER_FAILURES)
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{api::core::v1::ConfigMap, apimachinery::pkg::apis::meta::v1::ObjectMeta};

    use super::*;

    fn test_resource(uid: String) -> ConfigMap {
        ConfigMap {
            metadata: ObjectMeta {
                uid: Some(uid),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn next_delay_after_reset_returns_base() {
        // Arrange
        let backoff = ErrorBackoff::default();
        let resource = test_resource("uid-1".to_string());
        backoff.next_delay(&resource);
        backoff.reset(&resource);

        // Act
        let actual = backoff.next_delay(&resource);

        // Assert
        assert_eq!(actual, Duration::from_secs(5));
    }

    #[test]
    fn next_delay_missing_uid_returns_base() {
        // Arrange
        let backoff = ErrorBackoff::default();
        let resource = ConfigMap::default();
        backoff.next_delay(&resource);

        // Act
        let actual = backoff.next_delay(&resource);

        // Assert
        assert_eq!(actual, Duration::from_secs(5));
    }

    #[test]
    fn next_delay_repeated_failures_returns_doubled_up_to_max() {
        // Arrange
        let backoff = ErrorBackoff::default();
        let resource = test_resource("uid-1".to_string());

        // Act
        let actual = [(); 8].map(|()| backoff.next_delay(&resource).as_secs());

        // Assert
        assert_eq!(actual, [5, 10, 20, 40, 80, 160, 300, 300]);
    }

    #[tokio::test(start_paused = true)]
    async fn next_delay_stale_failure_returns_base() {
        // Arrange
        let backoff = ErrorBackoff::default();
        let resource = test_resource("uid-1".to_string());
        backoff.next_delay(&resource);
        tokio::time::advance(STALE_THRESHOLD).await;

        // Act
        let actual = backoff.next_delay(&resource);

        // Assert
        assert_eq!(actual, Duration::from_secs(5));
    }

    #[test]
    fn should_report_after_one_failure_returns_false() {
        // Arrange
        let backoff = ErrorBackoff::default();
        let resource = test_resource("uid-1".to_string());
        backoff.next_delay(&resource);

        // Act
        let actual = backoff.should_report(&resource);

        // Assert
        assert!(!actual);
    }

    #[tokio::test(start_paused = true)]
    async fn should_report_stale_failures_returns_false() {
        // Arrange
        let backoff = ErrorBackoff::default();
        let resource = test_resource("uid-1".to_string());
        backoff.next_delay(&resource);
        backoff.next_delay(&resource);
        tokio::time::advance(STALE_THRESHOLD).await;

        // Act
        let actual = backoff.should_report(&resource);

        // Assert
        assert!(!actual);
    }
}
