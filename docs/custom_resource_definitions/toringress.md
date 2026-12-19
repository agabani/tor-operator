# TorIngress

A TorIngress publishes your service at the onion address of an [OnionKey](onionkey.md), from several OnionServices behind an OnionBalance.

```console
$ kubectl get toringress web
NAME   HOSTNAME        REPLICAS   AVAILABLE   READY   REASON   AGE
web    example.onion   3          3           True    Ready    5m
```

`HOSTNAME` is the onion address, and `REPLICAS` the number of OnionServices.

## Examples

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
# onionkey.yaml
{{#include ../../example/templates/toringress_replica/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_replica/toringress.yaml}}
```

### HorizontalPodAutoscaler

Scales the OnionServices with a HorizontalPodAutoscaler that the operator creates. Unless you set `metrics`, it keeps CPU use at 80% of the `tor` container's CPU request, so set one. The cluster needs a metrics server.

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_hpa/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_hpa/toringress.yaml}}
```

### HorizontalPodAutoscaler (External)

Scales the OnionServices with a HorizontalPodAutoscaler that you manage.

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_hpa_external/onionkey.yaml}}
```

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
# onionkey.yaml
{{#include ../../example/templates/toringress_resources/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_resources/toringress.yaml}}
```

### Containers

Adds your own containers to each pod: here a container that can control tor over the [control socket](../templating/control_socket.md), an init container, and a volume they share.

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_containers/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_containers/toringress.yaml}}
```

### Deployment

Sets the pods' `securityContext` in the Deployments that the operator creates, for the OnionBalance and the OnionServices. Each `deployment` also takes `affinity`, `automountServiceAccountToken`, `imagePullSecrets`, `nodeSelector`, `progressDeadlineSeconds`, `tolerations` and `topologySpreadConstraints`.

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_deployment/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_deployment/toringress.yaml}}
```

### Annotations, Labels and Names

Sets your own annotations, labels and names on the resources that the operator creates.

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_aln/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_aln/toringress.yaml}}
```

### Torrc

Adds your own tor options before the generated ones. See [Torrc](../templating/torrc.md).

```yaml
# configmap.yaml
{{#include ../../example/templates/toringress_torrc/configmap.yaml}}
```

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_torrc/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_torrc/toringress.yaml}}
```

### Torrc (Placeholder)

Places your own tor options around the generated ones. See [Torrc](../templating/torrc.md).

```yaml
# configmap.yaml
{{#include ../../example/templates/toringress_torrc_placeholder/configmap.yaml}}
```

```yaml
# onionkey.yaml
{{#include ../../example/templates/toringress_torrc_placeholder/onionkey.yaml}}
```

```yaml
# toringress.yaml
{{#include ../../example/templates/toringress_torrc_placeholder/toringress.yaml}}
```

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
