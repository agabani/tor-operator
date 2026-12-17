use kube::{Resource, ResourceExt};

use super::crd::OnionService;
use crate::{
    Result,
    kubernetes::{Problem, Readiness, Reason, readiness},
};

/// How many failing `OnionServices` a roll-up message names before "and N more.".
const NAMED_ONION_SERVICES: usize = 3;

/// What the `OnionServices` a resource owns as replicas mean for it: the
/// `Ready` message when every one is ready, otherwise the problem.
///
/// The rows are evaluated in order and the first match wins: any stalled,
/// some not ready and none ready, any pending, some not ready, all ready.
pub(crate) fn onion_services_outcome(onion_services: &[OnionService]) -> Result<String, Problem> {
    let mut not_ready = vec![];
    let mut pending = 0;
    let mut ready = 0;
    let mut stalled = vec![];

    for onion_service in onion_services {
        let status = onion_service.status.as_ref();

        match readiness(
            onion_service.meta().generation,
            status.and_then(|status| status.observed_generation),
            status.map_or(&[], |status| &status.conditions),
        ) {
            Readiness::NotObserved | Readiness::Progressing(_) => pending += 1,
            Readiness::NotReady(message) => not_ready.push((onion_service.name_any(), message)),
            Readiness::Ready => ready += 1,
            Readiness::Stalled(message) => stalled.push((onion_service.name_any(), message)),
        }
    }

    let mut counts = vec![format!("{ready} Ready")];
    if pending > 0 {
        counts.push(format!("{pending} Pending"));
    }
    if !not_ready.is_empty() {
        counts.push(format!("{} NotReady", not_ready.len()));
    }
    if !stalled.is_empty() {
        counts.push(format!("{} Stalled", stalled.len()));
    }

    let kind = if onion_services.len() == 1 {
        "OnionService"
    } else {
        "OnionServices"
    };

    let mut sentences = vec![format!(
        "{} {kind}: {}.",
        onion_services.len(),
        counts.join(", ")
    )];
    sentences.extend(
        stalled
            .iter()
            .chain(&not_ready)
            .take(NAMED_ONION_SERVICES)
            .map(|(name, message)| format!("\"{name}\": {message}")),
    );
    let unnamed = (stalled.len() + not_ready.len()).saturating_sub(NAMED_ONION_SERVICES);
    if unnamed > 0 {
        sentences.push(format!("and {unnamed} more."));
    }

    let message = sentences.join(" ");

    if !stalled.is_empty() {
        return Err(Problem::new(Reason::OnionServicesStalled, message));
    }

    if !not_ready.is_empty() && ready == 0 {
        return Err(Problem::new(Reason::OnionServicesNotReady, message));
    }

    if pending > 0 {
        return Err(Problem::new(Reason::OnionServicesPending, message));
    }

    if !not_ready.is_empty() {
        return Err(Problem::new(Reason::WaitingForReplicas, message));
    }

    Ok(message)
}

#[cfg(test)]
mod tests {
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    use super::*;
    use crate::controllers::onion_service::{OnionServiceSpec, OnionServiceStatus};
    use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Condition, jiff::Timestamp};
    use kube::core::ObjectMeta;

    #[test]
    fn onion_services_outcome_all_ready_returns_ready() {
        // Arrange
        let onion_services = vec![
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-1\" has 1/1 available replicas.".into(),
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
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(actual, Ok("2 OnionServices: 2 Ready.".into()));
    }

    #[test]
    fn onion_services_outcome_one_ready_returns_ready_in_the_singular() {
        // Arrange
        let onion_services = vec![OnionService {
            metadata: ObjectMeta {
                generation: Some(1),
                name: Some("shop-0".into()),
                ..Default::default()
            },
            spec: OnionServiceSpec::default(),
            status: Some(OnionServiceStatus {
                conditions: vec![Condition {
                    last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                    message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                    observed_generation: Some(1),
                    reason: "Ready".into(),
                    status: "True".into(),
                    type_: "Ready".into(),
                }],
                observed_generation: Some(1),
                ..Default::default()
            }),
        }];

        // Act
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(actual, Ok("1 OnionService: 1 Ready.".into()));
    }

    #[test]
    fn onion_services_outcome_any_stalled_returns_onion_services_stalled() {
        // Arrange
        let onion_services = vec![
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-1\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                        observed_generation: Some(1),
                        reason: "TorrcTemplateInvalid".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    },
                    Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "The torrc template is invalid: template has no line consisting only of %{generated}.".into(),
                        observed_generation: Some(1),
                        reason: "TorrcTemplateInvalid".into(),
                        status: "True".into(),
                        type_: "Stalled".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesStalled,
                "3 OnionServices: 1 Ready, 1 NotReady, 1 Stalled. \"shop-2\": The torrc template is invalid: template has no line consisting only of %{generated}. \"shop-1\": Deployment \"shop-1\" has 0/1 available replicas."
            ))
        );
    }

    #[test]
    fn onion_services_outcome_not_ready_and_none_ready_returns_onion_services_not_ready() {
        // Arrange
        let onion_services = vec![
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-0\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesNotReady,
                "2 OnionServices: 0 Ready, 1 Pending, 1 NotReady. \"shop-0\": Deployment \"shop-0\" has 0/1 available replicas."
            ))
        );
    }

    #[test]
    fn onion_services_outcome_any_pending_returns_onion_services_pending() {
        // Arrange
        let onion_services = vec![
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-1\" has 1/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: None,
            },
        ];

        // Act
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesPending,
                "3 OnionServices: 2 Ready, 1 Pending."
            ))
        );
    }

    #[test]
    fn onion_services_outcome_not_ready_and_some_ready_returns_waiting_for_replicas() {
        // Arrange
        let onion_services = vec![
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-0\" has 1/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Ready".into(),
                        status: "True".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-1\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::WaitingForReplicas,
                "2 OnionServices: 1 Ready, 1 NotReady. \"shop-1\": Deployment \"shop-1\" has 0/1 available replicas."
            ))
        );
    }

    #[test]
    fn onion_services_outcome_more_failing_than_named_returns_and_n_more() {
        // Arrange
        let onion_services = vec![
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-0".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-0\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-1".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-1\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-2".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-2\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
            OnionService {
                metadata: ObjectMeta {
                    generation: Some(1),
                    name: Some("shop-3".into()),
                    ..Default::default()
                },
                spec: OnionServiceSpec::default(),
                status: Some(OnionServiceStatus {
                    conditions: vec![Condition {
                        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
                        message: "Deployment \"shop-3\" has 0/1 available replicas.".into(),
                        observed_generation: Some(1),
                        reason: "Unavailable".into(),
                        status: "False".into(),
                        type_: "Ready".into(),
                    }],
                    observed_generation: Some(1),
                    ..Default::default()
                }),
            },
        ];

        // Act
        let actual = onion_services_outcome(&onion_services);

        // Assert
        assert_eq!(
            actual,
            Err(Problem::new(
                Reason::OnionServicesNotReady,
                "4 OnionServices: 0 Ready, 4 NotReady. \"shop-0\": Deployment \"shop-0\" has 0/1 available replicas. \"shop-1\": Deployment \"shop-1\" has 0/1 available replicas. \"shop-2\": Deployment \"shop-2\" has 0/1 available replicas. and 1 more."
            ))
        );
    }
}
