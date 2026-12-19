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
    fn merge_from() {
        let stored = [
            condition("Removed", "True", "Ready", 1, 100),
            condition("StatusKept", "False", "NotFound", 1, 100),
            condition("StatusChanged", "True", "Ready", 1, 100),
        ];

        let new = vec![
            condition("StatusChanged", "False", "NotFound", 2, 200),
            condition("StatusKept", "False", "HostnameNotFound", 2, 200),
            condition("Added", "True", "Ready", 2, 200),
        ];

        assert_eq!(
            vec![
                condition("StatusChanged", "False", "NotFound", 2, 200),
                condition("StatusKept", "False", "HostnameNotFound", 2, 100),
                condition("Added", "True", "Ready", 2, 200),
            ],
            stored.merge_from(&new)
        );
    }
}
