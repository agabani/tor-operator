# Container Images

Tor Operator runs three images, built for `linux/amd64` and `linux/arm64` and published at [ghcr.io/agabani/tor-operator](https://github.com/agabani/tor-operator/pkgs/container/tor-operator).

| Image         | Tag                                            | Runs in                                                                                                                                                               |
| ------------- | ---------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Tor Operator  | `<version>`                                    | The operator's pod, and in every OnionBalance, OnionService and TorProxy pod, the `tor-operator` init container and, with `spec.metrics`, the `tor-metrics` container |
| Tor           | `tor-<tor version>.<build>`                    | The `tor` container                                                                                                                                                   |
| Onion Balance | `onion-balance-<onionbalance version>.<build>` | The `onionbalance` container of every OnionBalance pod                                                                                                                |

The build number goes up when an image is rebuilt for the same upstream version, for example with a newer OpenSSL. Each release of the operator uses the Tor and Onion Balance images it was tested with: the defaults of `--tor-image-uri` and `--onion-balance-image-uri` in the [command-line help](cli_help.md#tor-operator-controller-run).

The images have no shell or tools such as `sleep`, so inspect a running container with `kubectl debug` instead of `kubectl exec`.

## Verifying an image

Each image is signed with where and how it was built. Check it with the [GitHub CLI](https://cli.github.com):

```shell
gh attestation verify oci://ghcr.io/agabani/tor-operator:<tag> \
  --signer-workflow agabani/tor-operator/.github/workflows/release-image.yaml \
  --source-ref <ref> \
  --repo agabani/tor-operator
```

`<ref>` is `refs/tags/v<version>` for the operator's image, and `refs/heads/main` for the Tor and Onion Balance images.

Add `--predicate-type https://spdx.dev/Document/v2.3` to check the list of what the image contains, its SBOM, and `--format json` to read it.

## Using your own registry

Copy the three images with their tags, then point the operator at your registry in the Helm values. The tags stay those of the release:

```yaml
image:
  repository: registry.example.com/tor-operator
imagePullSecrets:
  - name: registry-example
env:
  ONION_BALANCE_IMAGE_REPOSITORY:
    value: registry.example.com/tor-operator
  TOR_IMAGE_REPOSITORY:
    value: registry.example.com/tor-operator
```

To change the image of one resource's containers, set `image` and `imagePullPolicy` on its `tor`, `tor-metrics`, `onionbalance` or `tor-operator` container.

`imagePullSecrets` applies only to the operator's pod. Each resource's pods pull the images themselves: set its `spec.deployment.imagePullSecrets` too, or on a TorIngress both `spec.onionBalance.deployment.imagePullSecrets` and `spec.onionService.deployment.imagePullSecrets`.

## Using your own Tor or Onion Balance image

Set `TOR_IMAGE_URI` or `ONION_BALANCE_IMAGE_URI` in the Helm values' `env`. The operator starts the `tor` and `onionbalance` containers with its own binary, which an init container copies into the pod, so the image needs only `tor` or `onionbalance` on its `PATH`.

Upstream onionbalance takes up to 15 minutes to publish a changed OnionService. The operator's image has a patch that shortens this to 5 minutes; it is in the image at `/usr/src/onionbalance`. To change how often it looks for changes, set these on the `onionbalance` container in `spec.deployment.containers`, in seconds:

| Environment variable                              | Default | How often Onion Balance                                        |
| ------------------------------------------------- | ------- | -------------------------------------------------------------- |
| `ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY`         | `180`   | Asks the Tor network for its OnionServices' descriptors        |
| `ONIONBALANCE_PUBLISH_DESCRIPTOR_CHECK_FREQUENCY` | `30`    | Publishes its own descriptor, if an OnionService's has changed |
