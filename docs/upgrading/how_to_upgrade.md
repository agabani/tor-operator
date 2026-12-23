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
mkdir -p crds
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD/crds:/crds" \
    ghcr.io/agabani/tor-operator:<version> crd generate --output /crds
kubectl apply --server-side -f crds/
```

If Helm created them, or you did without `--server-side`, kubectl reports a conflict the first time: add `--force-conflicts` once.

> **Setting `customResourceDefinition.create: false` on an existing install deletes every resource**, and the keys that the operator generated, because Helm removes the definitions. [Set `helm.sh/resource-policy: keep`](../installation/helm.md#uninstall) with a `helm upgrade` of its own first.

Upgrade the operator straight after. Until then, the 1.1 operator can't change what a TorIngress runs, though its pods keep serving. In the other order, Kubernetes drops the new operator's fields that the old definitions don't have.

## Restarts

Every upgrade restarts the pods of every OnionBalance, OnionService and TorProxy, because their `tor-operator` init container uses the operator's image. An OnionService or OnionBalance pod starts stopping before its replacement starts. Only an OnionService behind an OnionBalance, such as a TorIngress's, overlaps its replacement: it keeps serving for 5 minutes as it stops, so that visitors' connections can finish.

## Rolling back

With Helm, stop the operator, so that the two versions don't undo each other's changes, and go back to the revision before the upgrade, which `helm history` lists:

```shell
kubectl scale deployment tor-operator --namespace tor-operator --replicas=0
helm history tor-operator --namespace tor-operator
helm rollback tor-operator <revision> --namespace tor-operator
```

Onion addresses stay the same, and every pod restarts again. Settings that only one of the two versions has are gone from your resources: apply your manifests for the older version.

With custom resource definitions you manage yourself, apply the older version's [the same way](#custom-resource-definitions-you-manage-yourself), after you stop the operator, and before `helm rollback`: the 1.1 operator can't manage a TorIngress with the 2.0 ones.
