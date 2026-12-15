# Tor Operator

Tor Operator publishes your Kubernetes services at onion addresses, with a [TorIngress](https://agabani.github.io/tor-operator/docs/custom_resource_definitions/toringress.html), and sends your workloads' traffic through Tor, with a [TorProxy](https://agabani.github.io/tor-operator/docs/custom_resource_definitions/torproxy.html).

## Documentation

Configuration, every resource, troubleshooting and upgrading: [agabani.github.io/tor-operator/docs](https://agabani.github.io/tor-operator/docs/)

<!-- ANCHOR: installation -->

## Installation

1.  Add the chart repository.

    ```shell
    helm repo add agabani-tor-operator https://agabani.github.io/tor-operator
    ```

1.  Update the chart repository.

    ```shell
    helm repo update agabani-tor-operator
    ```

1.  Install the Tor Operator.

    ```shell
    helm upgrade tor-operator agabani-tor-operator/tor-operator \
        --create-namespace \
        --install \
        --namespace tor-operator
    ```

1.  Test the Tor Operator.

    ```shell
    helm test tor-operator --namespace tor-operator
    ```

    The test publishes an onion service and fetches it through Tor, which takes a few minutes and needs the cluster to reach the Tor network.

<!-- ANCHOR_END: installation -->

<!-- ANCHOR: custom-resources -->

## Publishing a Service

A TorIngress publishes your service at an onion address.

1.  Prepare an onion key.

    -   New key:

        1.  Generate a key. Its `hostname` file is your onion address.

            ```shell
            mkdir tor-ingress-example
            docker run --rm --user "$(id -u):$(id -g)" -v "$PWD/tor-ingress-example:/keys" \
                ghcr.io/agabani/tor-operator:1.1.0 onion-key generate --output /keys
            ```

        1.  Back up the three files somewhere safe, outside the cluster.

            > **If you lose these files, you lose this address.** Nobody, not even you, can publish at it again, and anyone you gave it to can no longer reach you.

    -   Existing key:

        1.  Put its `hostname`, `hs_ed25519_public_key` and `hs_ed25519_secret_key` files in a `tor-ingress-example` directory.

1.  Create a `Secret` from the key.

    ```shell
    kubectl create secret generic tor-ingress-example --from-file=tor-ingress-example/
    ```

1.  Create an `OnionKey` that refers to the `Secret`.

    ```yaml
    # onionkey.yaml
    apiVersion: tor.agabani.co.uk/v1
    kind: OnionKey
    metadata:
      name: tor-ingress-example
    spec:
      secret:
        name: tor-ingress-example
    ```

    Apply it:

    ```shell
    kubectl apply -f onionkey.yaml
    ```

1.  Create a `TorIngress`, changing `example:80` to your service's `host:port`.

    ```yaml
    # toringress.yaml
    apiVersion: tor.agabani.co.uk/v1
    kind: TorIngress
    metadata:
      name: tor-ingress-example
    spec:
      onionBalance:
        onionKey:
          name: tor-ingress-example
      onionService:
        ports:
          - target: example:80
            virtport: 80
    ```

    `virtport` is the port on the onion address. It runs 3 OnionServices; to scale them with load, see [HorizontalPodAutoscaler](https://agabani.github.io/tor-operator/docs/custom_resource_definitions/toringress.html#horizontalpodautoscaler).

    Apply it:

    ```shell
    kubectl apply -f toringress.yaml
    ```

1.  Wait until it is ready, then read its onion address from the `HOSTNAME` column.

    ```shell
    kubectl wait toringress/tor-ingress-example --for=condition=Ready --timeout=15m
    kubectl get toringress tor-ingress-example
    ```

    If it does not become ready, see [Troubleshooting](https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html).

## Sending Traffic Through Tor

A TorProxy sends your workloads' traffic through Tor.

1.  Create a `TorProxy`.

    ```yaml
    # torproxy.yaml
    apiVersion: tor.agabani.co.uk/v1
    kind: TorProxy
    metadata:
      name: tor-proxy-example
    spec:
      service:
        ports:
          - name: http-tunnel
            port: 1080
            protocol: HTTP_TUNNEL
          - name: socks
            port: 9050
            protocol: SOCKS
    ```

    Apply it:

    ```shell
    kubectl apply -f torproxy.yaml
    ```

1.  Wait until it is ready.

    ```shell
    kubectl wait torproxy/tor-proxy-example --for=condition=Ready --timeout=15m
    ```

    If it does not become ready, see [Troubleshooting](https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html).

1.  Check that traffic goes through Tor. The answer includes `"IsTor":true`.

    ```shell
    kubectl run tor-proxy-test --rm -i --restart=Never --image=curlimages/curl -- -sS \
        --socks5-hostname tor-proxy-example:9050 https://check.torproject.org/api/ip
    ```

    Your workloads use the `tor-proxy-example` Service the same way: SOCKS on port 9050, or the HTTP tunnel on port 1080 (`curl --proxy http://tor-proxy-example:1080`). From another namespace, use `tor-proxy-example.<namespace>`.

<!-- ANCHOR_END: custom-resources -->
