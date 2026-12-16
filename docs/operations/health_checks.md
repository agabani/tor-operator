# Health Checks

The `tor` container's probes ask tor whether it is healthy over its [control socket](../templating/control_socket.md):

| Probe     | Checks                            | Fails after                 | Then                                                   |
| --------- | --------------------------------- | --------------------------- | ------------------------------------------------------ |
| Readiness | tor has bootstrapped              | 3 failed checks, about 30 s | The pod leaves the Service until tor has bootstrapped. |
| Liveness  | tor answers on its control socket | 6 failed checks, about 60 s | The `tor` container is restarted.                      |

Each check gives tor 4 seconds to answer, within the probe's 5-second timeout. Liveness does not need tor to have bootstrapped, so a Tor network outage takes pods out of the Service without restarting them.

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

## Side effects

- **Tor's log.** Tor logs `[notice] New control connection opened.` for every check. Tor logs its `Bootstrapped` progress in the same `control` domain, so a `Log` line in the [torrc template](../templating/torrc.md) that hides one hides both.
- **OpenTelemetry.** `OTEL_*` variables set on the `tor` container apply to the checks too. Each check then exports its telemetry before it exits, and waits up to about 5 seconds for a collector that does not answer, which can fail the probe. An invalid `OTEL_*` value fails every check.
