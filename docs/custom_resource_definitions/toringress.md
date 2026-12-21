# TorIngress

A TorIngress publishes your service at the onion address of an [OnionKey](onionkey.md), from several OnionServices behind an OnionBalance.

```console
$ kubectl get toringress web
NAME   HOSTNAME        REPLICAS   AVAILABLE   READY   REASON   AGE
web    example.onion   3          3           True    Ready    5m
```

`HOSTNAME` is the onion address, and `REPLICAS` the number of OnionServices.

Tor hides where your service runs, but the service can still give it away: see [What Tor does not hide](../security/cluster_role.md#what-tor-does-not-hide).

## Examples

Each one needs an OnionKey with the name it refers to, as in [Minimal](#minimal).

### Minimal

Publishes `example:80` at a test address, from an OnionKey with `autoGenerate: true`. For an address you share, use [your own key](onionkey.md#generate-a-key).

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_minimal/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_minimal/toringress.yaml}}
```

### Replica

Runs a fixed number of OnionServices, instead of the default 3.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_replica/toringress.yaml}}
```

### HorizontalPodAutoscaler

Scales the OnionServices with a HorizontalPodAutoscaler that the operator creates. Unless you set `metrics`, it keeps CPU use at 80% of the `tor` container's CPU request, so set one. The cluster needs a metrics server.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_hpa/toringress.yaml}}
```

### HorizontalPodAutoscaler (External)

Scales the OnionServices with a HorizontalPodAutoscaler that you manage.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_hpa_external/toringress.yaml}}
```

```yaml
# hpa.yaml
{{#include ../../example/templates/toringress_hpa_external/hpa.yaml}}
```

### Resources

Sets the resources of the operator's containers.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_resources/toringress.yaml}}
```

### Metrics

Sends [tor's own metrics](../operations/tor_metrics.md) of every pod to an OpenTelemetry collector.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_metrics/toringress.yaml}}
```

### Containers

Adds your own containers to each pod: here a container that can control tor over the [control socket](../templating/control_socket.md), an init container, and a volume they share.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_containers/toringress.yaml}}
```

### Deployment

Sets the pods' `securityContext` in the Deployments that the operator creates, for the OnionBalance and the OnionServices. Each `deployment` also takes `affinity`, `automountServiceAccountToken`, `imagePullSecrets`, `nodeSelector`, `progressDeadlineSeconds`, `tolerations` and `topologySpreadConstraints`.

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_deployment/toringress.yaml}}
```

### Annotations, Labels and Names

Sets your own annotations, labels and names on the resources that the operator creates. `podAnnotations` and `podLabels` go on the pods, the others on the object that holds them. Each OnionService has its own resources, so those take a `namePrefix`.

```yaml
spec:
  onionBalance:
    deployment:
      annotations:
        example.com/team: web
      labels:
        example.com/tier: edge
      name: web-balancer
      podLabels:
        example.com/tier: edge
  onionService:
    deployment:
      namePrefix: web-instance
```

[This example](https://github.com/agabani/tor-operator/blob/main/example/templates/toringress_aln/toringress.yaml) shows every place they can be set.

### Torrc

Adds your own tor options to every pod: set `spec.onionBalance.torrc` and `spec.onionService.torrc`, as in [Torrc](../templating/torrc.md).

## Targets

Use a Service in the cluster as the `target`, not a headless one or a host outside the cluster: [Targets](onionservice.md#targets) says why.

## Scaling

Changing the number of OnionServices, by hand or with a HorizontalPodAutoscaler, restarts the OnionBalance's pod with the new list. Clients keep using the published address throughout.

| When                           | What happens                                                                                     |
| ------------------------------ | ------------------------------------------------------------------------------------------------ |
| An OnionService is added       | It takes connections once the OnionBalance publishes it, usually within 2 minutes.               |
| An OnionService is removed     | It keeps serving for 2 minutes, so requests in flight can finish, while new ones go to the rest. |
| An OnionService's pod restarts | The OnionBalance publishes its new introduction points within 2 minutes.                         |

To change the 2 minutes, set your own `lifecycle.preStop` on the `tor` container in `spec.onionService.deployment.containers`. The pod has 150 seconds to stop.

## Status

[Troubleshooting](../operations/troubleshooting.md#toringress) says what to do about each reason.

## Every Field

`kubectl explain toringress.spec --recursive` lists every field, and leaving out `--recursive` describes them. The whole definition is in [toringress.yaml](toringress.yaml).
