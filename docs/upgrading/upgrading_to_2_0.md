# Upgrading to 2.0

Check which changes affect you, prepare on 1.1 where you can, then [upgrade](how_to_upgrade.md). On 1.0, upgrade to 1.1 first: it has no breaking changes, and some steps below need it.

| Change                                                                      | Affects                                                                  | Prepare on 1.1           |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------ | ------------------------ |
| [Probes and the restart](#probes-and-the-restart)                           | Every resource: its pods restart, and become ready once tor bootstraps   | Only for your own probes |
| [TorProxy port protocols](#torproxy-port-protocols)                         | TorProxies with a port `protocol` other than `HTTP_TUNNEL` or `SOCKS`    | Yes                      |
| [Status readers](#status-readers)                                           | Scripts, `kubectl wait`, dashboards, alerts and Argo CD that read status | Argo CD                  |
| [Private registry](#private-registry-for-the-operator-image)                | Clusters that pull the operator's image from a private registry          | Yes                      |
| [Tor's default SOCKS port](#tors-default-socks-port)                        | Containers that use `127.0.0.1:9050` next to tor                         | Yes                      |
| [A ControlPort in the torrc template](#a-controlport-in-the-torrc-template) | Templates with a `ControlPort` and no password                           | Yes, except OnionBalance |
| [The onionbalance ControlPort](#the-onionbalance-controlport-1270016666)    | Containers that use `127.0.0.1:6666` in OnionBalance pods                | No                       |
| [Pod Security](#pod-security)                                               | Your containers that set a `securityContext` or escalate privileges      | Yes                      |
| [Service account token](#service-account-token)                             | Your containers that call the Kubernetes API from the operator's pods    | No                       |
| [Objects that already exist](#objects-that-already-exist)                   | New resources with the name of an object that something else created     | No                       |
| [More than 10 OnionServices](#more-than-10-onionservices)                   | TorIngresses and OnionBalances with more than 10 OnionServices           | Yes                      |
| [Generating a key](#generating-a-key)                                       | Scripts that run `onion-key generate` into the same directory again      | Yes                      |
| [Old Helm image values](#old-helm-image-values)                             | Installs that set `onionBalance.image` or `tor.image`                    | Yes                      |
| [Image pull policies](#image-pull-policies)                                 | Installs that set an empty image pull policy                             | Yes                      |

The [changelog](../changelog.md) lists every change.

## Probes and the restart

**Who is affected:** every OnionBalance, OnionService, TorIngress and TorProxy.

Upgrading changes every pod template, so every Deployment rolls out new pods. Every later operator upgrade does so again, because the `tor-operator` init container uses the operator's image. The Deployments use Kubernetes' default rolling update: a Deployment with fewer than four replicas starts a new pod before it stops an old one.

The `tor` container's probes change:

| Probe     | 1.1                                                              | 2.0                                                                     |
| --------- | ---------------------------------------------------------------- | ----------------------------------------------------------------------- |
| Readiness | tor accepts connections on `127.0.0.1:9050`                      | tor has bootstrapped                                                    |
| Liveness  | the same, and tor is restarted after 3 failed checks, about 30 s | tor answers on its control socket, and is restarted after 6, about 60 s |
| Timeout   | 1 s                                                              | 5 s                                                                     |

A pod is therefore Ready only once tor has bootstrapped, and a rollout waits for it.

**How to find out:** 1.1 ignored a `livenessProbe` or `readinessProbe` that you set on the `tor` container in `spec.deployment.containers`; 2.0 uses it. This lists the resources that set one, including a TorIngress's OnionBalance and OnionServices. It needs [jq](https://jqlang.org).

```shell
kubectl get onionbalances,onionservices,torproxies -A -o json \
  | jq -r '.items[] | select(any(.spec.deployment.containers[]?; .name == "tor" and (.livenessProbe or .readinessProbe))) | "\(.kind)\t\(.metadata.namespace)\t\(.metadata.name)"'
```

**What to do, on 1.1:** check each probe it lists. A probe on `127.0.0.1:9050` fails in 2.0 unless the template keeps [tor's default SOCKS port](#tors-default-socks-port), and a failing liveness probe keeps restarting tor. Remove it, or keep only its timings, such as `failureThreshold`: 2.0 fills in its own check and any timing left unset. For a TorIngress's OnionBalance or OnionServices, change `spec.onionBalance` or `spec.onionService` on the TorIngress, which overwrites them.

To make a TorProxy Ready once tor accepts connections, before it has bootstrapped, as in 1.1, probe its `SOCKS` port. 1.1 ignores the probe, so it can be set before upgrading:

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: TorProxy
metadata:
  name: example
spec:
  deployment:
    containers:
      - name: tor
        readinessProbe:
          tcpSocket:
            port: socks
  service:
    ports:
      - name: socks
        port: 9050
        protocol: SOCKS
```

## TorProxy port protocols

**Who is affected:** TorProxies with a port whose `protocol` isn't exactly `HTTP_TUNNEL` or `SOCKS`, such as `socks`.

1.1 ignored such a port. 2.0 can't read the TorProxy, and **one that you miss stops the operator from updating every TorProxy in the cluster**. Pods that already run keep running.

**How to find out:** look for any other value under `PROTOCOLS`.

```shell
kubectl get torproxies -A \
  -o custom-columns='NAMESPACE:.metadata.namespace,NAME:.metadata.name,PROTOCOLS:.spec.service.ports[*].protocol'
```

**What to do, on 1.1:** correct the `protocol`, which opens the port, or remove the port.

## Status readers

**Who is affected:** anything that reads the status of these resources: scripts, `kubectl wait`, dashboards, alerts and Argo CD health checks.

| 1.1                                                                                       | 2.0                                                                                                          |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `State` column: `status.summary.Initialized`, or `status.summary.Ready` on an OnionKey    | `Ready` and `Reason` columns, and `Message` with `-o wide`                                                   |
| `status.summary`                                                                          | the `Ready` condition's `status`, `reason` and `message`                                                     |
| `Initialized` condition                                                                   | `Ready` condition, which an OnionKey already had                                                             |
| `OnionKey`, `Torrc`, `Port`, `OnionBalanceOnionKey` and `OnionServiceOnionKey` conditions | the `Ready` condition's reason, see [Reasons](../operations/troubleshooting.md#what-to-do-about-each-reason) |
| `SecretKeyNotFound`, `PublicKeyNotFound` and `HostnameNotFound` reasons on an OnionKey    | `SecretKeyMissing`, `PublicKeyMissing` and `HostnameMissing`                                                 |
|                                                                                           | `status.observedGeneration`, and the `Reconciling` and `Stalled` conditions                                  |

**How to find out:** search scripts, dashboards, alerts and pipelines for `summary`, `Initialized`, the removed condition types and the renamed reasons. Argo CD's health checks are in its `argocd-cm` ConfigMap:

```shell
kubectl get configmap argocd-cm -n argocd -o yaml | grep -n tor.agabani.co.uk
```

**What to do:**

- `kubectl wait --for=condition=Initialized` times out in 2.0, because the condition no longer exists. After upgrading, wait for `--for=condition=Ready`, as in [kubectl wait](../operations/automation.md#kubectl-wait). For an OnionKey, `Ready` works on 1.1 too.
- Scripts read the `Ready` condition instead of `status.summary`, for example `kubectl get onionservice example -o jsonpath='{.status.conditions[?(@.type=="Ready")].status}'`.
- Flux and other kstatus users need no configuration in 2.0, see [Flux and other kstatus users](../operations/automation.md#flux-and-other-kstatus-users).
- Argo CD: on 1.1, replace the health check with this one, which reads the status of 1.1 and 2.0. After upgrading, the health check in [Argo CD](../operations/automation.md#argo-cd) is enough.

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

## Private registry for the operator image

**Who is affected:** clusters that pull the operator's image, `ghcr.io/agabani/tor-operator`, from a private registry.

In 2.0, every OnionBalance, OnionService and TorProxy pod, and so every TorIngress pod, has a `tor-operator` init container that uses the operator's image. The pod pulls it with the pull secrets set on the resource. The Helm chart's `imagePullSecrets` apply only to the operator's own pod, in the operator's namespace.

**How to find out:** the operator's pod has pull secrets.

```shell
kubectl get deployments -A -l app.kubernetes.io/name=tor-operator \
  -o custom-columns='NAMESPACE:.metadata.namespace,NAME:.metadata.name,IMAGE:.spec.template.spec.containers[0].image,PULL_SECRETS:.spec.template.spec.imagePullSecrets[*].name'
```

These list the pull secrets each resource sets:

```shell
kubectl get onionbalances,onionservices,torproxies -A \
  -o custom-columns='KIND:.kind,NAMESPACE:.metadata.namespace,NAME:.metadata.name,PULL_SECRETS:.spec.deployment.imagePullSecrets[*].name'
kubectl get toringresses -A \
  -o custom-columns='NAMESPACE:.metadata.namespace,NAME:.metadata.name,ONION_BALANCE:.spec.onionBalance.deployment.imagePullSecrets[*].name,ONION_SERVICE:.spec.onionService.deployment.imagePullSecrets[*].name'
```

**What to do, on 1.1:** create a pull Secret for the registry in each namespace with resources, and set it on each resource. On 1.1 the pods use it for the `tor` and `onionbalance` images only, so it changes nothing until the upgrade.

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  deployment:
    imagePullSecrets:
      - name: registry-credentials
```

A TorIngress sets it twice, in `spec.onionBalance.deployment.imagePullSecrets` and `spec.onionService.deployment.imagePullSecrets`.

## Tor's default SOCKS port

**Who is affected:** pods with another container that sends traffic through tor's default SOCKS port, `127.0.0.1:9050`: OnionBalance, OnionService and TorIngress pods, and TorProxy pods without a `SOCKS` port.

In 2.0, the generated torrc closes that port with `SocksPort 0`, unless the torrc template sets `SocksPort`. A TorProxy with a `SOCKS` port is not affected: tor listens on `0.0.0.0:9050`, which includes `127.0.0.1:9050`.

**How to find out:** look for containers other than `tor` and `onionbalance` that connect to `127.0.0.1:9050`. This lists the containers each resource adds or changes, including those of a TorIngress's OnionBalance and OnionServices:

```shell
kubectl get onionbalances,onionservices -A \
  -o custom-columns='KIND:.kind,NAMESPACE:.metadata.namespace,NAME:.metadata.name,CONTAINERS:.spec.deployment.containers[*].name'
kubectl get torproxies -A \
  -o custom-columns='NAMESPACE:.metadata.namespace,NAME:.metadata.name,SOCKS_PORTS:.spec.service.ports[?(@.protocol=="SOCKS")].port,CONTAINERS:.spec.deployment.containers[*].name'
```

**What to do:** send outbound traffic through a [TorProxy](../custom_resource_definitions/torproxy.md) instead. To keep the port, add it to the torrc template, on 1.1: it is tor's default there, so nothing changes until the upgrade.

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  torrc:
    template: |
      SocksPort 127.0.0.1:9050
```

If the resource already has a template, add the line to it. A TorIngress sets it in `spec.onionBalance.torrc.template` or `spec.onionService.torrc.template`, not on its OnionBalance or OnionServices, which it overwrites. Don't add it to a TorProxy with a `SOCKS` port: tor would fail to start, because `0.0.0.0:9050` already includes `127.0.0.1:9050`.

## A ControlPort in the torrc template

**Who is affected:** resources whose torrc template sets a `ControlPort` without `HashedControlPassword`, so that another container can control tor over TCP.

In 2.0, the generated torrc sets `CookieAuthentication 1` for its control socket, and tor applies it to every control listener. A client that sends no password to the template's `ControlPort` gets `515 Authentication failed`.

**How to find out:** this lists the resources whose template sets a `ControlPort`, including a TorIngress's OnionBalance and OnionServices. It needs [jq](https://jqlang.org).

```shell
kubectl get onionbalances,onionservices,torproxies -A -o json \
  | jq -r '.items[] | select(.spec.torrc.template // "" | test("(^|\\n)[ \\t]*[+/]?controlport[ \\t]"; "i")) | "\(.kind)\t\(.metadata.namespace)\t\(.metadata.name)"'
```

**What to do:** move the container to the control socket, which is recommended. Otherwise, give the `ControlPort` a password, or turn authentication off.

The control socket needs 2.0: after upgrading, set up the container as in [Control Socket](../templating/control_socket.md), and remove the `ControlPort` from the template.

To keep the `ControlPort`, hash a password with `tor --hash-password`, add the hash to the template, and have the container send `AUTHENTICATE "<password>"`:

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  torrc:
    template: |
      ControlPort 127.0.0.1:9051
      HashedControlPassword 16:<hash>
```

For an OnionService or a TorProxy, set the password on 1.1. For an OnionBalance, set it when you upgrade, not before: on 1.1, its `onionbalance` container controls tor through `ControlPort 127.0.0.1:6666` without a password, and a password stops it. A TorIngress sets the template in `spec.onionBalance.torrc.template` or `spec.onionService.torrc.template`.

To keep the `ControlPort` without a password, as in 1.1, switch the template to the `Placeholder` engine and turn cookie authentication off after the generated lines. With the default `Prepend` engine, the generated `CookieAuthentication 1` comes last, and tor keeps the last value.

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  torrc:
    templateEngine: Placeholder
    template: |
      ControlPort 127.0.0.1:9051
      %{generated}
      CookieAuthentication 0
```

This also turns authentication off on the control socket, so any container in the pod can control tor without a password. 1.1 has the `Placeholder` engine and doesn't authenticate, so you can make this change before upgrading.

## The onionbalance ControlPort, 127.0.0.1:6666

**Who is affected:** OnionBalance pods, including a TorIngress's, with another container that controls tor through `ControlPort 127.0.0.1:6666`, which 1.1 generated for the `onionbalance` container.

In 2.0, the generated torrc no longer has it: the `onionbalance` container controls tor over the control socket.

**How to find out:** this lists the OnionBalances whose containers mention `6666` anywhere, such as in their arguments or environment. It needs [jq](https://jqlang.org).

```shell
kubectl get onionbalances -A -o json \
  | jq -r '.items[] | select(.spec.deployment.containers // [] | tostring | test("6666")) | "\(.metadata.namespace)\t\(.metadata.name)"'
```

**What to do, after upgrading:** move the container to the control socket, or to a `ControlPort` with a password in the template, as in [A ControlPort in the torrc template](#a-controlport-in-the-torrc-template). Neither can be prepared on 1.1: the control socket needs 2.0, and on 1.1 a password stops the `onionbalance` container. Change the OnionBalance, or a TorIngress's `spec.onionBalance`, right after upgrading the operator: until then, the container can't control tor.

## Pod Security

**Who is affected:** your own containers and init containers in OnionBalance, OnionService and TorProxy pods, and so in TorIngress pods, that set a `securityContext`, run setuid programs, or make system calls that the container runtime's default seccomp profile blocks; and your own Tor or Onion Balance image if it writes outside `TOR_TMP_DIR` and `/run/tor`.

In 1.1, the operator replaced each container's `securityContext` with its own, which only dropped all capabilities. In 2.0, it keeps the container's `securityContext` and fills in only what is unset: `allowPrivilegeEscalation: false`, and dropping all capabilities. On its own `tor`, `onionbalance` and `tor-operator` containers it also fills in `readOnlyRootFilesystem: true`, and mounts an `emptyDir` volume at the `tor` and `onionbalance` containers' `TOR_TMP_DIR`, so they write only to volumes in the pod. Pods also get the `RuntimeDefault` seccomp profile unless they set their own. Pods then meet the `restricted` [Pod Security Standard](https://kubernetes.io/docs/concepts/security/pod-security-standards/).

**How to find out:** this lists the containers each resource adds or changes, and the ones that set a `securityContext`:

```shell
kubectl get onionbalances,onionservices,torproxies -A \
  -o custom-columns='KIND:.kind,NAMESPACE:.metadata.namespace,NAME:.metadata.name,CONTAINERS:.spec.deployment.containers[*].name,INIT_CONTAINERS:.spec.deployment.initContainers[*].name,SECURITY_CONTEXT:.spec.deployment.containers[?(@.securityContext)].name'
```

A `securityContext` that 1.1 ignored applies in 2.0. Check that it still runs the container as tor's user if it uses the [control socket](../templating/control_socket.md). An image that writes elsewhere needs `readOnlyRootFilesystem: false` on its `tor` or `onionbalance` container. If the container's `TOR_TMP_DIR` comes from a Secret or ConfigMap, the volume is mounted at `/tmp/tor`, so set the value directly instead.

**What to do, on 1.1:** set what the container needs on the resource. 1.1 ignores the container's `securityContext` and keeps the pod's, so nothing changes until the upgrade.

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  deployment:
    containers:
      - name: example
        securityContext:
          allowPrivilegeEscalation: true
    securityContext:
      seccompProfile:
        type: Unconfined
```

A TorIngress sets it in `spec.onionBalance.deployment` or `spec.onionService.deployment`.

## Service account token

**Who is affected:** your own containers in OnionBalance, OnionService, TorIngress and TorProxy pods that call the Kubernetes API with the pod's service account token.

In 2.0, these pods no longer mount the token of their namespace's default service account, because `tor` and `onionbalance` don't use it.

**What to do, after upgrading:** set `spec.deployment.automountServiceAccountToken: true`, or on a TorIngress, in `spec.onionBalance.deployment` or `spec.onionService.deployment`. 1.1 doesn't have this setting.

## Objects that already exist

**Who is affected:** resources that you create or rename after upgrading, when an object with the name the operator needs already exists, and you or something else created it. For example, an OnionKey with `autoGenerate: true` whose `secret.name` is a Secret you made.

In 1.1, the operator took the object over: it overwrote it, and deleted it together with the resource. In 2.0, it leaves the object alone, and the resource is `Stalled` with the reason `NameConflict`. Objects that 1.1 already took over still belong to their resource, so nothing changes for them.

**What to do:** choose another name, or delete the object if you no longer need it. To use a Secret with your own key, set `autoGenerate: false`.

## More than 10 OnionServices

**Who is affected:** TorIngresses with `spec.onionService.replicas` or `spec.horizontalPodAutoscaler.maxReplicas` above 10, and OnionBalances with more than 10 `spec.onionServices`.

Tor clients reject an address that balances more than 10 OnionServices, so adding more makes it unreachable instead of faster. 2.0 doesn't accept more than 10. A resource that already asks for more keeps its pods, but is `Stalled` with the reason `TooManyOnionServices`, and the operator applies no more of its changes.

**How to find out:**

```shell
kubectl get toringresses -A \
  -o custom-columns='NAMESPACE:.metadata.namespace,NAME:.metadata.name,REPLICAS:.spec.onionService.replicas,MAX_REPLICAS:.spec.horizontalPodAutoscaler.maxReplicas'

kubectl get onionbalances -A
```

**What to do, on 1.1:** lower them to 10 or less, also in a HorizontalPodAutoscaler that you manage yourself.

## Generating a key

**Who is affected:** scripts that run `tor-operator onion-key generate` into a directory that already has a key.

In 1.1, the command replaced the key, and so lost its address. In 2.0, it stops with an error and leaves the files as they are.

**What to do, on 1.1:** use a new directory for each key, or delete the old files first.

## Old Helm image values

**Who is affected:** installs that set the deprecated Helm values `onionBalance.image` or `tor.image`.

2.0 ignores them without a warning, so the operator would go back to its default Tor and Onion Balance images.

**How to find out:** this shows the values you set. Look for `image` under `onionBalance` or `tor`.

```shell
helm get values tor-operator --namespace tor-operator
```

**What to do, on 1.1:** move each one to `env`, where `repository`, `tag` and `pullPolicy` become `*_IMAGE_REPOSITORY`, `*_IMAGE_TAG` and `*_IMAGE_PULL_POLICY`:

```yaml
env:
  ONION_BALANCE_IMAGE_REPOSITORY:
    value: registry.example.com/tor-operator
  TOR_IMAGE_REPOSITORY:
    value: registry.example.com/tor-operator
```

## Image pull policies

**Who is affected:** installs that set the Helm chart's `image.pullPolicy`, a `--*-image-pull-policy` option or its environment variable to an empty value, which 1.1 passed on to Kubernetes to choose its default.

In 2.0, these options accept only `Always`, `IfNotPresent` or `Never`, and the operator doesn't start with another value.

**How to find out:** this lists the operator's environment variables and arguments that mention a pull policy. An empty one shows as `NAME=`, or as `""` after its `--*-image-pull-policy` argument:

```shell
kubectl get deployments -A -l app.kubernetes.io/name=tor-operator \
  -o jsonpath='{range .items[*].spec.template.spec.containers[*]}{range .env[*]}{.name}={.value}{"\n"}{end}{.args}{"\n"}{end}' \
  | grep -i pull
```

**What to do, on 1.1:** set each one to `IfNotPresent`, the default, or to `Always` or `Never`.
