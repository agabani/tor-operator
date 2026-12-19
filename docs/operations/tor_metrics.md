# Tor Metrics

Each pod can send the metrics of its tor to an OpenTelemetry collector: how many visitors an onion service has, how much traffic, and whether it can be reached. This is off by default, and set for each resource:

```yaml
spec:
  metrics:
    enabled: true
  deployment:
    containers:
      - name: tor-metrics
        env:
          - name: OTEL_EXPORTER_OTLP_ENDPOINT
            value: http://otel-collector.observability:4317
          - name: OTEL_EXPORTER_OTLP_PROTOCOL
            value: grpc
```

On a TorIngress, set both in `spec.onionBalance`, in `spec.onionService`, or in each, as in [this example](../custom_resource_definitions/toringress.md#metrics).

A `tor-metrics` container in the pod reads the metrics from tor and sends them, so no port is opened. It uses about 10 MiB of memory. It takes nothing from the [operator's own settings](opentelemetry.md): every `OTEL_*` option in the [command-line help](../installation/cli_help.md#tor-operator) can be set on it. How often metrics are sent, and delta metrics, are [set the same way](opentelemetry.md#metrics).

## Before you turn it on

- **Keep the collector in your cluster.** To one on the internet, the metrics show which IP address runs an onion service, and how busy it is.
- **The onion address isn't sent.** The metrics have the resource's `tor_operator.resource.kind`, `.namespace` and `.name`, and the pod's `k8s.pod.name`.
- **With an autoscaler** on CPU or memory utilization, give the `tor-metrics` container a resource request too. Without one, Kubernetes can't work out the utilization, and stops scaling.

## Metrics

All names but `tor_operator.tor.up` are tor's own, so some say `relay`, although these pods aren't relays. Some backends add `_total` to the counters without it. If your own [torrc](../templating/torrc.md) adds an onion service, it is counted together with the pod's.

| Metric                                                       | Type    | Attributes                   | Description                                                         |
| ------------------------------------------------------------ | ------- | ---------------------------- | ------------------------------------------------------------------- |
| `tor_operator.tor.up`                                        | gauge   |                              | `1` if tor answers. At `0`, there are no other metrics.             |
| `tor_hs_app_read_bytes_total`                                | counter | `port`                       | Bytes your application sent to visitors.                            |
| `tor_hs_app_write_bytes_total`                               | counter | `port`                       | Bytes visitors sent to your application.                            |
| `tor_hs_intro_established_count`                             | gauge   |                              | Introduction points. At `0`, no new visitor can connect.            |
| `tor_hs_intro_num_total`                                     | counter |                              | Visitors that asked to connect.                                     |
| `tor_hs_intro_rejected_intro_req_count`                      | counter | `reason`                     | Visitors that were turned away.                                     |
| `tor_hs_rdv_num_total`                                       | counter |                              | Circuits made to visitors.                                          |
| `tor_hs_rdv_established_count`                               | gauge   |                              | Circuits to visitors that are open now.                             |
| `tor_hs_rdv_error_count`                                     | counter | `reason`                     | Circuits to visitors that failed.                                   |
| `tor_hs_*_circ_build_time_sum`, `_count`                     | counter |                              | Milliseconds spent building circuits, and how many were built.      |
| `tor_hs_pow_suggested_effort`, `tor_hs_rdv_pow_pqueue_count` | gauge   |                              | State of tor's proof-of-work defense.                               |
| `tor_relay_connections_total`                                | counter | `direction`, `state`, `type` | Connections from a TorProxy's clients.                              |
| `tor_relay_traffic_bytes`                                    | counter | `direction`                  | All of the pod's traffic with the Tor network, including tor's own. |

### Alerts

| Alert when                              | For        | It means                                |
| --------------------------------------- | ---------- | --------------------------------------- |
| `tor_hs_intro_established_count` is `0` | 10 minutes | Nobody new can reach the onion service. |
| `tor_operator.tor.up` is `0`            | 10 minutes | Tor isn't running, or doesn't answer.   |
