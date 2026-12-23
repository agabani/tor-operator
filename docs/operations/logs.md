# Logs

The operator writes its logs to standard output:

```shell
kubectl logs -n tor-operator deployment/tor-operator
```

Each line about a resource names it. Without the time and the module:

```text
INFO reconcile{tor_operator.resource.kind=TorProxy tor_operator.resource.namespace="demo" tor_operator.resource.name="web"}:apply{tor_operator.object.kind=Deployment}: created tor_operator.object.kind=Deployment tor_operator.object.name="web"
WARN reconcile{tor_operator.resource.kind=OnionService tor_operator.resource.namespace="demo" tor_operator.resource.name="shop"}: OnionKey "shop" was not found. tor_operator.event.reason="OnionKeyNotFound"
```

| Level   | What it logs                                                                                                             |
| ------- | ------------------------------------------------------------------------------------------------------------------------ |
| `info`  | Each object created, updated or deleted, and each resource that becomes ready.                                           |
| `warn`  | Why a resource is [not ready](troubleshooting.md), a reconcile that failed, and a lost connection to the Kubernetes API. |
| `debug` | The start and end of each reconcile.                                                                                     |

## Level and format

Set them in the [Helm values](../installation/helm.md#values):

```yaml
env:
  LOG_FORMAT:
    value: json
  RUST_LOG:
    value: info
```

`LOG_FORMAT` is `text` by default, and `json` suits a log collector.

`RUST_LOG` takes a level, such as `debug`, or a level per module, such as `info,tor_operator=debug`, in [this syntax](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html#example-syntax). The Kubernetes client's own logs are off, because they can hold whole responses with your keys in them. To turn them on, name the client: `info,kube_client=debug,kube_runtime=debug`.

## Tor and Onion Balance

Their own logs are in each resource's pods: `kubectl logs deployment/<name> -c tor`, or `-c onionbalance`. Neither shows onion addresses: tor's `SafeLogging` replaces them by default, and the Onion Balance image replaces them with `[scrubbed]`.
