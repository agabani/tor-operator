# Tor Operator

Tor Operator runs Tor on Kubernetes.

| To                                                      | Use                                                           |
| ------------------------------------------------------- | ------------------------------------------------------------- |
| Publish a service at an onion address, highly available | [TorIngress](./custom_resource_definitions/toringress.md)     |
| Send your workloads' traffic through Tor                | [TorProxy](./custom_resource_definitions/torproxy.md)         |
| Keep or import the key of an onion address              | [OnionKey](./custom_resource_definitions/onionkey.md)         |
| Publish a service from a single tor instance            | [OnionService](./custom_resource_definitions/onionservice.md) |
| Balance OnionServices you manage under one address      | [OnionBalance](./custom_resource_definitions/onionbalance.md) |

[Getting Started](./getting_started.md) installs the operator and publishes a service in a few minutes.

Source code: [github.com/agabani/tor-operator](https://github.com/agabani/tor-operator)
