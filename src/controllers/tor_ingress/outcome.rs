use kube::{Resource, ResourceExt};

use crate::{
    Result,
    controllers::onion_key::OnionKey,
    kubernetes::{Problem, Readiness, Reason, readiness},
};

/// How many `OnionKeys` an outcome message names before "and N more".
const NAMED_ONION_KEYS: usize = 3;

/// What the `OnionKeys` generated for the `OnionServices` mean for the
/// `TorIngress`: nothing when every one is ready, otherwise the problem.
///
/// The rows are evaluated in order and the first match wins: any stalled,
/// any not ready, any pending.
pub(super) fn onion_service_onion_keys_outcome<'a>(
    onion_keys: impl IntoIterator<Item = &'a OnionKey>,
) -> Result<(), Problem> {
    let mut not_ready = vec![];
    let mut pending = vec![];
    let mut stalled = vec![];

    for onion_key in onion_keys {
        let status = onion_key.status.as_ref();

        match readiness(
            onion_key.meta().generation,
            status.and_then(|status| status.observed_generation),
            status.map_or(&[], |status| &status.conditions),
        ) {
            Readiness::NotObserved | Readiness::Progressing(_) => {
                pending.push(onion_key.name_any());
            }
            Readiness::NotReady(message) => not_ready.push((onion_key.name_any(), message)),
            Readiness::Ready => {}
            Readiness::Stalled(message) => stalled.push((onion_key.name_any(), message)),
        }
    }

    if !stalled.is_empty() || !not_ready.is_empty() {
        let mut sentences: Vec<_> = stalled
            .iter()
            .map(|(name, message)| format!("OnionKey \"{name}\" is stalled: {message}"))
            .chain(
                not_ready
                    .iter()
                    .map(|(name, message)| format!("OnionKey \"{name}\" is not ready: {message}")),
            )
            .take(NAMED_ONION_KEYS)
            .collect();
        let unnamed = (stalled.len() + not_ready.len()).saturating_sub(NAMED_ONION_KEYS);
        if unnamed > 0 {
            sentences.push(format!("and {unnamed} more."));
        }

        let reason = if stalled.is_empty() {
            Reason::OnionServicesNotReady
        } else {
            Reason::OnionServicesStalled
        };

        return Err(Problem::new(reason, sentences.join(" ")));
    }

    if !pending.is_empty() {
        let kind = if pending.len() == 1 {
            "OnionKey"
        } else {
            "OnionKeys"
        };
        let mut names = pending
            .iter()
            .take(NAMED_ONION_KEYS)
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let unnamed = pending.len().saturating_sub(NAMED_ONION_KEYS);
        if unnamed > 0 {
            names = format!("{names} and {unnamed} more");
        }

        return Err(Problem::new(
            Reason::OnionServicesPending,
            format!("Waiting for {kind} {names} to be generated."),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use k8s_openapi::{
        apimachinery::pkg::apis::meta::v1::{Condition, Time},
        jiff::Timestamp,
    };
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::onion_key::{OnionKeySpec, OnionKeyStatus};

    #[test]
    fn onion_service_onion_keys_outcome_all_ready_returns_ok() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-1\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(actual, Ok(()));
    }

    #[test]
    fn onion_service_onion_keys_outcome_any_stalled_returns_onion_services_stalled() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Failed to reconcile Secret \"shop-1\": secrets \"shop-1\" is forbidden.".into(),
                        observed_generation: Some(1),
                        reason: "ApplyRejected".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    },
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Failed to reconcile Secret \"shop-1\": secrets \"shop-1\" is forbidden.".into(),
                        observed_generation: Some(1),
                        reason: "ApplyRejected".into(),
                        status: "True".into(),
                        type_: "Stalled".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesStalled,
                "OnionKey \"shop-1\" is stalled: Failed to reconcile Secret \"shop-1\": secrets \"shop-1\" is forbidden. OnionKey \"shop-0\" is not ready: Secret \"shop-0\" was not found."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_any_not_ready_returns_onion_services_not_ready() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-1\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesNotReady,
                "OnionKey \"shop-1\" is not ready: Secret \"shop-1\" was not found."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_more_failing_than_named_returns_and_n_more() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-1\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-2\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-3".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-3\" was not found.".into(),
                        observed_generation: Some(1),
                        reason: "SecretNotFound".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesNotReady,
                "OnionKey \"shop-0\" is not ready: Secret \"shop-0\" was not found. OnionKey \"shop-1\" is not ready: Secret \"shop-1\" was not found. OnionKey \"shop-2\" is not ready: Secret \"shop-2\" was not found. and 1 more."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_one_pending_returns_onion_services_pending_in_the_singular()
    {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: Some(OnionKeyStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Secret \"shop-0\" holds a valid key for example.onion.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesPending,
                "Waiting for OnionKey \"shop-1\" to be generated."
            ))
        );
    }

    #[test]
    fn onion_service_onion_keys_outcome_more_pending_than_named_returns_and_n_more() {
        // Arrange
        let onion_keys = vec![
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
            OnionKey {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-3".into()),
                    ..Default::default()
                },
                spec: OnionKeySpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_service_onion_keys_outcome(&onion_keys);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesPending,
                "Waiting for OnionKeys \"shop-0\", \"shop-1\", \"shop-2\" and 1 more to be generated."
            ))
        );
    }
}
