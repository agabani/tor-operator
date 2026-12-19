# Health Checks

The `tor` container's probes ask tor whether it is healthy over its [control socket](../templating/control_socket.md):

| Probe     | Checks                            | Fails after                 | Then                                                   |
| --------- | --------------------------------- | --------------------------- | ------------------------------------------------------ |
| Readiness | tor has bootstrapped              | 3 failed checks, about 30 s | The pod leaves the Service until tor has bootstrapped. |
| Liveness  | tor answers on its control socket | 6 failed checks, about 60 s | The `tor` container is restarted.                      |

A Tor network outage therefore takes pods out of the Service without restarting them.

A failed check says why, for example `tor is bootstrapping: 45% (loading_descriptors): Loading relay descriptors` or `tor did not answer GETINFO in time`. `kubectl describe pod` shows it in the pod's events.

## Your own probes

A `livenessProbe` or `readinessProbe` set on the `tor` container in `spec.deployment.containers` changes the operator's: the operator fills in its check, and any timing you leave unset. For example, to restart tor only after about 2 minutes of failed checks:

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  deployment:
    containers:
      - name: tor
        livenessProbe:
          failureThreshold: 12
```

A probe with its own `exec`, `grpc`, `httpGet` or `tcpSocket` replaces the operator's. The operator's check is internal, and its command can change in any release: don't copy it into your own probes.

## OpenTelemetry

`OTEL_*` variables that you set on the `tor` container apply to the checks too. A collector that does not answer, or an invalid value, can then fail the probe.
