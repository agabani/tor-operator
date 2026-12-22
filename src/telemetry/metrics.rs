use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::runtime::reflector::Store;
use opentelemetry::{
    KeyValue,
    metrics::{Counter, Histogram, Meter},
};

use super::attribute;
use crate::{
    Error,
    kubernetes::{KubernetesResource, Object},
};

const CONDITION_REASON: &str = "tor_operator.condition.reason";
const CONDITION_STATUS: &str = "tor_operator.condition.status";
const CONDITION_TYPE: &str = "tor_operator.condition.type";
const KUBERNETES_VERB: &str = "tor_operator.kubernetes.verb";

/// In seconds: a request takes milliseconds, and a slow reconcile can take a minute.
const DURATION_BOUNDARIES: [f64; 13] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0,
];

/// The kind and conditions of each resource one controller has seen.
type Conditions = Box<dyn Fn() -> Vec<(String, Vec<Condition>)> + Send + Sync>;

#[derive(Clone)]
pub struct Metrics {
    /// Of every controller in every scope, which one gauge counts together.
    conditions: Arc<Mutex<Vec<Conditions>>>,
    kubernetes_request_duration: Histogram<f64>,
    reconcile_duration: Histogram<f64>,
    watch_errors: Counter<u64>,
}

impl Metrics {
    #[must_use]
    pub fn new(meter: &Meter) -> Self {
        let kubernetes_request_duration = meter
            .f64_histogram("tor_operator.kubernetes.request.duration")
            .with_boundaries(DURATION_BOUNDARIES.into())
            .with_description("How long requests to the Kubernetes API took, except watches.")
            .with_unit("s")
            .build();

        let reconcile_duration = meter
            .f64_histogram("tor_operator.reconcile.duration")
            .with_boundaries(DURATION_BOUNDARIES.into())
            .with_description("How long reconciles took.")
            .with_unit("s")
            .build();

        let watch_errors = meter
            .u64_counter("tor_operator.watch.errors")
            .with_description("Errors while watching the Kubernetes API for changes.")
            .with_unit("{error}")
            .build();

        let conditions = Arc::<Mutex<Vec<Conditions>>>::default();
        let sources = Arc::clone(&conditions);
        meter
            .u64_observable_gauge("tor_operator.resource.condition")
            .with_description("The number of resources with each condition.")
            .with_unit("{resource}")
            .with_callback(move |observer| {
                let mut counts = BTreeMap::<_, u64>::new();
                for source in sources
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                {
                    for (kind, conditions) in source() {
                        for condition in conditions {
                            let key = (
                                condition.reason,
                                condition.status,
                                condition.type_,
                                kind.clone(),
                            );
                            *counts.entry(key).or_default() += 1;
                        }
                    }
                }
                for ((reason, status, type_, kind), count) in counts {
                    observer.observe(
                        count,
                        &[
                            KeyValue::new(CONDITION_REASON, reason),
                            KeyValue::new(CONDITION_STATUS, status),
                            KeyValue::new(CONDITION_TYPE, type_),
                            KeyValue::new(attribute::RESOURCE_KIND, kind),
                        ],
                    );
                }
            })
            .build();

        Self {
            conditions,
            kubernetes_request_duration,
            reconcile_duration,
            watch_errors,
        }
    }

    /// Counts the conditions of the resources in `store`.
    pub(crate) fn observe_conditions<O>(&self, store: Store<O>)
    where
        O: Object + KubernetesResource + Clone + Send + Sync + 'static,
    {
        let conditions: Conditions = Box::new(move || {
            store
                .state()
                .iter()
                .map(|object| (O::kind(&()).into_owned(), object.conditions().to_vec()))
                .collect()
        });
        self.conditions
            .lock()
            .expect("no holder panics")
            .push(conditions);
    }

    pub(crate) fn record_reconcile<O>(&self, duration: Duration, error: Option<&Error>)
    where
        O: KubernetesResource,
    {
        let mut attributes = vec![KeyValue::new(attribute::RESOURCE_KIND, O::kind(&()))];
        attributes.extend(error.map(error_type));
        self.reconcile_duration
            .record(duration.as_secs_f64(), &attributes);
    }

    pub(crate) fn record_request<R>(
        &self,
        verb: &'static str,
        duration: Duration,
        error: Option<&Error>,
    ) where
        R: KubernetesResource,
    {
        let mut attributes = vec![
            KeyValue::new(KUBERNETES_VERB, verb),
            KeyValue::new(attribute::OBJECT_KIND, R::kind(&())),
        ];
        attributes.extend(error.map(error_type));
        self.kubernetes_request_duration
            .record(duration.as_secs_f64(), &attributes);
    }

    /// With a `count` of 0, the metric exists before the first error, so that error is an increase.
    pub(crate) fn record_watch_errors<O>(&self, count: u64)
    where
        O: KubernetesResource,
    {
        self.watch_errors.add(
            count,
            &[KeyValue::new(attribute::RESOURCE_KIND, O::kind(&()))],
        );
    }
}

fn error_type(error: &Error) -> KeyValue {
    KeyValue::new(attribute::ERROR_TYPE, error.error_type())
}

#[cfg(test)]
pub(crate) mod tests {
    use kube::{
        core::ObjectMeta,
        runtime::{reflector::store, watcher::Event},
    };
    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::metrics::{
        InMemoryMetricExporter, PeriodicReader, SdkMeterProvider,
        data::{AggregatedMetrics, Metric, MetricData, ResourceMetrics, ScopeMetrics},
    };

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret, OnionKeyStatus},
        kubernetes::condition,
        telemetry::scope,
    };

    /// Metrics that a test can read back.
    pub(crate) struct TestMetrics {
        exporter: InMemoryMetricExporter,
        pub(crate) metrics: Metrics,
        pub(crate) provider: SdkMeterProvider,
    }

    impl TestMetrics {
        pub(crate) fn new() -> Self {
            let exporter = InMemoryMetricExporter::default();
            let provider = SdkMeterProvider::builder()
                .with_reader(PeriodicReader::builder(exporter.clone()).build())
                .build();
            Self {
                exporter,
                metrics: Metrics::new(&provider.meter_with_scope(scope())),
                provider,
            }
        }

        /// The attributes and value of each series of the metric. A histogram's value is its count.
        pub(crate) fn series(&self, name: &str) -> Vec<String> {
            self.read(name, |metric| match metric.data() {
                AggregatedMetrics::F64(data) => series(data),
                AggregatedMetrics::I64(data) => series(data),
                AggregatedMetrics::U64(data) => series(data),
            })
            .unwrap_or_default()
        }

        fn read<T>(&self, name: &str, read: impl Fn(&Metric) -> T) -> Option<T> {
            self.exporter.reset();
            self.provider.force_flush().unwrap();
            self.exporter
                .get_finished_metrics()
                .unwrap()
                .iter()
                .flat_map(ResourceMetrics::scope_metrics)
                .flat_map(ScopeMetrics::metrics)
                .find(|metric| metric.name() == name)
                .map(read)
        }
    }

    fn series<T: Copy + ToString>(data: &MetricData<T>) -> Vec<String> {
        let mut series: Vec<_> = match data {
            MetricData::ExponentialHistogram(_) => Vec::new(),
            MetricData::Gauge(data) => data
                .data_points()
                .map(|point| line(point.attributes(), &point.value()))
                .collect(),
            MetricData::Histogram(data) => data
                .data_points()
                .map(|point| line(point.attributes(), &point.count()))
                .collect(),
            MetricData::Sum(data) => data
                .data_points()
                .map(|point| line(point.attributes(), &point.value()))
                .collect(),
        };
        series.sort();
        series
    }

    fn line<'a>(attributes: impl Iterator<Item = &'a KeyValue>, value: &impl ToString) -> String {
        let mut line: Vec<_> = attributes
            .map(|attribute| format!("{}={}", attribute.key, attribute.value))
            .collect();
        line.sort();
        line.push(value.to_string());
        line.join(" ")
    }

    fn onion_key() -> OnionKey {
        OnionKey {
            metadata: ObjectMeta {
                name: Some("web".into()),
                namespace: Some("shop".into()),
                ..Default::default()
            },
            spec: OnionKeySpec {
                auto_generate: false,
                secret: OnionKeySpecSecret {
                    annotations: None,
                    labels: None,
                    name: "web-key".into(),
                },
            },
            status: None,
        }
    }

    #[test]
    fn observe_conditions_returns_the_resources_with_each_condition() {
        // Arrange
        let test = TestMetrics::new();
        let (reader, mut writer) = store();
        for (name, status, reason) in [
            ("web", "False", "SecretNotFound"),
            ("api", "False", "SecretNotFound"),
            ("shop", "True", "Ready"),
        ] {
            writer.apply_watcher_event(&Event::Apply(OnionKey {
                metadata: ObjectMeta {
                    name: Some(name.into()),
                    ..onion_key().metadata
                },
                status: Some(OnionKeyStatus {
                    conditions: vec![condition("Ready", status, reason, "")],
                    ..Default::default()
                }),
                ..onion_key()
            }));
        }

        // Act
        test.metrics.observe_conditions(reader);
        let actual = test.series("tor_operator.resource.condition");

        // Assert
        assert_eq!(
            actual,
            [
                "tor_operator.condition.reason=Ready tor_operator.condition.status=True tor_operator.condition.type=Ready tor_operator.resource.kind=OnionKey 1",
                "tor_operator.condition.reason=SecretNotFound tor_operator.condition.status=False tor_operator.condition.type=Ready tor_operator.resource.kind=OnionKey 2",
            ]
        );
    }

    #[test]
    fn observe_conditions_stores_of_two_scopes_returns_them_counted_together() {
        // Arrange
        let test = TestMetrics::new();
        for namespace in ["shop", "blog"] {
            let (reader, mut writer) = store();
            writer.apply_watcher_event(&Event::Apply(OnionKey {
                metadata: ObjectMeta {
                    namespace: Some(namespace.into()),
                    ..onion_key().metadata
                },
                status: Some(OnionKeyStatus {
                    conditions: vec![condition("Ready", "True", "Ready", "")],
                    ..Default::default()
                }),
                ..onion_key()
            }));
            test.metrics.observe_conditions(reader);
        }

        // Act
        let actual = test.series("tor_operator.resource.condition");

        // Assert
        assert_eq!(
            actual,
            [
                "tor_operator.condition.reason=Ready tor_operator.condition.status=True tor_operator.condition.type=Ready tor_operator.resource.kind=OnionKey 2"
            ]
        );
    }

    #[test]
    fn record_reconcile_error_returns_its_type() {
        // Arrange
        let test = TestMetrics::new();
        let error = Error::NameConflict("web".into());

        // Act
        test.metrics
            .record_reconcile::<OnionKey>(Duration::ZERO, Some(&error));
        let actual = test.series("tor_operator.reconcile.duration");

        // Assert
        assert_eq!(
            actual,
            ["error.type=name_conflict tor_operator.resource.kind=OnionKey 1"]
        );
    }

    #[test]
    fn record_reconcile_milliseconds_returns_them_told_apart() {
        // Arrange
        let test = TestMetrics::new();

        // Act
        test.metrics
            .record_reconcile::<OnionKey>(Duration::from_millis(20), None);

        // Assert
        let actual = test.read("tor_operator.reconcile.duration", |metric| {
            let AggregatedMetrics::F64(MetricData::Histogram(data)) = metric.data() else {
                panic!("expected a histogram, got {metric:?}");
            };
            let point = data.data_points().next().unwrap();
            point
                .bounds()
                .zip(point.bucket_counts())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            actual.unwrap()[..4],
            [(0.005, 0), (0.01, 0), (0.025, 1), (0.05, 0)]
        );
    }

    #[test]
    fn record_request_error_returns_its_type() {
        // Arrange
        let test = TestMetrics::new();
        let error = Error::Kube(kube::Error::TlsRequired);

        // Act
        test.metrics
            .record_request::<OnionKey>("get", Duration::ZERO, Some(&error));
        let actual = test.series("tor_operator.kubernetes.request.duration");

        // Assert
        assert_eq!(
            actual,
            [
                "error.type=kubernetes_client tor_operator.kubernetes.verb=get tor_operator.object.kind=OnionKey 1"
            ]
        );
    }

    #[test]
    fn record_watch_errors_none_returns_zero() {
        // Arrange
        let test = TestMetrics::new();

        // Act
        test.metrics.record_watch_errors::<OnionKey>(0);
        let actual = test.series("tor_operator.watch.errors");

        // Assert
        assert_eq!(actual, ["tor_operator.resource.kind=OnionKey 0"]);
    }
}
