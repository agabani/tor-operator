# Container Images

Tor Operator runs three images, built for `linux/amd64` and `linux/arm64` and published at [ghcr.io/agabani/tor-operator](https://github.com/agabani/tor-operator/pkgs/container/tor-operator).

| Image         | Tag                                            | Runs in                                                                                                                    |
| ------------- | ---------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| Tor Operator  | `<version>`                                    | The operator's pod, and the `tor-operator` init container of every OnionBalance, OnionService, TorIngress and TorProxy pod |
| Tor           | `tor-<tor version>.<build>`                    | The `tor` container                                                                                                        |
| Onion Balance | `onion-balance-<onionbalance version>.<build>` | The `onionbalance` container of OnionBalance and TorIngress pods                                                           |

The build number goes up when an image is rebuilt for the same upstream version, for example with a newer OpenSSL. The Onion Balance image shortens onionbalance's timings, so it publishes a changed OnionService within 2 minutes instead of up to 15; the patch is in the image at `/usr/src/onionbalance`. The Tor and Onion Balance images are based on [distroless](https://github.com/GoogleContainerTools/distroless) images and have no shell, so inspect a running `tor` or `onionbalance` container with `kubectl debug` instead of `kubectl exec`. Each release of the operator uses the Tor and Onion Balance images it was tested with: the defaults of `--tor-image-uri` and `--onion-balance-image-uri` in the [command-line help](cli_help.md#tor-operator-controller-run).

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

`imagePullSecrets` applies only to the operator's pod. Each resource's pods pull the images themselves: set its `spec.deployment.imagePullSecrets` too, or on a TorIngress both `spec.onionBalance.deployment.imagePullSecrets` and `spec.onionService.deployment.imagePullSecrets`.

## Using your own Tor or Onion Balance image

Set `TOR_IMAGE_URI` or `ONION_BALANCE_IMAGE_URI` in the Helm values' `env`. The operator starts the `tor` and `onionbalance` containers with its own binary, which an init container copies into the pod, so the image needs only `tor` or `onionbalance` on its `PATH`. Without the timings patch, onionbalance publishes a changed OnionService only after up to 15 minutes.
