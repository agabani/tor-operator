use std::{collections::BTreeMap, io, path::Path};

use k8s_openapi::jiff::{SignedDuration, civil::DateTime};
use serde::Deserialize;

use super::{Metric, MetricKind};

const ONION_SERVICE_INDEX: &str = "tor_operator.onion_balance.onion_service.index";

/// What Onion Balance answers on its status socket. It also holds the onion addresses, which would
/// give the service away to whoever reads the metrics.
#[derive(Deserialize)]
struct Status {
    services: Vec<Service>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Service {
    instances: Vec<Instance>,
    publish_attempt_first_descriptor: Option<DateTime>,
    publish_attempt_second_descriptor: Option<DateTime>,
}

/// An `OnionService`, without the number and time until Onion Balance receives its descriptor.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Instance {
    descriptor_received: Option<DateTime>,
    #[serde(default)]
    intro_points_num: u32,
}

/// The metrics, by name, from Onion Balance's `status` at `now`, in UTC.
pub(crate) fn parse_onionbalance_status(
    status: &str,
    now: DateTime,
) -> serde_json::Result<BTreeMap<String, Metric>> {
    let Status { services } = serde_json::from_str(status)?;
    let age = |time: DateTime| now.duration_since(time).as_secs_f64();

    let mut descriptor_ages = BTreeMap::new();
    let mut introduction_points = BTreeMap::new();
    let instances = services.iter().flat_map(|service| &service.instances);
    for (index, instance) in instances.enumerate() {
        let labels = vec![(ONION_SERVICE_INDEX.to_string(), index.to_string())];
        introduction_points.insert(labels.clone(), instance.intro_points_num.into());
        if let Some(received) = instance.descriptor_received {
            descriptor_ages.insert(labels, age(received));
        }
    }

    // Visitors use either descriptor, depending on their clock, so the oldest one counts.
    let publish_attempt_age = services
        .iter()
        .flat_map(|service| {
            [
                service.publish_attempt_first_descriptor,
                service.publish_attempt_second_descriptor,
            ]
        })
        .flatten()
        .min()
        .map(|attempted| (vec![], age(attempted)));

    Ok(BTreeMap::from([
        gauge(
            "tor_operator.onion_balance.onion_service.descriptor.age",
            "Time since Onion Balance last received the descriptor of an OnionService.",
            "s",
            descriptor_ages,
        ),
        gauge(
            "tor_operator.onion_balance.onion_service.introduction_points",
            "Introduction points in the last descriptor of an OnionService.",
            "{introduction_point}",
            introduction_points,
        ),
        gauge(
            "tor_operator.onion_balance.publish_attempt.age",
            "Time since Onion Balance last tried to publish the onion address.",
            "s",
            publish_attempt_age.into_iter().collect(),
        ),
    ]))
}

/// The time since Onion Balance last received the descriptor of any `OnionService`, from its
/// `status` at `now`, in UTC, or nothing before the first.
pub(crate) fn newest_descriptor_age(
    status: &str,
    now: DateTime,
) -> serde_json::Result<Option<SignedDuration>> {
    let Status { services } = serde_json::from_str(status)?;
    Ok(services
        .iter()
        .flat_map(|service| &service.instances)
        .filter_map(|instance| instance.descriptor_received)
        .max()
        .map(|received| now.duration_since(received)))
}

/// Reads what Onion Balance answers on its status `socket`.
#[cfg(unix)]
pub(crate) async fn get_onionbalance_status(socket: &Path) -> io::Result<String> {
    use tokio::io::AsyncReadExt as _;

    let mut status = String::new();
    tokio::net::UnixStream::connect(socket)
        .await?
        .read_to_string(&mut status)
        .await?;
    Ok(status)
}

#[cfg(not(unix))]
pub(crate) fn get_onionbalance_status(
    _: &Path,
) -> impl Future<Output = io::Result<String>> + use<> {
    std::future::ready(Err(io::ErrorKind::Unsupported.into()))
}

fn gauge(
    name: &str,
    description: &str,
    unit: &'static str,
    samples: BTreeMap<Vec<(String, String)>, f64>,
) -> (String, Metric) {
    let metric = Metric {
        description: description.to_string(),
        kind: MetricKind::Gauge,
        samples,
        unit,
    };
    (name.to_string(), metric)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: DateTime = DateTime::constant(2026, 12, 19, 21, 31, 0, 0);

    const STATUS: &str = r#"{"services": [{
        "instances": [
            {"descriptorReceived": "2026-12-19 21:28:00", "introPointsNum": 3},
            {"onionAddress": "a.onion", "received": null},
            {"descriptorReceived": "2026-12-19 21:30:00", "introPointsNum": 3}
        ],
        "publishAttemptFirstDescriptor": null,
        "publishAttemptSecondDescriptor": null
    }]}"#;

    /// The samples of each metric, as `index=value`.
    fn samples(status: &str) -> Vec<(String, Vec<String>)> {
        parse_onionbalance_status(status, NOW)
            .unwrap()
            .into_iter()
            .map(|(name, metric)| {
                let samples = metric.samples.iter().map(|(labels, value)| {
                    let labels = labels.iter().map(|(_, index)| format!("{index}="));
                    format!("{}{value}", labels.collect::<String>())
                });
                let name = name.trim_start_matches("tor_operator.onion_balance.");
                (name.to_string(), samples.collect())
            })
            .collect()
    }

    #[test]
    fn newest_descriptor_age_new_returns_nothing() {
        // Arrange
        let status =
            r#"{"services": [{"instances": [{"onionAddress": "a.onion", "received": null}]}]}"#;

        // Act
        let actual = newest_descriptor_age(status, NOW).unwrap();

        // Assert
        assert_eq!(actual, None);
    }

    #[test]
    fn newest_descriptor_age_received_returns_the_age_of_the_newest() {
        // Act
        let actual = newest_descriptor_age(STATUS, NOW).unwrap();

        // Assert
        assert_eq!(actual, Some(SignedDuration::from_secs(60)));
    }

    #[test]
    fn parse_onionbalance_status_new_returns_no_introduction_points_or_ages() {
        // Arrange
        let status = r#"{"services": [{
            "instances": [{"onionAddress": "a.onion", "received": null}],
            "onionAddress": "b.onion",
            "publishAttemptFirstDescriptor": null,
            "publishAttemptSecondDescriptor": null
        }]}"#;

        // Act
        let actual = samples(status);

        // Assert
        assert_eq!(
            actual,
            [
                ("onion_service.descriptor.age".to_string(), vec![]),
                (
                    "onion_service.introduction_points".to_string(),
                    vec!["0=0".to_string()]
                ),
                ("publish_attempt.age".to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn parse_onionbalance_status_published_returns_metrics_without_addresses() {
        // Arrange
        let status = r#"{"services": [{
            "instances": [
                {
                    "descriptorReceived": "2026-12-19 21:30:33",
                    "introPointsNum": 3,
                    "introSetModified": "2026-12-19 21:24:23",
                    "onionAddress": "a.onion"
                },
                {
                    "descriptorReceived": "2026-12-18 21:31:00",
                    "introPointsNum": 2,
                    "introSetModified": "2026-12-18 21:24:23",
                    "onionAddress": "b.onion"
                }
            ],
            "onionAddress": "c.onion",
            "publishAttemptFirstDescriptor": "2026-12-19 21:30:34",
            "publishAttemptSecondDescriptor": "2026-12-19 21:29:00"
        }]}"#;

        // Act
        let actual = samples(status);

        // Assert
        assert_eq!(
            actual,
            [
                (
                    "onion_service.descriptor.age".to_string(),
                    vec!["0=27".to_string(), "1=86400".to_string()]
                ),
                (
                    "onion_service.introduction_points".to_string(),
                    vec!["0=3".to_string(), "1=2".to_string()]
                ),
                ("publish_attempt.age".to_string(), vec!["120".to_string()]),
            ]
        );
    }
}
