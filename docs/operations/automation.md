# Waiting Until Ready

Scripts, pipelines and GitOps tools can wait on a resource's `Ready` condition. [Status Conditions](status_conditions.md) explains the conditions.

## kubectl wait

```console
$ kubectl apply -f web.yaml && kubectl wait onionservice/web --for=condition=Ready --timeout=15m
onionkey.tor.agabani.co.uk/web-key created
onionservice.tor.agabani.co.uk/web created
onionservice.tor.agabani.co.uk/web condition met
```

This is safe straight after `kubectl apply`: `kubectl wait` ignores a condition that describes an older generation, so it does not return on the status of the previous spec.

Don't wait for `--for=condition=Stalled=false`: `Stalled` is absent unless it is `True`, and an absent condition never matches.

## Flux and other kstatus users

Flux, kpt and other tools that use [kstatus](https://github.com/kubernetes-sigs/cli-utils/blob/master/pkg/kstatus/README.md) read the conditions with no configuration:

| Outcome     | kstatus    |
| ----------- | ---------- |
| Ready       | Current    |
| Progressing | InProgress |
| Blocked     | InProgress |
| Stalled     | Failed     |

## Argo CD

Argo CD needs a custom health check. Add it to the `argocd-cm` ConfigMap, next to any entries already in `resource.customizations`; the wildcard applies it to every kind:

```yaml
apiVersion: v1
kind: ConfigMap
metadata:
  name: argocd-cm
  namespace: argocd
data:
  resource.customizations: |
    tor.agabani.co.uk/*:
      health.lua: |
        local hs = { status = "Progressing", message = "Waiting for the operator to observe this resource." }
        if obj.status == nil or obj.status.observedGeneration == nil
           or obj.status.observedGeneration < obj.metadata.generation then
          return hs
        end
        local ready = nil
        for _, c in ipairs(obj.status.conditions or {}) do
          if c.type == "Stalled" and c.status == "True" then
            return { status = "Degraded", message = c.message }
          end
          if c.type == "Ready" then ready = c end
        end
        if ready == nil then return hs end
        if ready.status == "True" then return { status = "Healthy", message = ready.message } end
        if ready.status == "False" then return { status = "Degraded", message = ready.message } end
        return { status = "Progressing", message = ready.message }
```

| Outcome     | Argo CD     |
| ----------- | ----------- |
| Ready       | Healthy     |
| Progressing | Progressing |
| Blocked     | Degraded    |
| Stalled     | Degraded    |

Unlike kstatus, Argo CD shows Blocked as Degraded, so a missing OnionKey or a crashing workload shows as unhealthy.

## Alerts

The operator exports each resource's conditions as a metric, with example alerts, in [OpenTelemetry](opentelemetry.md#resource-conditions).
