# OnionService

An OnionService publishes your service at the onion address of an [OnionKey](onionkey.md), from a single tor instance. For a highly available address, use a [TorIngress](toringress.md).

```console
$ kubectl get onionservice web
NAME   HOSTNAME        ONIONBALANCE HOSTNAME   READY   REASON   AGE
web    example.onion                           True    Ready    5m
```

`ONIONBALANCE HOSTNAME` is the address of the OnionBalance it registers with, if any.

## Examples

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
# onionkey.yaml
{{#include ../../example/templates/onionservice_resources/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_resources/onionservice.yaml}}
```

### Containers

Adds your own containers to each pod: here a container that can control tor over the [control socket](../templating/control_socket.md), an init container, and a volume they share.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_containers/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_containers/onionservice.yaml}}
```

### Deployment

Sets the pod's `securityContext` in the Deployment that the operator creates. `spec.deployment` also takes `affinity`, `automountServiceAccountToken`, `imagePullSecrets`, `nodeSelector`, `progressDeadlineSeconds`, `tolerations` and `topologySpreadConstraints`.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_deployment/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_deployment/onionservice.yaml}}
```

### Annotations, Labels and Names

Sets your own annotations, labels and names on the resources that the operator creates.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_aln/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_aln/onionservice.yaml}}
```

### Torrc

Adds your own tor options before the generated ones. See [Torrc](../templating/torrc.md).

```yaml
# configmap.yaml
{{#include ../../example/templates/onionservice_torrc/configmap.yaml}}
```

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_torrc/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_torrc/onionservice.yaml}}
```

### Torrc (Placeholder)

Places your own tor options around the generated ones. See [Torrc](../templating/torrc.md).

```yaml
# configmap.yaml
{{#include ../../example/templates/onionservice_torrc_placeholder/configmap.yaml}}
```

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionservice_torrc_placeholder/onionkey.yaml}}
```

```yaml
# onionservice.yaml
{{#include ../../example/templates/onionservice_torrc_placeholder/onionservice.yaml}}
```

## Status

[Troubleshooting](../operations/troubleshooting.md#what-to-do-about-each-reason) says what to do about each reason.

## Every Field

`kubectl explain onionservice.spec --recursive` lists every field, and leaving out `--recursive` describes them. The whole definition is in [onionservice.yaml](onionservice.yaml).
