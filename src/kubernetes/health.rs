use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// How long a watch has to keep failing before the operator is not ready: a watch that fails once
/// retries within seconds.
const FAILING_AFTER: Duration = Duration::from_mins(1);

/// How long without an error ends a watch's failure. A failing watch retries every few seconds.
const RECOVERED_AFTER: Duration = Duration::from_secs(30);

/// Whether every controller has seen its resources and none keeps failing to watch them.
#[derive(Clone, Default)]
pub(crate) struct Health(Arc<Mutex<Vec<Arc<Mutex<ControllerHealth>>>>>);

/// The health of one controller.
#[derive(Clone)]
pub(crate) struct ControllerHandle(Arc<Mutex<ControllerHealth>>);

#[derive(Default)]
struct ControllerHealth {
    /// When the current run of errors began.
    failing_since: Option<Instant>,
    last_error: Option<Instant>,
    synced: bool,
}

impl Health {
    /// Adds a controller, which the operator waits for.
    pub(crate) fn register(&self) -> ControllerHandle {
        let controller = Arc::default();
        self.0
            .lock()
            .expect("no holder panics")
            .push(Arc::clone(&controller));
        ControllerHandle(controller)
    }

    pub(crate) fn is_ready(&self, now: Instant) -> bool {
        self.0
            .lock()
            .expect("no holder panics")
            .iter()
            .all(|controller| {
                let controller = controller.lock().expect("no holder panics");
                controller.synced && !controller.is_failing(now)
            })
    }
}

impl ControllerHandle {
    /// Notes that the controller has seen its resources.
    pub(crate) fn synced(&self) {
        self.0.lock().expect("no holder panics").synced = true;
    }

    /// Notes that one of the controller's watches failed at `now`.
    pub(crate) fn watch_failed(&self, now: Instant) {
        let mut controller = self.0.lock().expect("no holder panics");
        if controller
            .last_error
            .is_none_or(|last| now.duration_since(last) >= RECOVERED_AFTER)
        {
            controller.failing_since = Some(now);
        }
        controller.last_error = Some(now);
    }
}

impl ControllerHealth {
    fn is_failing(&self, now: Instant) -> bool {
        let (Some(since), Some(last)) = (self.failing_since, self.last_error) else {
            return false;
        };
        now.duration_since(last) < RECOVERED_AFTER && now.duration_since(since) >= FAILING_AFTER
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A health with one synced controller, which failed at each of `seconds` after `start`.
    fn failed_at(start: Instant, seconds: &[u64]) -> Health {
        let health = Health::default();
        let controller = health.register();
        controller.synced();
        for second in seconds {
            controller.watch_failed(start + Duration::from_secs(*second));
        }
        health
    }

    #[test]
    fn is_ready_failing_for_a_minute_returns_false() {
        // Arrange
        let start = Instant::now();
        let health = failed_at(start, &[0, 20, 40, 60]);

        // Act
        let actual = health.is_ready(start + Duration::from_secs(60));

        // Assert
        assert!(!actual);
    }

    #[test]
    fn is_ready_failing_then_quiet_returns_true() {
        // Arrange
        let start = Instant::now();
        let health = failed_at(start, &[0, 20, 40, 60]);

        // Act
        let actual = health.is_ready(start + Duration::from_secs(90));

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_ready_failures_apart_returns_true() {
        // Arrange
        let start = Instant::now();
        let health = failed_at(start, &[0, 40, 80]);

        // Act
        let actual = health.is_ready(start + Duration::from_secs(80));

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_ready_one_failure_returns_true() {
        // Arrange
        let start = Instant::now();
        let health = failed_at(start, &[0]);

        // Act
        let actual = health.is_ready(start + Duration::from_secs(1));

        // Assert
        assert!(actual);
    }

    #[test]
    fn is_ready_unsynced_controller_returns_false() {
        // Arrange
        let health = failed_at(Instant::now(), &[]);
        health.register();

        // Act
        let actual = health.is_ready(Instant::now());

        // Assert
        assert!(!actual);
    }
}
