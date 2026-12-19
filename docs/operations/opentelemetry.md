# OpenTelemetry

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

Every `OTEL_*` option, such as per-signal endpoints, headers and compression, is in the [command-line help](../installation/cli_help.md#tor-operator).

## Metrics

| Metric                                     | Type      | Attributes                                    | Description                                        |
| ------------------------------------------ | --------- | --------------------------------------------- | -------------------------------------------------- |
| `tor_operator_kubernetes_api_usage_total`  | counter   | `group`, `kind`, `verb`, `version`            | The total number of Kubernetes API requests made.  |
| `tor_operator_reconcile_duration_seconds`  | histogram | `controller`                                  | The reconcile duration in seconds.                 |
| `tor_operator_reconciliation_errors_total` | counter   | `controller`, `error`                         | The total number of reconciliation errors.         |
| `tor_operator_reconciliations_total`       | counter   | `controller`                                  | The total number of reconciliations.               |
| `tor_operator_resource_condition`          | gauge     | `kind`, `name`, `namespace`, `status`, `type` | The conditions currently present on each resource. |

`controller` is one of `onion-balance`, `onion-key`, `onion-service`, `tor-ingress` or `tor-proxy`. Your metrics backend may add a suffix, such as `_total`, to these names.

### Resource conditions

`tor_operator_resource_condition` has the value `1` for each [condition](status_conditions.md) a resource has: `Ready`, and `Reconciling` or `Stalled` when present. The reason is not an attribute; it is in the resource's status and events.

Example alerts, for Prometheus:

```yaml
- alert: TorResourceStalled
  expr: tor_operator_resource_condition{type="Stalled", status="True"} == 1
  for: 1m
- alert: TorResourceNotReady
  expr: tor_operator_resource_condition{type="Ready", status="False"} == 1
  for: 10m
```

## Traces

A trace shows where the time of one reconcile went, and which request failed:

| Span                                                         | Covers                                                                |
| ------------------------------------------------------------ | --------------------------------------------------------------------- |
| `reconcile <kind>`                                           | One reconcile of a resource.                                          |
| `apply <kind>`                                               | Creating, updating and reading the objects of one kind that it needs. |
| `get <kind>`, `list <kind>`, `patch <kind>`, `delete <kind>` | One request to the Kubernetes API.                                    |

`tor_operator.resource.kind`, `.namespace` and `.name` on the `reconcile` span say which resource it is. A span that failed has an `error.type`, such as `403`.

A resource that waits for something is reconciled every 5 seconds. To keep only some of the traces, such as 10%:

```yaml
env:
  OTEL_TRACES_SAMPLER:
    value: parentbased_traceidratio
  OTEL_TRACES_SAMPLER_ARG:
    value: "0.1"
```
