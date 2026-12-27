# Health Checks

The `tor` container's probes ask tor whether it is healthy over its [control socket](../templating/control_socket.md):

| Probe     | Checks                                                                                                                                           | Fails after                 | Then                                         |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------- | -------------------------------------------- |
| Readiness | tor has enough directory information and has built a circuit. For a TorProxy: tor has connected to the Tor network since it started, or is idle. | 3 failed checks, about 30 s | The pod is not ready until the check passes. |
| Liveness  | tor answers on its control socket                                                                                                                | 6 failed checks, about 60 s | The `tor` container is restarted.            |

A TorProxy's pod therefore stays in the Service in a Tor network outage. Its tor is idle when no client has used it for 30 to 60 minutes. The next request wakes it, and can take longer.

An OnionBalance's `onionbalance` container has a liveness probe too. It fails once Onion Balance has received no OnionService's descriptor for 20 minutes, or for three times its [`ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY`](../installation/container_images.md#using-your-own-tor-or-onion-balance-image) if that is longer. After 3 failed checks, about 30 s, the `onionbalance` container is restarted. Until Onion Balance receives its first descriptor, the probe passes.

A failed check says why, for example `tor does not have enough directory information`, `tor did not answer GETINFO in time` or `Onion Balance last received a descriptor 1250s ago`. `kubectl describe pod` shows it in the pod's events.

## Your own probes

A `livenessProbe` or `readinessProbe` set on the `tor` or `onionbalance` container in `spec.deployment.containers` changes the operator's: the operator fills in its check, and any timing you leave unset. For example, to restart tor only after about 2 minutes of failed checks:

```yaml
spec:
  deployment:
    containers:
      - name: tor
        livenessProbe:
          failureThreshold: 12
```

A probe with its own `exec`, `grpc`, `httpGet` or `tcpSocket` replaces the operator's. The operator's check is internal, and its command can change in any release: don't copy it into your own probes.
