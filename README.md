# Tor Operator

Tor Operator runs Tor on Kubernetes: it publishes your services at onion addresses, and sends your workloads' traffic through Tor.

| To                                                      | Use                                                                                                   |
| ------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| Publish a service at an onion address, highly available | [TorIngress](https://agabani.github.io/tor-operator/docs/custom_resource_definitions/toringress.html) |
| Send your workloads' traffic through Tor                | [TorProxy](https://agabani.github.io/tor-operator/docs/custom_resource_definitions/torproxy.html)     |

## Installation

You need Kubernetes 1.33 or newer, and Helm.

```shell
helm repo add agabani-tor-operator https://agabani.github.io/tor-operator
helm upgrade tor-operator agabani-tor-operator/tor-operator \
    --create-namespace \
    --install \
    --namespace tor-operator
```

Then follow [Getting Started](https://agabani.github.io/tor-operator/docs/getting_started.html) to publish a service or send traffic through Tor.

## Documentation

- [All documentation](https://agabani.github.io/tor-operator/docs/)
- [Troubleshooting](https://agabani.github.io/tor-operator/docs/operations/troubleshooting.html)
- [How to upgrade](https://agabani.github.io/tor-operator/docs/upgrading/how_to_upgrade.html)
- [Changelog](CHANGELOG.md)
- [Security](SECURITY.md)
- [Contributing](CONTRIBUTING.md)

## License

[MIT](LICENSE)
