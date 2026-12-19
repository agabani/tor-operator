use kube::runtime::reflector::Store;
use opentelemetry::{
    KeyValue,
    metrics::{Counter, Histogram, Meter, MeterProvider as _},
};

use crate::{
    Error,
    kubernetes::{Object, Resource},
};

#[derive(Clone)]
pub struct Metrics {
    kubernetes_api_usage_total: Counter<u64>,
    meter: Meter,
    reconciliation_errors_total: Counter<u64>,
    reconciliations_total: Counter<u64>,
    reconcile_duration_seconds: Histogram<f64>,
}

impl Metrics {
    #[must_use]
    pub fn new(provider: &opentelemetry_sdk::metrics::SdkMeterProvider) -> Self {
        let meter = provider.meter("tor-operator");

        let tor_operator_kubernetes_api_usage_total = meter
            .u64_counter("tor_operator_kubernetes_api_usage_total")
            .with_description("The total number of Kubernetes API requests made.")
            .build();

        let tor_operator_reconciliation_errors_total = meter
            .u64_counter("tor_operator_reconciliation_errors_total")
            .with_description("The total number of reconciliation errors.")
            .build();

        let tor_operator_reconciliations_total = meter
            .u64_counter("tor_operator_reconciliations_total")
            .with_description("The total number of reconciliations.")
            .build();

        let tor_operator_reconcile_duration_seconds = meter
            .f64_histogram("tor_operator_reconcile_duration_seconds")
            .with_description("The reconcile duration in seconds.")
            .with_unit("s")
            .build();

        Self {
            kubernetes_api_usage_total: tor_operator_kubernetes_api_usage_total,
            meter,
            reconciliation_errors_total: tor_operator_reconciliation_errors_total,
            reconciliations_total: tor_operator_reconciliations_total,
            reconcile_duration_seconds: tor_operator_reconcile_duration_seconds,
        }
    }

    #[must_use]
    pub fn count_and_measure(&self, controller: &'static str) -> ControllerTimer {
        self.reconciliations_total
            .add(1, &[KeyValue::new("controller", controller)]);
        ControllerTimer {
            start: std::time::Instant::now(),
            metric: self.reconcile_duration_seconds.clone(),
            controller,
        }
    }

    pub fn observe_conditions<O>(&self, store: Store<O>)
    where
        O: Object + Clone + Send + Sync + 'static,
    {
        self.meter
            .u64_observable_gauge("tor_operator_resource_condition")
            .with_description("The conditions currently present on each resource.")
            .with_callback(move |observer| {
                for object in store.state() {
                    for condition in object.conditions() {
                        observer.observe(
                            1,
                            &[
                                KeyValue::new("kind", O::kind(&())),
                                KeyValue::new("name", object.name_any()),
                                KeyValue::new("namespace", object.namespace().unwrap_or_default()),
                                KeyValue::new("status", condition.status.clone()),
                                KeyValue::new("type", condition.type_.clone()),
                            ],
                        );
                    }
                }
            })
            .build();
    }

    pub fn reconcile_failure(&self, controller: &'static str, error: &Error) {
        let error = match error {
            Error::Kube(_) => "kube",
            Error::MissingConfiguration(_) => "missing configuration",
            Error::MissingObjectKey(_) => "missing object key",
            Error::OtlpExporter(_) => "otlp exporter",
            Error::NameConflict(_) => "name conflict",
            Error::SyncInvariantViolated(_) => "sync invariant violated",
            Error::TooManyOnionServices(_) => "too many onion services",
            Error::UnsupportedOtlpProtocol(_) => "unsupported otlp protocol",
        };
        self.reconciliation_errors_total.add(
            1,
            &[
                KeyValue::new("controller", controller),
                KeyValue::new("error", error),
            ],
        );
    }

    pub fn kubernetes_api_usage_count<R>(&self, verb: &'static str)
    where
        R: Resource,
    {
        self.kubernetes_api_usage_total.add(
            1,
            &[
                KeyValue::new("kind", R::kind(&())),
                KeyValue::new("group", R::group(&())),
                KeyValue::new("verb", verb),
                KeyValue::new("version", R::version(&())),
            ],
        );
    }
}

pub struct ControllerTimer {
    start: std::time::Instant,
    metric: Histogram<f64>,
    controller: &'static str,
}

impl Drop for ControllerTimer {
    fn drop(&mut self) {
        self.metric.record(
            self.start.elapsed().as_secs_f64(),
            &[KeyValue::new("controller", self.controller)],
        );
    }
}
