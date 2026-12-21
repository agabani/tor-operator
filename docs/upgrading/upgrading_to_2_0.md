# Upgrading to 2.0

On 1.0, upgrade to 1.1 first. Then find out what affects you, change it on 1.1 where this page says so, and [upgrade](how_to_upgrade.md).

Two changes affect everyone:

- **Every tor pod restarts**, and is ready only once tor has connected to the Tor network.
- **Status changed.** If a script, dashboard, alert or Argo CD reads it, see [Status](#status).

## Check your resources

This lists your resources that another change affects, and the section to read. It needs [jq](https://jqlang.org).

```shell
kubectl get onionbalances,onionservices,toringresses,torproxies -A -o json | jq -r '
  .items[]
  | "\(.kind) \(.metadata.namespace)/\(.metadata.name)" as $name
  | any(.metadata.ownerReferences[]?; .kind == "TorIngress") as $managed
  | (.spec.deployment.containers // []) as $containers
  | ($containers + (.spec.deployment.initContainers // [])) as $all
  | ($containers | map(select(.name == "tor" or .name == "onionbalance"))) as $ours
  | (
      (if any($ours[]; .livenessProbe or .readinessProbe or .startupProbe or .lifecycle)
        then "Probes and hooks" else empty end),
      (if ($all | length) > ($ours | length) or any($all[]; .securityContext)
        then "Your own containers" else empty end),
      (if .spec.torrc.template // "" | test("(^|\\n)[ \\t]*[+/]?controlport[ \\t]"; "i")
        then "ControlPort" else empty end),
      (if .kind == "TorProxy" and any(.spec.service.ports[]?; .protocol != "SOCKS" and .protocol != "HTTP_TUNNEL")
        then "TorProxy protocol" else empty end),
      (if (.kind == "TorIngress" and (.spec.onionService.replicas == 0
            or ([.spec.onionService.replicas, .spec.horizontalPodAutoscaler.maxReplicas] | max) > 10))
          or (.kind == "OnionBalance" and (.spec.onionServices | length | . == 0 or . > 10))
        then "Number of OnionServices" else empty end),
      (if any((.spec.ports, .spec.onionService.ports)[]?; .target == "")
        then "Empty target" else empty end),
      (if .spec.configMap or .spec.onionBalance.configMap or .spec.onionService.configMap
        then "Configuration Secret" else empty end),
      (if any((.spec.torrc, .spec.onionBalance.torrc, .spec.onionService.torrc) | .template? | strings;
          test("\\$[A-Za-z_]"))
        then "Environment variables" else empty end),
      (if any((.spec.onionBalance.onionKey.hostname, .spec.onionServices[]?.onionKey.hostname) | strings;
          test("^[a-z2-7]{56}\\.onion$") | not)
        then "Onion addresses" else empty end),
      (if .kind == "TorIngress" and (.spec.onionBalance.onionKey.annotations or .spec.onionBalance.onionKey.labels)
        then "Removed fields" else empty end),
      (if ($managed | not) and any((.spec.deployment, .spec.onionBalance.deployment, .spec.onionService.deployment)
          | objects; .labels or .annotations)
        then "Pod labels" else empty end)
    )
  | "\(.)\t\($name)"' | sort
```

A TorIngress manages the OnionBalance and OnionServices with its name: change them in its `spec.onionBalance` and `spec.onionService`.

## Check your installation

| If you                                                              | Read                                                      |
| ------------------------------------------------------------------- | --------------------------------------------------------- |
| Pull the operator's image from a private registry                   | [Private registry](#private-registry)                     |
| Set `onionBalance`, `tor` or an image pull policy in Helm values    | [Helm values](#helm-values)                               |
| Set `clusterRole`, `clusterRoleBinding`, `roleBinding` or `service` | [Helm values](#helm-values)                               |
| Pass `--otel-*` options to the CLI                                  | [OpenTelemetry options](#opentelemetry-options)           |
| Use your own Tor or Onion Balance image                             | [Your own images](#your-own-images)                       |
| Manage the operator's cluster role yourself                         | [Your own cluster role](#your-own-cluster-role)           |
| Run `onion-key generate` in a script                                | [Generating a key](#generating-a-key)                     |
| Use the operator's metrics in a dashboard or alert                  | [Metrics](#metrics)                                       |
| Create resources in a script or with GitOps                         | [Objects that already exist](#objects-that-already-exist) |

## Status

| 1.1                                                                                       | 2.0                                                          |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `State` column                                                                            | `Ready` and `Reason` columns                                 |
| `status.summary`                                                                          | the `Ready` condition                                        |
| `Initialized` condition                                                                   | the `Ready` condition                                        |
| `OnionKey`, `Torrc`, `Port`, `OnionBalanceOnionKey` and `OnionServiceOnionKey` conditions | the `Ready` condition's `reason`                             |
| `SecretKeyNotFound`, `PublicKeyNotFound` and `HostnameNotFound` reasons on an OnionKey    | `SecretKeyMissing`, `PublicKeyMissing` and `HostnameMissing` |

**After upgrading:** wait with `kubectl wait --for=condition=Ready`; waiting for `Initialized` times out. [Waiting Until Ready](../operations/automation.md) covers `kubectl`, Flux and Argo CD, and [Troubleshooting](../operations/troubleshooting.md#what-to-do-about-each-reason) lists every reason.

<details>
<summary>An Argo CD health check that works on 1.1 and 2.0, so that applications stay healthy during the upgrade</summary>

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
        if obj.status == nil then return hs end
        if obj.status.observedGeneration == nil then
          for _, c in ipairs(obj.status.conditions or {}) do
            if (c.type == "Initialized" or (obj.kind == "OnionKey" and c.type == "Ready"))
               and c.observedGeneration == obj.metadata.generation then
              if c.status == "True" then return { status = "Healthy", message = c.message } end
              return { status = "Degraded", message = c.message }
            end
          end
          return hs
        end
        if obj.status.observedGeneration < obj.metadata.generation then return hs end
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

</details>

## Probes and hooks

1.1 ignored a `livenessProbe` or `readinessProbe` that you set on the `tor` container. 2.0 uses it. The images also have no shell or tools such as `sleep` any more, so a probe or `lifecycle` hook that runs one fails.

**On 1.1:** remove each probe, or keep only its timings, such as `failureThreshold`: 2.0 fills in the rest. A liveness probe on port 9050 would keep restarting tor. Change a hook or `startupProbe` so that it runs nothing from the image. For a delay, use Kubernetes' own `sleep` action.

See [Health Checks](../operations/health_checks.md#your-own-probes).

## Your own containers

These changes affect containers that you add to a pod:

| In 2.0                                                                              | If a container needs it                                                                                                       |
| ----------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| tor no longer listens on `127.0.0.1:9050`, except in a TorProxy with a `SOCKS` port | On 1.1, add `SocksPort 127.0.0.1:9050` to the torrc template, or use a [TorProxy](../custom_resource_definitions/torproxy.md) |
| OnionBalance pods no longer listen on `127.0.0.1:6666`                              | After upgrading, use the [control socket](../templating/control_socket.md)                                                    |
| Pods have no service account token                                                  | After upgrading, set `automountServiceAccountToken: true` in `spec.deployment`                                                |
| Your `securityContext` is used, not ignored                                         | Check that the container still works with it                                                                                  |
| Containers can't gain privileges, for example with `sudo`                           | On 1.1, set `securityContext.allowPrivilegeEscalation: true` on the container                                                 |
| The `RuntimeDefault` seccomp profile applies                                        | On 1.1, set another `seccompProfile` in `spec.deployment.securityContext`                                                     |

## ControlPort

A `ControlPort` in the torrc template now needs a password or a cookie. Without one, clients get `515 Authentication failed`.

**After upgrading:** move the client to the [control socket](../templating/control_socket.md), and remove the `ControlPort`.

**To keep the `ControlPort`:** add the output of `tor --hash-password` to the template, and have the client send the password. On an OnionService or TorProxy, do this on 1.1. On an OnionBalance, do it after upgrading, because 1.1 itself connects without a password.

```text
ControlPort 127.0.0.1:9051
HashedControlPassword 16:<hash>
```

## TorProxy protocol

Each port's `protocol` must be exactly `HTTP_TUNNEL` or `SOCKS`. 1.1 ignored a port with another value, such as `socks`.

**On 1.1:** correct it, which opens the port, or remove the port. **One TorProxy that you miss stops the operator from updating every TorProxy in the cluster.** Pods that already run keep running.

## Number of OnionServices

Tor clients reject an address with more than 10 OnionServices behind it, so 2.0 doesn't accept more. A resource that has more keeps its pods, but is `Stalled` until you lower the number. 2.0 doesn't accept none either: a TorIngress with `replicas: 0` can't update its OnionBalance.

**On 1.1:** set it between 1 and 10, also in a HorizontalPodAutoscaler that you manage yourself. To stop publishing an address, delete its TorIngress or OnionBalance.

## Empty target

`kubectl apply` refuses an empty `target`, which tor reads as a port of the pod itself.

**On 1.1:** write `127.0.0.1:<virtport>`, which means the same.

It also refuses values that never worked, such as a port above 65535. A resource that already has one can still be changed, and reports what is wrong as before.

## Configuration Secret

The configuration that the operator generates for tor and Onion Balance is now in a Secret instead of a ConfigMap, because a torrc template can hold credentials, such as a bridge's. Its name ends in the kind, such as `web-onionservice` for the OnionService `web`, so that it no longer clashes with the Secret of an OnionKey with the same name. The operator deletes the ConfigMaps.

| 1.1                                           | 2.0                        |
| --------------------------------------------- | -------------------------- |
| `spec.configMap`                              | `spec.secret`              |
| `spec.onionBalance.configMap` on a TorIngress | `spec.onionBalance.secret` |
| `spec.onionService.configMap` on a TorIngress | `spec.onionService.secret` |

**After upgrading:** rename the field. Until then, Kubernetes ignores `configMap`, so a name, annotations or labels that you set there are back to their defaults, and `kubectl apply` refuses it. A name that you set must not be the name of an OnionKey's Secret.

If you roll back to 1.1, it creates the ConfigMaps again, and the Secrets stay until you delete their resource.

## Onion addresses

An onion address in `onionKey.hostname` must now be exactly as tor writes it: lowercase, with `.onion` at the end, and the right checksum. A resource with another is not ready, with the reason `HostnameMalformed`, and its pods keep running.

**On 1.1:** copy the address again from the `hostname` of its OnionKey.

## Removed fields

A TorIngress's `spec.onionBalance.onionKey.annotations` and `labels` are removed: they were never applied, and `kubectl apply` refuses them.

**On 1.1:** remove them.

## Pod labels

`spec.deployment.labels` and `annotations` now go on the Deployment only. `spec.deployment.podLabels` and `podAnnotations` go on the pods, and changing them restarts the pods.

**After upgrading:** copy those that something selects or reads the pods by, such as a NetworkPolicy or a monitor, into `podLabels` or `podAnnotations`. Until then, the pods don't have them.

## Environment variables

The `tor` container replaces only `${NAME}` in a torrc template, not `$NAME`, so that a relay's fingerprint, such as `$A1B2…`, is kept.

**On 1.1:** write `${NAME}` instead of `$NAME`. 1.1 replaces both.

## Private registry

Every tor pod now also runs the operator's image, in an init container. The chart's `imagePullSecrets` apply only to the operator's own pod.

**On 1.1:** create a pull Secret in each namespace with resources, and set it on each resource. On a TorIngress, set it in both `spec.onionBalance.deployment` and `spec.onionService.deployment`.

```yaml
spec:
  deployment:
    imagePullSecrets:
      - name: registry-credentials
```

## Helm values

**On 1.1:** look through the values you set with `helm get values tor-operator --namespace tor-operator`.

- `onionBalance.image` and `tor.image` are ignored, so the operator would use its default images. Set them in `env` instead:

  ```yaml
  env:
    ONION_BALANCE_IMAGE_REPOSITORY:
      value: registry.example.com/tor-operator
    TOR_IMAGE_REPOSITORY:
      value: registry.example.com/tor-operator
  ```

- An image pull policy must be `Always`, `IfNotPresent` or `Never`. The operator doesn't start with an empty one.
- `clusterRole`, `clusterRoleBinding` and `roleBinding` are now one `rbac.create`, and one `rbac.annotations` for all of them. Each is named after the release, such as `tor-operator`.
  - If you set `clusterRole.name`, delete the chart's ClusterRoleBinding, or with `scope.namespaces` its RoleBindings, just before upgrading: Kubernetes can't change the role that a binding grants. The operator can't reach the Kubernetes API until the upgrade is done.
  - If you created your own ClusterRole with `clusterRole.create: false`, the chart no longer binds it. Set `rbac.create: false`, and create the binding too.
- `service.port` is now `port`, and `service.type` is removed: the chart creates the Service only for `helm test`.

## OpenTelemetry options

The CLI's `--otel-*` options are removed: set the `OTEL_*` environment variables, which they read already. Only `controller run` sends telemetry.

## Your own images

Tor and Onion Balance now run with a read-only root filesystem, and may write only to `/run/tor` and the directory in their `TOR_TMP_DIR` variable.

**On 1.1:** if your image writes elsewhere, set `securityContext.readOnlyRootFilesystem: false` on the `tor` or `onionbalance` container in `spec.deployment.containers`.

## Your own cluster role

**Before upgrading:** allow `create` and `patch` on `events` in the `events.k8s.io` API group. Without it, everything works except [events](../operations/troubleshooting.md).

## Generating a key

`onion-key generate` no longer overwrites a key. It stops when the directory already has one.

**On 1.1:** use a new directory for each key.

## Metrics

**After upgrading:** replace these in your dashboards and alerts:

| 1.1                                        | 2.0                                                                                       |
| ------------------------------------------ | ----------------------------------------------------------------------------------------- |
| `tor_operator_reconcile_duration_seconds`  | `tor_operator.reconcile.duration`                                                         |
| `tor_operator_reconciliations_total`       | The count of `tor_operator.reconcile.duration`                                            |
| `tor_operator_reconciliation_errors_total` | The count of `tor_operator.reconcile.duration` with an `error.type`                       |
| `tor_operator_kubernetes_api_usage_total`  | The count of `tor_operator.kubernetes.request.duration`, which no longer includes watches |

The attribute `controller`, such as `onion-key`, is now `tor_operator.resource.kind`, such as `OnionKey`.

See [OpenTelemetry](../operations/opentelemetry.md#metrics).

## Objects that already exist

1.1 took over an existing object with the name it needed, such as a Secret you made, and later deleted it. 2.0 leaves the object alone, and the new resource is `Stalled` with the reason `NameConflict`. Objects that 1.1 already took over still belong to their resource.

**After upgrading:** choose another name, or delete the object. To use a Secret with your own key, set `autoGenerate: false`.
