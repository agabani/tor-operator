# How to Upgrade

Upgrade the custom resource definitions first, then the operator. Before you start, read the guide for the version you are upgrading to: [Upgrading to 2.0](upgrading_to_2_0.md).

## Helm

The chart includes the custom resource definitions, so `helm upgrade` updates them together with the operator:

```shell
helm repo update agabani-tor-operator
helm upgrade tor-operator agabani-tor-operator/tor-operator \
    --namespace tor-operator \
    --version <version>
```

Pass the same values, with `-f` or `--set`, as when you installed it. `helm list --namespace tor-operator` shows the version you have.

## Custom resource definitions you manage yourself

If you install the chart with `customResourceDefinition.create: false`, or install the operator without the chart, apply the new version's custom resource definitions before you upgrade the operator:

```shell
docker run --rm ghcr.io/agabani/tor-operator:<version> crd generate \
  | kubectl apply --server-side -f -
```

`--server-side` is needed because the definitions are too large for the annotation that a client-side `kubectl apply` keeps. If you created them with `kubectl create` or another tool, kubectl reports a conflict with that tool the first time: add `--force-conflicts` once.

The old operator keeps working with the new definitions while you upgrade it. The other way round does not: Kubernetes drops fields that the old definitions don't have, with only a warning in the operator's log. The new operator's status then misses fields such as `status.observedGeneration`, the new printer columns don't show, and `kubectl apply` rejects a resource that sets a new field with `unknown field`.

## Restarts

Every upgrade restarts the pods of every OnionBalance, OnionService, TorIngress and TorProxy, because their `tor-operator` init container uses the operator's image. The Deployments use Kubernetes' default rolling update: a Deployment with fewer than four replicas starts a new pod before it stops an old one.
