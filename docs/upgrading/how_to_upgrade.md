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

Pass the same values, with `-f` or `--set`, as when you installed it, or `--reset-then-reuse-values`, from Helm 3.14, to keep them. Don't use `--reuse-values`, which leaves out the new version's own values. `helm list --namespace tor-operator` shows the version you have.

## Custom resource definitions you manage yourself

This is only for installs with `customResourceDefinition.create: false`, or without the chart. Apply the new version's custom resource definitions before you upgrade the operator:

```shell
docker run --rm ghcr.io/agabani/tor-operator:<version> crd generate \
  | kubectl apply --server-side -f -
```

`--server-side` is needed because the definitions are too large for the annotation that a client-side `kubectl apply` keeps. If you created them with `kubectl create` or another tool, kubectl reports a conflict with that tool the first time: add `--force-conflicts` once.

> **Setting `customResourceDefinition.create: false` on an existing install deletes every resource**, and the keys that the operator generated, because Helm removes the definitions. [Set `helm.sh/resource-policy: keep`](../installation/helm.md#uninstall) with a `helm upgrade` of its own first.

The order matters: the old operator works with the new definitions, but the new operator does not work properly with the old ones, because Kubernetes drops the fields they don't have.

## Restarts

Every upgrade restarts the pods of every OnionBalance, OnionService and TorProxy, because their `tor-operator` init container uses the operator's image. An OnionService or OnionBalance pod starts stopping before its replacement starts. Only a TorIngress's OnionServices overlap their replacements, as they keep serving for 5 minutes as they stop, so that visitors' connections can finish.

## Rolling back

With Helm, stop the operator, so that the two versions don't undo each other's changes, and go back to the revision before the upgrade, which `helm history` lists:

```shell
kubectl scale deployment tor-operator --namespace tor-operator --replicas=0
helm history tor-operator --namespace tor-operator
helm rollback tor-operator <revision> --namespace tor-operator
```

Onion addresses stay the same, and every pod restarts again. Settings that the older version doesn't have are deleted from your resources: apply them again when you upgrade again.

With custom resource definitions you manage yourself, keep the new ones: the old operator works with them.
