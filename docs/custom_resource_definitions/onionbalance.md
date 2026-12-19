# OnionBalance

An OnionBalance publishes several OnionServices under the onion address of an [OnionKey](onionkey.md). A [TorIngress](toringress.md) creates one for you.

```console
$ kubectl get onionbalance web
NAME   HOSTNAME        ONIONSERVICES   READY   REASON   AGE
web    example.onion   3               True    Ready    5m
```

`ONIONSERVICES` is the number of OnionServices it balances.

## Examples

### Minimal

Most users want a [TorIngress](toringress.md), which sets this up for you. To set it up yourself, the OnionBalance and each OnionService name each other by onion address:

1.  Create the OnionBalance, and read its address from the `HOSTNAME` column of `kubectl get onionbalance`.
1.  Create each OnionService with that address in `spec.onionBalance.onionKey.hostname`, as in [OnionService](onionservice.md#onionbalance).
1.  List each OnionService's address, from the `HOSTNAME` column of `kubectl get onionservice`, in the OnionBalance's `spec.onionServices`.

This one balances one OnionService under a test address, from an OnionKey with `autoGenerate: true`. For an address you share, use [your own key](onionkey.md#generate-a-key).

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_minimal/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_minimal/onionbalance.yaml}}
```

### Resources

Sets the resources of the operator's containers.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_resources/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_resources/onionbalance.yaml}}
```

### Containers

Adds your own containers to each pod: here a container that can control tor over the [control socket](../templating/control_socket.md), an init container, and a volume they share.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_containers/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_containers/onionbalance.yaml}}
```

### Deployment

Sets the pod's `securityContext` in the Deployment that the operator creates. `spec.deployment` also takes `affinity`, `automountServiceAccountToken`, `imagePullSecrets`, `nodeSelector`, `progressDeadlineSeconds`, `tolerations` and `topologySpreadConstraints`.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_deployment/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_deployment/onionbalance.yaml}}
```

### Annotations, Labels and Names

Sets your own annotations, labels and names on the resources that the operator creates.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_aln/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_aln/onionbalance.yaml}}
```

### Torrc

Adds your own tor options before the generated ones. See [Torrc](../templating/torrc.md).

```yaml
# configmap.yaml
{{#include ../../example/templates/onionbalance_torrc/configmap.yaml}}
```

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_torrc/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_torrc/onionbalance.yaml}}
```

### Torrc (Placeholder)

Places your own tor options around the generated ones. See [Torrc](../templating/torrc.md).

```yaml
# configmap.yaml
{{#include ../../example/templates/onionbalance_torrc_placeholder/configmap.yaml}}
```

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionbalance_torrc_placeholder/onionkey.yaml}}
```

```yaml
# onionbalance.yaml
{{#include ../../example/templates/onionbalance_torrc_placeholder/onionbalance.yaml}}
```

## Status

[Troubleshooting](../operations/troubleshooting.md#what-to-do-about-each-reason) says what to do about each reason.

## Every Field

`kubectl explain onionbalance.spec --recursive` lists every field, and leaving out `--recursive` describes them. The whole definition is in [onionbalance.yaml](onionbalance.yaml).
