# TorProxy

A TorProxy sends your workloads' traffic through Tor, from tor clients behind a Service.

```console
$ kubectl get torproxy proxy
NAME    HOSTNAME   REPLICAS   AVAILABLE   READY   REASON   AGE
proxy   proxy      2          2           True    Ready    5m
```

`HOSTNAME` is the Service to send traffic to. With the [Minimal](#minimal) example's ports:

```shell
curl --socks5-hostname proxy:9050 https://example.com
curl --proxy http://proxy:1080 https://example.com
```

Use SOCKS where your client supports it: with `--socks5-hostname`, or `socks5h://`, DNS goes through Tor too. Use the HTTP tunnel for clients that only take an HTTP proxy, such as through `HTTPS_PROXY`. It supports only `CONNECT`, so for an `http://` URL, curl needs `-p`. From another namespace, use `proxy.<namespace>`.

Every pod that can reach the Service can use it. To limit that, and for what Tor does not hide, see [Security](../security/cluster_role.md#who-can-use-a-torproxy).

## Examples

### Minimal

A SOCKS port and an HTTP tunnel port.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_minimal/torproxy.yaml}}
```

### Replica

Runs a fixed number of tor clients, instead of the default 3.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_replica/torproxy.yaml}}
```

### HorizontalPodAutoscaler

Scales the tor clients with a HorizontalPodAutoscaler that the operator creates. Unless you set `metrics`, it keeps CPU use at 80% of the `tor` container's CPU request, so set one. The cluster needs a metrics server.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_hpa/torproxy.yaml}}
```

### HorizontalPodAutoscaler (External)

Scales the tor clients with a HorizontalPodAutoscaler that you manage.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_hpa_external/torproxy.yaml}}
```

```yaml
# hpa.yaml
{{#include ../../example/templates/torproxy_hpa_external/hpa.yaml}}
```

### Resources

Sets the resources of the operator's containers.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_resources/torproxy.yaml}}
```

### Metrics

Sends [tor's own metrics](../operations/tor_metrics.md) to an OpenTelemetry collector.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_metrics/torproxy.yaml}}
```

### Containers

Adds your own containers to each pod: here a container that can control tor over the [control socket](../templating/control_socket.md), an init container, and a volume they share.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_containers/torproxy.yaml}}
```

### Deployment

Sets the pod's `securityContext` in the Deployment that the operator creates. `spec.deployment` also takes `affinity`, `automountServiceAccountToken`, `imagePullSecrets`, `nodeSelector`, `progressDeadlineSeconds`, `tolerations` and `topologySpreadConstraints`.

```yaml
# torproxy.yaml
{{#include ../../example/templates/torproxy_deployment/torproxy.yaml}}
```

### Annotations, Labels and Names

Sets your own annotations, labels and names on the resources that the operator creates. `podAnnotations` and `podLabels` go on the pods, the others on the object that holds them.

```yaml
spec:
  deployment:
    annotations:
      example.com/team: web
    labels:
      example.com/tier: edge
    name: proxy-tor
    podLabels:
      example.com/tier: edge
  service:
    name: proxy
```

[This example](https://github.com/agabani/tor-operator/blob/main/example/templates/torproxy_aln/torproxy.yaml) shows every place they can be set.

### Torrc

Adds your own tor options: set `spec.torrc`, as in [Torrc](../templating/torrc.md).

## IPv6

tor listens on each IP version in the Helm value [`podNetwork.ipFamilies`](../installation/helm.md#ipv6). In a cluster with both IPv4 and IPv6, the Service has an address of the cluster's main version only. To give it both:

```yaml
spec:
  service:
    ipFamilyPolicy: PreferDualStack
```

To go back to one address, set `SingleStack`: Kubernetes keeps both if you only remove the field.

`spec.service` takes [`ipFamilies` and `ipFamilyPolicy`](https://kubernetes.io/docs/concepts/services-networking/dual-stack/#services) as a Service does.

## Scaling and restarts

A pod that is removed or replaced keeps serving for 30 seconds, so requests in progress can finish, while new ones go to the other pods. A request that takes longer is cut off.

To change the 30 seconds, set your own `lifecycle.preStop` on the `tor` container in `spec.deployment.containers`. It can take up to 60 seconds: Kubernetes then stops the pod.

## Status

[Troubleshooting](../operations/troubleshooting.md#what-to-do-about-each-reason) says what to do about each reason.

## Every Field

`kubectl explain torproxy.spec --recursive` lists every field, and leaving out `--recursive` describes them. The whole definition is in [torproxy.yaml](torproxy.yaml).
