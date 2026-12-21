# OnionService

An OnionService publishes your service at the onion address of an [OnionKey](onionkey.md), from a single tor instance. For a highly available address, use a [TorIngress](toringress.md).

```console
$ kubectl get onionservice web
NAME   HOSTNAME        ONIONBALANCE HOSTNAME   READY   REASON   AGE
web    example.onion                           True    Ready    5m
```

`ONIONBALANCE HOSTNAME` is the address of the OnionBalance it registers with, if any.

## Examples

Each one needs an OnionKey with the name it refers to, as in [Minimal](#minimal).

### Minimal

Publishes `example:80` at a test address, from an OnionKey with `autoGenerate: true`. For an address you share, use [your own key](onionkey.md#generate-a-key).

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_minimal/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_minimal/onionservice.yaml}}
```

### OnionBalance

Registers with an OnionBalance, which publishes it under the OnionBalance's address. Set `spec.onionBalance.onionKey.hostname` to the OnionBalance's `HOSTNAME`, and list this OnionService's `HOSTNAME` in the OnionBalance's `spec.onionServices`, as in [OnionBalance](onionbalance.md#minimal). When its pod is told to stop, tor keeps serving for 2 minutes, so requests in flight can finish: see [Scaling](toringress.md#scaling).

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_onionbalance/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_onionbalance/onionservice.yaml}}
```

### Resources

Sets the resources of the operator's containers.

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_resources/onionservice.yaml}}
```

### Metrics

Sends [tor's own metrics](../operations/tor_metrics.md) to an OpenTelemetry collector.

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_metrics/onionservice.yaml}}
```

### Containers

Adds your own containers to each pod: here a container that can control tor over the [control socket](../templating/control_socket.md), an init container, and a volume they share.

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_containers/onionservice.yaml}}
```

### Deployment

Sets the pod's `securityContext` in the Deployment that the operator creates. `spec.deployment` also takes `affinity`, `automountServiceAccountToken`, `imagePullSecrets`, `nodeSelector`, `progressDeadlineSeconds`, `tolerations` and `topologySpreadConstraints`.

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_deployment/onionservice.yaml}}
```

### Annotations, Labels and Names

Sets your own annotations, labels and names on the resources that the operator creates. `podAnnotations` and `podLabels` go on the pods, the others on the object that holds them.

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_aln/onionservice.yaml}}
```

### Torrc

Adds your own tor options: set `spec.torrc`, as in [Torrc](../templating/torrc.md).

## Targets

tor looks up the host of a `target` once, when it starts, and keeps using that IP address. Use a Service in the cluster: its IP address stays the same when its pods change.

Avoid a host whose IP address can change. The onion address stops working until tor restarts, or reaches whatever has the old IP address by then:

- a headless Service, because its IP addresses are those of its pods
- an `ExternalName` Service, or a host outside the cluster, because whoever runs its DNS can point it at something inside your cluster, and can see when tor looks it up

To publish something outside the cluster, run a proxy such as nginx in the cluster, and use the proxy's Service as the `target`.

If you delete a Service and create it again, restart tor with `kubectl rollout restart deployment/<name>`.

## Status

[Troubleshooting](../operations/troubleshooting.md#what-to-do-about-each-reason) says what to do about each reason.

## Every Field

`kubectl explain onionservice.spec --recursive` lists every field, and leaving out `--recursive` describes them. The whole definition is in [onionservice.yaml](onionservice.yaml).
