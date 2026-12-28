# Health Checks

Kubernetes checks the pods that the operator creates every 10 seconds. It restarts a container that can't recover by itself, and a TorProxy's Service only sends requests to pods that are ready.

## Restarts

| Container      | Restarted when                                                                                                                                                                                                                     |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `tor`          | It doesn't answer for about 60 seconds. In an OnionService or OnionBalance, also when it has stopped trying to connect, which can happen after days without the Tor network.                                                       |
| `onionbalance` | It has heard from none of its OnionServices for about 20 minutes, or for longer if you raise [`ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY`](../installation/container_images.md#using-your-own-tor-or-onion-balance-image) above 400. |

## Readiness

| Pod                           | Ready when                                                                                                                        |
| ----------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| OnionService and OnionBalance | tor has connected to the Tor network. The pod can stop being ready after a day or more without it.                                |
| TorProxy                      | tor has connected to the Tor network. The pod stays ready if tor loses the connection, but requests fail until it connects again. |

A pod also stops being ready when tor doesn't answer for about 30 seconds.

A TorProxy that no client has used for a while can take longer to answer the next request.

## Why a check failed

`kubectl describe pod` shows the reason in the pod's events, for example `tor has not built a circuit`.

## Your own probes

A `livenessProbe` set on the `tor` or `onionbalance` container in `spec.deployment.containers`, or a `readinessProbe` on `tor`, changes the operator's: the operator fills in its check, and any timing you leave unset. For example, to restart tor only after about 2 minutes of failed checks:

```yaml
spec:
  deployment:
    containers:
      - name: tor
        livenessProbe:
          failureThreshold: 12
```

A probe with its own `exec`, `grpc`, `httpGet` or `tcpSocket` replaces the operator's. The operator's check is internal, and its command can change in any release: don't copy it into your own probes.
