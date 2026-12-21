# OpenTelemetry

This page is about the operator itself. For the tor that it runs in each pod, see [Tor Metrics](tor_metrics.md).

The operator exports no telemetry until you choose exporters. To send logs, metrics and traces to an OpenTelemetry collector, set the [Helm values](../installation/helm.md#values):

```yaml
env:
  OTEL_EXPORTER_OTLP_ENDPOINT:
    value: http://otel-collector.observability:4317
  OTEL_EXPORTER_OTLP_PROTOCOL:
    value: grpc
  OTEL_LOGS_EXPORTER:
    value: otlp
  OTEL_METRICS_EXPORTER:
    value: otlp
  OTEL_TRACES_EXPORTER:
    value: otlp
```

Each `OTEL_*_EXPORTER` takes `otlp`, `console` or `none`, or several separated by commas. Without an endpoint and a protocol, the operator sends to `http://localhost:4318` with `http/protobuf`. It reads the other variables of the [OpenTelemetry specification](https://opentelemetry.io/docs/specs/otel/protocol/exporter/), such as per-signal endpoints, headers and compression.

## Metrics

| Metric                                     | Type      | Attributes                                                                                   | Description                                                   |
| ------------------------------------------ | --------- | -------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| `tor_operator.kubernetes.request.duration` | histogram | `error.type`, `tor_operator.kubernetes.verb`, `tor_operator.object.kind`                     | How long requests to the Kubernetes API took, except watches. |
| `tor_operator.reconcile.duration`          | histogram | `error.type`, `tor_operator.resource.kind`                                                   | How long reconciles took.                                     |
| `tor_operator.resource.condition`          | gauge     | `tor_operator.condition.{reason,status,type}`, `tor_operator.resource.{kind,name,namespace}` | The conditions currently present on each resource.            |
| `tor_operator.watch.errors`                | counter   | `tor_operator.resource.kind`                                                                 | Errors while watching the Kubernetes API for changes.         |

Durations are in seconds. `error.type` is there only after a failure: for a request that the Kubernetes API rejected, it is the status code, such as `403`, and `timeout` if the API did not answer within 30 seconds. Some backends change the names: Prometheus shows `tor_operator_reconcile_duration_seconds`.

Metrics are sent every 60 seconds. `OTEL_METRIC_EXPORT_INTERVAL` changes that, in milliseconds. If your backend accepts only delta metrics, as Dynatrace does, set `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE` to `delta`.

### Alerts

`tor_operator.resource.condition` has the value `1` for each [condition](status_conditions.md) a resource has: `Ready`, and `Reconciling` or `Stalled` when present.

| Alert when                                                                             | For        | It means                                       |
| -------------------------------------------------------------------------------------- | ---------- | ---------------------------------------------- |
| `tor_operator.resource.condition` is `1` with the type `Stalled` and the status `True` | 1 minute   | A resource needs you to fix something.         |
| `tor_operator.resource.condition` is `1` with the type `Ready` and the status `False`  | 10 minutes | A resource is not working.                     |
| `tor_operator.watch.errors` increases                                                  | 10 minutes | The operator misses changes to your resources. |

## Traces

A trace shows where the time of one reconcile went, and which request failed:

| Span                                                         | Covers                                                                |
| ------------------------------------------------------------ | --------------------------------------------------------------------- |
| `reconcile <kind>`                                           | One reconcile of a resource.                                          |
| `apply <kind>`                                               | Creating, updating and reading the objects of one kind that it needs. |
| `get <kind>`, `list <kind>`, `patch <kind>`, `delete <kind>` | One request to the Kubernetes API.                                    |

`tor_operator.resource.kind`, `.namespace` and `.name` on the `reconcile` span say which resource it is. The span around it has `object.reason`: what triggered the reconcile. A span that failed has an `error.type`, such as `403`.

A resource that waits for something is reconciled every 5 seconds. To keep only some of the traces, such as 10%:

```yaml
env:
  OTEL_TRACES_SAMPLER:
    value: parentbased_traceidratio
  OTEL_TRACES_SAMPLER_ARG:
    value: "0.1"
```

`RUST_LOG` changes which [logs](logs.md) are sent, but not the traces.
