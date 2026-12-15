# OpenTelemetry

OpenTelemetry is configured through the [`--otel-*` CLI options](../installation/cli.md#options), [`OTEL_* environment variables`](../installation/cli.md#options) or the [`env` helm chart values](../installation/helm.md#values).

## Metrics

| Metric                                     | Type      | Attributes                                    | Description                                        |
| ------------------------------------------ | --------- | --------------------------------------------- | -------------------------------------------------- |
| `tor_operator_kubernetes_api_usage_total`  | counter   | `group`, `kind`, `verb`, `version`            | The total number of Kubernetes API requests made.  |
| `tor_operator_reconcile_duration_seconds`  | histogram | `controller`                                  | The reconcile duration in seconds.                 |
| `tor_operator_reconciliation_errors_total` | counter   | `controller`, `error`                         | The total number of reconciliation errors.         |
| `tor_operator_reconciliations_total`       | counter   | `controller`                                  | The total number of reconciliations.               |
| `tor_operator_resource_condition`          | gauge     | `kind`, `name`, `namespace`, `status`, `type` | The conditions currently present on each resource. |

`controller` is one of `onion-balance`, `onion-key`, `onion-service`, `tor-ingress` or `tor-proxy`.

### Resource conditions

`tor_operator_resource_condition` has the value `1` for each condition currently present on each `OnionBalance`, `OnionKey`, `OnionService`, `TorIngress` and `TorProxy`:

- `type` is `Ready`, `Reconciling` or `Stalled`, and `status` is `True`, `False` or `Unknown`.
- Each resource has at most two series: `Ready`, plus `Reconciling` or `Stalled` when present.
- It is read from the operator's cache, so it makes no extra Kubernetes API requests, and the series of a deleted resource stop.
- The condition's reason is not an attribute. It is in the resource's status and in its events.

Example alerts, in PromQL for an OTLP to Prometheus-compatible backend:

```yaml
- alert: TorResourceStalled
  expr: tor_operator_resource_condition{type="Stalled", status="True"} == 1
  for: 1m
- alert: TorResourceNotReady
  expr: tor_operator_resource_condition{type="Ready", status="False"} == 1
  for: 10m
```

## Examples

### Logs

![logs](opentelemetry_logs.png)

### Metrics

![metrics](opentelemetry_metrics.png)

### Tracing

![tracing](opentelemetry_tracing.png)
