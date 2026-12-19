# Helm

Install, configure and uninstall the operator with Helm.

## Installation

{{#include ../getting_started.md:installation}}

## Configuration

Put the values you change in a file, and pass it to `helm upgrade` with `-f values.yaml`. To install a version other than the latest, add `--version <version>`.

| Values                                                | What for                                                         |
| ----------------------------------------------------- | ---------------------------------------------------------------- |
| `image`, `imagePullSecrets`, `env.*_IMAGE_REPOSITORY` | [Your own registry](container_images.md#using-your-own-registry) |
| `env.OTEL_*`                                          | [OpenTelemetry](../operations/opentelemetry.md)                  |
| `env.RUST_LOG`                                        | [Logs](../operations/logs.md)                                    |
| `customResourceDefinition.annotations`                | [Keeping your resources on uninstall](#uninstall)                |
| `tests.*`                                             | [Testing the installation](#test)                                |

Every other option of the operator can be set in `env` too, as in the [command-line help](cli_help.md#tor-operator-controller-run).

## Test

Check that the operator publishes a service and proxies traffic, end to end over Tor:

```shell
helm test tor-operator --namespace tor-operator
```

The test publishes the operator's HTTP port at a new onion address with a TorIngress, then requests `/readyz` through the HTTP tunnel and SOCKS ports of a TorProxy. Its pods run the operator's image and need no extra permissions, but the cluster needs to reach the Tor network. Helm deletes the test's resources when it passes.

A new address usually answers within 2 minutes. Each request keeps trying for `tests.timeoutSeconds`, 270 by default; to give it longer, raise that value and pass a longer `--timeout` to `helm test`. When a request fails, its pod's log says which step failed:

```shell
kubectl logs --namespace tor-operator tor-operator-test-tor-connection-socks
```

Set `tests.extended: true` to also wait, before the requests, for the test's OnionKey, TorIngress and TorProxy to report Ready. A failure then names the resource and its `Ready` message, in the log of `tor-operator-test-ready`. It adds a ServiceAccount, and a Role that can only `get` those three resources by name, which Helm deletes with the rest of the test.

Where pods need placing or sizing, set `tests.nodeSelector`, `tests.tolerations`, `tests.affinity` and `tests.resources`. They apply to the test's pods and to the pods its TorIngress and TorProxy create. `tests.resources` requests 100m of CPU by default, which the test's autoscalers measure against.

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

## Values

```yaml
{{#include ../../charts/tor-operator/values.yaml}}
```
