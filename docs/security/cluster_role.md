# Cluster Role

The Helm chart grants the operator a ClusterRole, so it works in every namespace. The operator can:

- Create, read, change and delete ConfigMaps, Secrets, Services, Deployments and HorizontalPodAutoscalers.
- Create, read, change and delete OnionBalances, OnionKeys and OnionServices, and read TorIngresses and TorProxies.
- Change the status of all five kinds, and create events.

With `clusterRole.create: false`, create a ClusterRole with the same rules yourself, and set `clusterRole.name` to its name.

The chart's template:

```yaml
{{#include ../../charts/tor-operator/templates/clusterrole.yaml}}
```
