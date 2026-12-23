# Helm

Install, configure and uninstall the operator with Helm.

## Installation

{{#include ../getting_started.md:installation}}

## Configuration

Put the values you change in a file, and pass it to `helm upgrade` with `-f values.yaml`. To install a version other than the latest, add `--version <version>`.

| Values                                                | What for                                                                  |
| ----------------------------------------------------- | ------------------------------------------------------------------------- |
| `image`, `imagePullSecrets`, `env.*_IMAGE_REPOSITORY` | [Your own registry](container_images.md#using-your-own-registry)          |
| `env.OTEL_*`                                          | [OpenTelemetry](../operations/opentelemetry.md)                           |
| `env.LOG_FORMAT`, `env.RUST_LOG`                      | [Logs](../operations/logs.md)                                             |
| `customResourceDefinition.annotations`                | [Keeping your resources on uninstall](#uninstall)                         |
| `rbac.*`, `serviceAccount.*`                          | [Your own cluster role](../security/cluster_role.md#your-own-clusterrole) |
| `scope.namespaces`                                    | [Only some namespaces](../security/cluster_role.md#only-some-namespaces)  |
| `podNetwork.ipFamilies`                               | [IPv6](#ipv6)                                                             |
| `tests.*`                                             | [Testing the installation](#test)                                         |

Every other option of the operator can be set in `env` too, by the name in angle brackets in the [command-line help](cli_help.md#tor-operator-controller-run), such as `TOR_IMAGE_URI`.

## IPv6

In a cluster with IPv6, set `podNetwork.ipFamilies` to the pod network's IP versions, `[IPv6]` or `[IPv4, IPv6]`:

```yaml
podNetwork:
  ipFamilies: [IPv4, IPv6]
```

tor then listens on each version in every TorProxy, and without IPv4 reaches the Tor network over IPv6.

## Test

Check that the operator publishes a service and proxies traffic, end to end over Tor:

```shell
helm test tor-operator --namespace tor-operator
```

The cluster needs to reach the Tor network, and the test takes a few minutes. It publishes the operator's HTTP port at a new onion address with a TorIngress, and requests it through a TorProxy. Helm deletes the test's resources when it passes.

The output lists each test and its `Phase`. The log of the one that failed says which step failed:

```shell
kubectl logs --namespace tor-operator <test>
```

If a new address needs longer to become reachable on your cluster, raise `tests.timeoutSeconds` and `helm test --timeout` together. Set `tests.extended: true` to also check that the resources report Ready. The other `tests.*` [values](#values) place and size the test's pods.

## Uninstall

> **Uninstalling deletes every OnionBalance, OnionKey, OnionService, TorIngress and TorProxy in the cluster.** The chart installs the custom resource definitions, so Helm deletes them, and every resource of those kinds with them. Your onion addresses stop being published. Secrets you imported keys from stay; keys generated with `autoGenerate: true` are lost.

```shell
helm uninstall tor-operator --namespace tor-operator
```

To keep your resources, set this value with `helm upgrade` before you uninstall. Helm then leaves the custom resource definitions, and so your resources, in place:

```yaml
customResourceDefinition:
  annotations:
    helm.sh/resource-policy: keep
```

Keep the value when you install again: without it, the next uninstall deletes them.

## Values

```yaml
{{#include ../../charts/tor-operator/values.yaml}}
```
