# Health Checks

The `tor` container's probes ask tor whether it is healthy, with `tor-operator tor check` over its [control socket](../templating/control_socket.md):

| Probe     | Command                  | Fails after                 | Then                                                   |
| --------- | ------------------------ | --------------------------- | ------------------------------------------------------ |
| Readiness | `tor check bootstrapped` | 3 failed checks, about 30 s | The pod leaves the Service until tor has bootstrapped. |
| Liveness  | `tor check responsive`   | 6 failed checks, about 60 s | The `tor` container is restarted.                      |

Each check gives tor 4 seconds to answer, within the probe's 5-second timeout. Liveness does not need tor to have bootstrapped, so a Tor network outage takes pods out of the Service without restarting them.

A failed check says why, for example `tor is bootstrapping: 45% (loading_descriptors): Loading relay descriptors` or `tor did not answer GETINFO in time`. `kubectl describe pod` shows it in the pod's events.

## Your own probes

A `livenessProbe` or `readinessProbe` set on the `tor` container in `spec.deployment.containers` replaces the operator's. For example, to make a pod ready before tor has bootstrapped:

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  deployment:
    containers:
      - name: tor
        readinessProbe:
          exec:
            command: ["/opt/tor-operator/tor-operator", "tor", "check", "responsive"]
          periodSeconds: 10
          timeoutSeconds: 5
```

## Side effects

- **Tor's log.** Tor logs `[notice] New control connection opened.` for every check. Tor logs its `Bootstrapped` progress in the same `control` domain, so a `Log` line in the [torrc template](../templating/torrc.md) that hides one hides both.
- **OpenTelemetry.** `OTEL_*` variables set on the `tor` container apply to the checks too. Each check then exports its telemetry before it exits, and waits up to about 5 seconds for a collector that does not answer, which can fail the probe. An invalid `OTEL_*` value fails every check.
