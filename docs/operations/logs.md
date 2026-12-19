# Logs

The operator writes its logs to standard output:

```shell
kubectl logs -n tor-operator deployment/tor-operator
```

`RUST_LOG` sets what it logs, `info` by default. Set it in the [Helm values](../installation/helm.md#values):

```yaml
env:
  RUST_LOG:
    value: info
```

It takes a level, such as `debug`, or a level per module, such as `trace,hyper=debug`, in [this syntax](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html#example-syntax).

Tor's own logs are in each resource's pods: `kubectl logs deployment/<name> -c tor`.
