use std::collections::BTreeMap;

use super::contains_onion_address;

/// `onion` would give the service's address away to whoever reads the metrics.
const DROPPED_LABELS: [&str; 2] = ["family", "onion"];

#[derive(Debug, PartialEq)]
pub(crate) struct Metric {
    pub description: String,
    pub kind: MetricKind,

    /// The value for each set of labels.
    pub samples: BTreeMap<Vec<(String, String)>, f64>,

    /// Empty for tor's own metrics, whose page doesn't say.
    pub unit: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MetricKind {
    Counter,
    Gauge,
}

/// The metrics about onion services and proxies, by name, from the page that tor serves on its
/// `MetricsPort`. Most of the page is about relays, and the operator runs none.
pub(crate) fn parse_metrics(page: &str) -> BTreeMap<String, Metric> {
    let mut metrics = BTreeMap::<_, Metric>::new();
    let mut description = "";
    let mut kind = MetricKind::Counter;

    for line in page.lines() {
        if let Some(help) = line.strip_prefix("# HELP ") {
            description = help.split_once(' ').map_or("", |(_, text)| text);
        } else if let Some(name_and_kind) = line.strip_prefix("# TYPE ") {
            // A histogram's sum and count are counters.
            kind = if name_and_kind.ends_with(" gauge") {
                MetricKind::Gauge
            } else {
                MetricKind::Counter
            };
        } else if let Some(sample) = Sample::parse(line)
            && sample.is_wanted()
        {
            let labels = sample
                .labels
                .into_iter()
                .filter(|(key, value)| {
                    !DROPPED_LABELS.contains(key) && !contains_onion_address(value)
                })
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            *metrics
                .entry(sample.name.to_string())
                .or_insert_with(|| Metric {
                    description: description.to_string(),
                    kind,
                    samples: BTreeMap::new(),
                    unit: "",
                })
                .samples
                .entry(labels)
                .or_default() += sample.value;
        }
    }

    metrics
}

struct Sample<'a> {
    labels: Vec<(&'a str, &'a str)>,
    name: &'a str,
    value: f64,
}

impl<'a> Sample<'a> {
    /// Parses a line such as `name{key="value"} 1`.
    fn parse(line: &'a str) -> Option<Self> {
        let (series, value) = line.rsplit_once(' ')?;
        let (name, labels) = series.split_once('{').unwrap_or((series, ""));
        Some(Self {
            labels: labels
                .trim_end_matches('}')
                .split(',')
                .filter_map(|label| label.split_once('='))
                .map(|(key, value)| (key, value.trim_matches('"')))
                .collect(),
            name,
            value: value.parse().ok()?,
        })
    }

    fn is_wanted(&self) -> bool {
        match self.name {
            // tor counts the connections of an HTTP tunnel as `Socks` too.
            "tor_relay_connections_total" => {
                self.labels.contains(&("type", "Socks"))
                    && self.labels.contains(&("direction", "received"))
            }
            "tor_relay_traffic_bytes" => true,
            name => name.starts_with("tor_hs_") && !name.ends_with("_bucket"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The samples of the page's metric `name`, with their labels as `key=value`.
    fn samples(page: &str, name: &str) -> Vec<(String, f64)> {
        parse_metrics(page)[name]
            .samples
            .iter()
            .map(|(labels, value)| {
                let labels = labels
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>();
                (labels.join(" "), *value)
            })
            .collect()
    }

    #[test]
    fn parse_metrics_gauge_returns_its_kind_and_description() {
        // Arrange
        let page = r#"
# HELP tor_hs_intro_established_count Total number of established introduction circuit
# TYPE tor_hs_intro_established_count gauge
tor_hs_intro_established_count{onion="a"} 6
"#;

        // Act
        let actual = parse_metrics(page);

        // Assert
        assert_eq!(
            actual,
            BTreeMap::from([(
                "tor_hs_intro_established_count".to_string(),
                Metric {
                    description: "Total number of established introduction circuit".to_string(),
                    kind: MetricKind::Gauge,
                    samples: BTreeMap::from([(vec![], 6.0)]),
                    unit: "",
                }
            )])
        );
    }

    #[test]
    fn parse_metrics_histogram_returns_its_sum_and_count_as_counters() {
        // Arrange
        let page = r#"
# HELP tor_hs_rend_circ_build_time The rendezvous circuit build time in milliseconds
# TYPE tor_hs_rend_circ_build_time histogram
tor_hs_rend_circ_build_time_bucket{onion="a",le="1000.00"} 3
tor_hs_rend_circ_build_time_bucket{onion="a",le="+Inf"} 4
tor_hs_rend_circ_build_time_sum{onion="a"} 1800
tor_hs_rend_circ_build_time_count{onion="a"} 4
"#;

        // Act
        let actual = parse_metrics(page);

        // Assert
        assert_eq!(
            actual
                .iter()
                .map(|(name, metric)| (name.as_str(), metric.kind))
                .collect::<Vec<_>>(),
            [
                ("tor_hs_rend_circ_build_time_count", MetricKind::Counter),
                ("tor_hs_rend_circ_build_time_sum", MetricKind::Counter),
            ]
        );
    }

    #[test]
    fn parse_metrics_onion_address_in_another_label_returns_no_address() {
        // Arrange
        let address = "3evpjb3a5qxaubnzodlxlgn3ccp3achwwwtirgpznnl752oyg2oxekid";
        let page = format!(r#"tor_hs_new{{port="80",service="web:{address}.onion"}} 1"#);

        // Act
        let actual = samples(&page, "tor_hs_new");

        // Assert
        assert_eq!(actual, [("port=80".to_string(), 1.0)]);
    }

    #[test]
    fn parse_metrics_proxy_connections_returns_only_those_from_clients() {
        // Arrange
        let page = r#"
# TYPE tor_relay_connections_total counter
tor_relay_connections_total{type="OR",direction="received",state="created",family="ipv4"} 1
tor_relay_connections_total{type="Socks",direction="initiated",state="created",family="ipv4"} 2
tor_relay_connections_total{type="Socks",direction="received",state="created",family="ipv4"} 4
tor_relay_connections_total{type="Socks",direction="received",state="created",family="ipv6"} 8
"#;

        // Act
        let actual = samples(page, "tor_relay_connections_total");

        // Assert
        assert_eq!(
            actual,
            [(
                "type=Socks direction=received state=created".to_string(),
                12.0
            )]
        );
    }

    #[test]
    fn parse_metrics_relay_metrics_returns_only_traffic() {
        // Arrange
        let page = r#"
# TYPE tor_relay_circuits_total gauge
tor_relay_circuits_total{state="opened"} 160
# TYPE tor_relay_traffic_bytes counter
tor_relay_traffic_bytes{direction="read"} 1
"#;

        // Act
        let actual = parse_metrics(page);

        // Assert
        assert_eq!(
            actual.into_keys().collect::<Vec<_>>(),
            ["tor_relay_traffic_bytes"]
        );
    }

    #[test]
    fn parse_metrics_two_onion_services_returns_sum_without_addresses() {
        // Arrange
        let page = r#"
# TYPE tor_hs_app_read_bytes_total counter
tor_hs_app_read_bytes_total{onion="a",port="80"} 1
tor_hs_app_read_bytes_total{onion="b",port="80"} 2
tor_hs_app_read_bytes_total{onion="b",port="443"} 4
"#;

        // Act
        let actual = samples(page, "tor_hs_app_read_bytes_total");

        // Assert
        assert_eq!(
            actual,
            [("port=443".to_string(), 4.0), ("port=80".to_string(), 3.0)]
        );
    }
}
