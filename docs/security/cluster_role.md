# Security

What the operator can do in your cluster, what the people who use it can do, and how its pods run.

## What the operator can do

The Helm chart grants the operator a ClusterRole, so it works in every namespace.

> **The operator can read, change and delete every Secret in the cluster**, because it stores onion keys in Secrets. Anyone who can run a pod with its service account can do the same. Install it in a namespace that only cluster administrators can use.

It can also:

- Create, read, change and delete ConfigMaps, Services, Deployments and HorizontalPodAutoscalers.
- Create, read, change and delete OnionBalances, OnionKeys and OnionServices, and read TorIngresses and TorProxies.
- Change the status of all five kinds, and create events.

It changes and deletes only objects that it created. If an object it would create already exists, the resource reports [`NameConflict`](../operations/troubleshooting.md#every-kind) instead.

### Only some namespaces

To keep the operator out of every other namespace, and of the Secrets there, list the namespaces it works in:

```yaml
scope:
  namespaces:
    - blog
    - shop
```

The chart then grants the ClusterRole's permissions only in these namespaces, with a RoleBinding in each. Create the namespaces first. The operator ignores resources in other namespaces, so they get no status.

When you take a namespace off the list, its tor pods keep running and its resources keep their last status, but the operator no longer manages them.

Add the operator's own namespace to the list to use [`helm test`](../installation/helm.md#test). For more than a few dozen namespaces, leave the list empty: the operator opens 20 connections for each one in it.

### Your own ClusterRole

With `rbac.create: false`, the chart creates no ClusterRole or binding. Create a ClusterRole with the same rules yourself, and bind it to the operator's service account, which `serviceAccount.name` can set. The chart's template:

```yaml
{{#include ../../charts/tor-operator/templates/clusterrole.yaml}}
```

## Who may create resources

Anyone who can create an OnionBalance, OnionService, TorIngress or TorProxy can run any container in that namespace through its `deployment` settings, and read the namespace's Secrets from it. Grant it only to people who may create Deployments there.

[Pod Security Admission](https://kubernetes.io/docs/concepts/security/pod-security-admission/) applies to these pods as it does to any other.

## How the pods run

By default the pods meet the `restricted` [Pod Security Standard](https://kubernetes.io/docs/concepts/security/pod-security-standards/): they run as a user other than root, with no capabilities, a read-only root filesystem and the `RuntimeDefault` seccomp profile. They have no service account token. `spec.deployment` can change all of these.

A container that you add to a pod and that mounts the `run-tor` volume can [control tor](../templating/control_socket.md).

## Who can use a TorProxy

A TorProxy has no password: every pod in the cluster that can reach its Service can send traffic through it, even when a NetworkPolicy stops that pod from reaching the internet itself. To limit it to pods of your choice, select the TorProxy's pods in a NetworkPolicy:

```yaml
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: proxy
spec:
  podSelector:
    matchLabels:
      app.kubernetes.io/component: tor-proxy
      app.kubernetes.io/instance: proxy # the TorProxy's name
  ingress:
    - from:
        - podSelector:
            matchLabels:
              example.com/uses-tor: "true"
```

## What Tor does not hide

- Tor hides where a published service runs, but the service can still give it away, for example in an error page, a redirect or an email.
- A TorProxy carries only the traffic sent to it. A workload that resolves names itself, or falls back to a direct connection, reveals what it connects to.

## Reporting a vulnerability

See the [security policy](https://github.com/agabani/tor-operator/security/policy).
