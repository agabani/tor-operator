use std::time::Duration;

use kube::runtime::reflector::Store;
use opentelemetry::{
    KeyValue,
    metrics::{Counter, Histogram, Meter, MeterProvider as _},
};

use super::{attribute, scope};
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

#[derive(Clone)]
pub struct Metrics {
    kubernetes_request_duration: Histogram<f64>,
    meter: Meter,
    reconcile_duration: Histogram<f64>,
    watch_errors: Counter<u64>,
}

impl Metrics {
    #[must_use]
    pub fn new(provider: &opentelemetry_sdk::metrics::SdkMeterProvider) -> Self {
        let meter = provider.meter_with_scope(scope());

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

        Self {
            kubernetes_request_duration,
            meter,
            reconcile_duration,
            watch_errors,
        }
    }

    pub(crate) fn observe_conditions<O>(&self, store: Store<O>)
    where
        O: Object + KubernetesResource + Clone + Send + Sync + 'static,
    {
        self.meter
            .u64_observable_gauge("tor_operator.resource.condition")
            .with_description("The conditions currently present on each resource.")
            .with_unit("1")
            .with_callback(move |observer| {
                for object in store.state() {
                    for condition in object.conditions() {
                        observer.observe(
                            1,
                            &[
                                KeyValue::new(CONDITION_REASON, condition.reason.clone()),
                                KeyValue::new(CONDITION_STATUS, condition.status.clone()),
                                KeyValue::new(CONDITION_TYPE, condition.type_.clone()),
                                KeyValue::new(attribute::RESOURCE_KIND, O::kind(&())),
                                KeyValue::new(attribute::RESOURCE_NAME, object.name_any()),
                                KeyValue::new(
                                    attribute::RESOURCE_NAMESPACE,
                                    object.namespace().unwrap_or_default(),
                                ),
                            ],
                        );
                    }
                }
            })
            .build();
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
    use opentelemetry_sdk::metrics::{
        InMemoryMetricExporter, PeriodicReader, SdkMeterProvider,
        data::{AggregatedMetrics, Metric, MetricData, ResourceMetrics, ScopeMetrics},
    };

    use super::*;
    use crate::{
        controllers::onion_key::{OnionKey, OnionKeySpec, OnionKeySpecSecret, OnionKeyStatus},
        kubernetes::condition,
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
                metrics: Metrics::new(&provider),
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
    fn observe_conditions_returns_a_series_per_condition() {
        // Arrange
        let test = TestMetrics::new();
        let (reader, mut writer) = store();
        writer.apply_watcher_event(&Event::Apply(OnionKey {
            status: Some(OnionKeyStatus {
                conditions: vec![
                    condition("Ready", "False", "SecretNotFound", ""),
                    condition("Stalled", "True", "SecretNotFound", ""),
                ],
                ..Default::default()
            }),
            ..onion_key()
        }));

        // Act
        test.metrics.observe_conditions(reader);

        // Assert
        let resource = "tor_operator.resource.kind=OnionKey tor_operator.resource.name=web tor_operator.resource.namespace=shop";
        assert_eq!(
            test.series("tor_operator.resource.condition"),
            [
                format!(
                    "tor_operator.condition.reason=SecretNotFound tor_operator.condition.status=False tor_operator.condition.type=Ready {resource} 1"
                ),
                format!(
                    "tor_operator.condition.reason=SecretNotFound tor_operator.condition.status=True tor_operator.condition.type=Stalled {resource} 1"
                ),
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

        // Assert
        assert_eq!(
            test.series("tor_operator.reconcile.duration"),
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

        // Assert
        assert_eq!(
            test.series("tor_operator.kubernetes.request.duration"),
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

        // Assert
        assert_eq!(
            test.series("tor_operator.watch.errors"),
            ["tor_operator.resource.kind=OnionKey 0"]
        );
    }
}
