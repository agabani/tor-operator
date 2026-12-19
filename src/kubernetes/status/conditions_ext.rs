use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;

pub(crate) trait ConditionsExt {
    fn merge_from(&self, other: &[Condition]) -> Vec<Condition>;
}

impl ConditionsExt for [Condition] {
    fn merge_from(&self, other: &[Condition]) -> Vec<Condition> {
        other
            .iter()
            .map(|o| match self.iter().find(|s| s.type_ == o.type_) {
                Some(s) if s.status == o.status => Condition {
                    last_transition_time: s.last_transition_time.clone(),
                    ..o.clone()
                },
                _ => o.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Time, jiff::Timestamp};

    use super::*;

    fn condition(type_: &str, status: &str, reason: &str, generation: i64, time: i64) -> Condition {
        Condition {
            last_transition_time: Time(Timestamp::from_second(time).unwrap()),
            message: reason.into(),
            observed_generation: Some(generation),
            reason: reason.into(),
            status: status.into(),
            type_: type_.into(),
        }
    }

    #[test]
    fn merge_from_changed_status_returns_the_new_transition_time() {
        // Arrange
        let stored = [condition("Ready", "True", "Ready", 1, 100)];
        let new = [condition("Ready", "False", "NotFound", 2, 200)];

        // Act
        let actual = stored.merge_from(&new);

        // Assert
        assert_eq!(actual, [condition("Ready", "False", "NotFound", 2, 200)]);
    }

    #[test]
    fn merge_from_different_type_returns_only_the_new_one() {
        // Arrange
        let stored = [condition("Reconciling", "True", "NotFound", 1, 100)];
        let new = [condition("Stalled", "True", "NotFound", 2, 200)];

        // Act
        let actual = stored.merge_from(&new);

        // Assert
        assert_eq!(actual, [condition("Stalled", "True", "NotFound", 2, 200)]);
    }

    #[test]
    fn merge_from_same_status_returns_the_stored_transition_time() {
        // Arrange
        let stored = [condition("Ready", "False", "NotFound", 1, 100)];
        let new = [condition("Ready", "False", "HostnameNotFound", 2, 200)];

        // Act
        let actual = stored.merge_from(&new);

        // Assert
        assert_eq!(
            actual,
            [condition("Ready", "False", "HostnameNotFound", 2, 100)]
        );
    }
}
