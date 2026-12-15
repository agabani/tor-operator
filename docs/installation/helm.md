# Helm

Install, configure and uninstall the operator with Helm.

{{#include ../../README.md:installation}}

## Configuration

Put the values you change in a file, and pass it to `helm upgrade` with `-f values.yaml`. To install a version other than the latest, add `--version <version>`.

| Values                                                | What for                                                         |
| ----------------------------------------------------- | ---------------------------------------------------------------- |
| `image`, `imagePullSecrets`, `env.*_IMAGE_REPOSITORY` | [Your own registry](container_images.md#using-your-own-registry) |
| `env.OTEL_*`                                          | [OpenTelemetry](../operations/opentelemetry.md)                  |
| `env.RUST_LOG`                                        | [Logs](../operations/logs.md)                                    |
| `customResourceDefinition.annotations`                | [Keeping your resources on uninstall](#uninstall)                |

Every other option of the operator can be set in `env` too, as in the [command-line help](cli_help.md#tor-operator-controller-run).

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
