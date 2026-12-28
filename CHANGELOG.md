<!-- next-header -->

## [Unreleased] - ReleaseDate

<!-- ANCHOR: releases -->

## [2.0.2] - 2026-12-28

### Fixed

- An OnionService or OnionBalance staying offline after its tor lost the Tor network for days, until tor was restarted.

## [2.0.1] - 2026-12-27

### Changed

- A TorProxy's pod stays ready once tor has connected to the Tor network, even if tor later loses the connection.

### Fixed

- A TorProxy that no client had used for days staying not ready until tor was restarted.

## [2.0.0] - 2026-12-23

### Breaking

[Upgrading to 2.0](https://agabani.github.io/tor-operator/docs/upgrading/upgrading_to_2_0.html) shows which changes affect you, and what to do.

- **Kubernetes:** 1.33 or newer. Helm refuses to install the chart on a version older than 1.30, which the definitions need.
- **Status:** a `Ready` condition, with `Reconciling` or `Stalled`, replaces `status.summary`, the `Initialized` condition and the per-dependency conditions. `kubectl get` shows `Ready` and `Reason` instead of `State`, and no longer an OnionBalance's number of OnionServices.
- **OnionKey reasons:** `SecretKeyNotFound`, `PublicKeyNotFound` and `HostnameNotFound` are now `SecretKeyMissing`, `PublicKeyMissing` and `HostnameMissing`.
- **Existing objects:** the operator no longer overwrites, and later deletes, an object that it didn't create. The resource that needs the name is `Stalled` with the reason `NameConflict`.
- **Configuration in a Secret:** the configuration that the operator generates for tor and Onion Balance is in a Secret named after the resource and its kind, such as `web-onionservice`, instead of a ConfigMap, because it can hold onion addresses, which anyone who can read ConfigMaps could see. `spec.configMap` is now `spec.secret`.
- **Torrc templates:** the `tor` container replaces only `${NAME}` with an environment variable, not `$NAME`.
- **At most 10 OnionServices per address:** tor clients reject an address with more. A resource from before 2.0 that asks for more is `Stalled` with the reason `TooManyOnionServices`.
- **Private registries:** every tor pod now also pulls the operator's image, so set `imagePullSecrets` on its resource.
- **Probes:** a pod is ready while tor has enough directory information and, except in a TorProxy, has built a circuit. An OnionBalance's `onionbalance` container restarts after 20 minutes without its OnionServices' descriptors. A `livenessProbe` or `readinessProbe` you set on the `tor` container is now used, not ignored.
- **SOCKS port:** tor's default `127.0.0.1:9050` is closed, unless the torrc template sets `SocksPort` or a TorProxy has a `SOCKS` port.
- **Control port:** every control listener needs a cookie or a password, and OnionBalance pods no longer open `127.0.0.1:6666`.
- **Pod security:** pods meet the `restricted` Pod Security Standard by default, and tor and Onion Balance run with a read-only root filesystem. A container's own `securityContext` is now used, not replaced.
- **Service account token:** pods no longer have one, unless `spec.deployment.automountServiceAccountToken` is `true`.
- **No shell:** the Tor and Onion Balance images are distroless, so `kubectl exec`, hooks and probes can't run a shell, or tools such as `sleep`, in them.
- **TorProxy ports:** `protocol` must be `HTTP_TUNNEL` or `SOCKS`. Correct any other value before you upgrade.
- **Values that can't work:** `kubectl apply` refuses ports outside 1 to 65535, an empty list of ports, TorProxy ports with the same name or number, names that Kubernetes would refuse for the objects named after them, a `maxReplicas` of 0, a `minReplicas` above `maxReplicas`, a `SingleStack` Service with two IP versions, and Secret labels or annotations on an OnionKey without `autoGenerate`. It also refuses an empty `target`: write `127.0.0.1:<virtport>` instead.
- **Between 1 and 10 OnionServices:** a TorIngress needs at least one replica, and an OnionBalance at least one OnionService.
- **Onion addresses:** `kubectl apply` refuses an address in `onionKey.hostname` that isn't lowercase or doesn't end in `.onion`. A resource with an address whose checksum is wrong is not ready, with the reason `HostnameMalformed`.
- **Removed fields:** a TorIngress's `spec.onionBalance.onionKey.annotations` and `labels`, which were never applied.
- **Pod labels:** `spec.deployment.labels` and `annotations` go on the Deployment only. `spec.deployment.podLabels` and `podAnnotations` go on the pods.
- **Helm values:** `onionBalance.image` and `tor.image` are removed. Use `env.ONION_BALANCE_IMAGE_*` and `env.TOR_IMAGE_*`. `clusterRole` and `clusterRoleBinding` are now `rbac.create` and `rbac.annotations`. `service.port` is now `port`, and the chart creates the Service only for `helm test`. Helm refuses a removed value, and one that the operator can't start with.
- **`--otel-*` options:** removed. Set the `OTEL_*` environment variables, which they read already.
- **Image pull policies:** the operator does not start if one is empty or unknown.
- **Metrics:** their names and attributes follow the OpenTelemetry conventions, such as `tor_operator.reconcile.duration`, which also replaces the metrics that counted reconciles and their errors.
- **`onion-key generate`:** stops instead of overwriting a key.
- **`FORMAT` and `OUTPUT` environment variables:** `crd generate` and `onion-key generate` no longer read them. Use `--format` and `--output`.
- **`controller run --host`:** removed. The web server for the operator's probes listens on every address of its pod, and runs only with `--port`, as the Helm chart sets it.

### Added

- Clusters with only IPv6, and clusters with both IPv4 and IPv6: set the Helm value `podNetwork.ipFamilies`. On a TorProxy, `spec.service.ipFamilies` and `spec.service.ipFamilyPolicy` choose the IP versions of the Service.
- Control socket, for your own containers to control tor.
- `scope.namespaces` Helm value, to keep the operator out of every other namespace, and of the Secrets there.
- Events when a resource becomes ready or stops being ready, and when an OnionKey's key is generated or replaced. A cluster role you manage yourself needs a rule for them.
- `tor_operator.resource.condition` metric, to alert on resources that are not ready.
- `tor_operator.watch.errors` metric, to alert when the operator misses changes.
- `LOG_FORMAT`, for logs as JSON.
- `--tor-operator-image-uri` and `--tor-operator-image-pull-policy`, for the operator's image in the tor pods. The Helm chart sets them from `image`.
- Flags on a TorProxy's ports, such as `IsolateDestAddr`: a `SocksPort` or `HTTPTunnelPort` line in the torrc template replaces the operator's for the same address.
- `spec.metrics`, to send tor's own metrics, and those of Onion Balance, to an OpenTelemetry collector. (OnionBalance, OnionService, TorIngress, TorProxy)
- `service.version`, `service.instance.id`, `k8s.pod.name` and `k8s.namespace.name` on the operator's logs, metrics and traces.
- `status.observedGeneration`, and `status.availableReplicas` on TorIngress and TorProxy.
- `status.keyId` on OnionKey, which changes with the key without revealing it.
- `progressDeadlineSeconds`, `podAnnotations`, `podLabels`, `dnsConfig`, `dnsPolicy`, `enableServiceLinks`, `hostAliases`, `hostUsers`, `os`, `priorityClassName`, `readinessGates`, `resourceClaims`, `resources`, `runtimeClassName`, `schedulerName`, `serviceAccountName`, `shareProcessNamespace` and `terminationGracePeriodSeconds` in `spec.deployment`.
- `tests` Helm values, to place, size and time `helm test`, which no longer pulls images from Docker Hub.
- Signed attestations, to [verify](https://agabani.github.io/tor-operator/docs/installation/container_images.html#verifying-an-image) where the images and CLI binaries were built, and what the images contain.
- CLI binary for Linux arm64. The Linux binaries are now static.
- `ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY` and `ONIONBALANCE_PUBLISH_DESCRIPTOR_CHECK_FREQUENCY`, to set how often the Onion Balance image looks for changes.
- The licenses of everything the operator's image and the CLI archives contain, in both.

### Changed

- Scaling or restarting a TorIngress disrupts less: a removed OnionService serves for 5 more minutes, and changes are published within 5 minutes instead of up to 15.
- Scaling or restarting a TorProxy disrupts less: a removed pod serves for 30 more seconds, so requests in progress can finish.
- Your own Tor or Onion Balance image needs only `tor` or `onionbalance` on its `PATH`.
- `status.hostname` keeps the address still being served when a resource stops being ready. (all kinds except OnionKey)
- `status.replicas` is the number that exist, not the number requested. (TorIngress, TorProxy)
- An `image` or `imagePullPolicy` on the operator's own containers in `spec.deployment` is used, not ignored.
- The pods' `emptyDir` volumes have a size limit, which `spec.deployment.volumes` can change.
- Onion service keys stay in memory, never on a node's disk, and an OnionBalance pod's `tor` container no longer has the key.
- Pods restart when their configuration or key changes, and carry one `tor.agabani.co.uk/config-hash` annotation, which reveals neither, instead of one per file on the pod, its Deployment and its ConfigMap.
- An OnionKey's `Ready` message and events no longer name its onion address.
- Without an OTLP endpoint and protocol, telemetry goes to `http://localhost:4318` with `http/protobuf`, as OpenTelemetry specifies, instead of the operator not starting. A `tor-metrics` container with a setting it can't use logs why, and keeps running.
- `kubectl explain` describes the Kubernetes types in `spec.deployment` and `spec.horizontalPodAutoscaler` only at their top level, which keeps the chart small enough for Helm.
- Traces name the kind each step applies and the resource being reconciled, mark failed requests as errors, and no longer hold copies of the logs.
- Logs name the resource each line is about, and say what was created, updated or deleted, and why a resource is not ready. They have color codes only in a terminal.
- The operator no longer caches every ConfigMap, Service and Deployment in the cluster, so it needs less memory.
- The operator's ClusterRole no longer lets it create or change ConfigMaps, only list and delete them.
- The operator sends the Kubernetes API fewer requests, and only so many at once, however many resources there are.
- The operator applies every object it manages each time it reconciles, so a label or annotation you remove from a resource's settings is removed from its objects too.
- A resource waiting for an OnionKey continues as soon as the OnionKey is ready, instead of checking every 5 seconds.
- A TorIngress applies its HorizontalPodAutoscaler and OnionServices without waiting for its OnionBalance's OnionKey, and its OnionBalance lists the OnionServices whose OnionKeys are ready, without waiting for the others.
- An OnionService or OnionBalance pod starts stopping before its replacement starts. Only an OnionService behind an OnionBalance, such as a TorIngress's, overlaps its replacement: it keeps serving its visitors for 5 minutes as it stops.
- The operator's pod is ready once it has seen every resource, and not while it keeps failing to watch them.
- The images run as user 10001 by default, not as root.

### Fixed

- Operator crashing when a resource names an existing ConfigMap or Secret without `data`.
- The old and the new operator working at the same time during an upgrade, when they could undo each other's changes.
- Resources no longer being managed, until the operator restarts, after the Kubernetes API never answered a request.
- Changes going unnoticed for minutes after an outage of the Kubernetes API.
- `onionbalance` restarting until tor is connected.
- Onion Balance logging onion addresses.
- Pods staying ready after tor lost the directory information it needs to build circuits.
- An Onion Balance that stopped publishing going unnoticed.
- Reconciles failing when an object that the operator was deleting was already gone.
- A resource's pods joining another resource's through a `tor.agabani.co.uk/part-of` label set on it.
- A resource deleted in the foreground getting its Deployment and other objects back while they were being deleted.
- Deleting a resource being logged, and counted in the metrics, as a failed reconcile.
- Changes to an OnionKey, or to a Secret you imported its key from, going unnoticed for up to an hour.
- `onion-key generate` writing a secret key that other users can read.
- `--help` printing the values of the `OTEL_EXPORTER_OTLP_*HEADERS` environment variables, which can hold credentials.
- `crd generate | kubectl apply -f -` applying only the last definition.
- A response of the Kubernetes API being logged whole, with any keys in it, when it can't be parsed.
- Image options mishandling registry ports and digests.
- `--otel-resource-attributes`, and the OTLP compression options over HTTP, being ignored.

## [1.1.0] - 2026-12-10

### Added

- Torrc template engine configuration: `Prepend` (default), `Placeholder`.
- `Torrc` condition. (OnionBalance, OnionService, TorProxy)

### Changed

- `Initialized` condition reports `False` with the cause as its reason. (OnionBalance, OnionService, TorIngress, TorProxy)
- TorProxy `Service` condition renamed to `Port`, and its `PortsNotFound` reason to `NotFound`.
- TorIngress `OnionKey` condition split into `OnionBalanceOnionKey` and `OnionServiceOnionKey`.
- TorIngress status hostname is populated once the OnionBalance OnionKey is ready.
- Third party Tor v0.4.9.18 container image with OpenSSL 4.1.1, built with `--enable-gpl`. (linux/amd64, linux/arm64)

### Fixed

- Condition `lastTransitionTime` changing without a status change and `observedGeneration` not advancing.
- Conditions that are no longer reported not being removed.

## [1.0.22] - 2026-11-22

### Changed

- Third party Tor v0.4.9.17 container image. (linux/amd64, linux/arm64)

## [1.0.21] - 2026-11-07

### Changed

- Third party Tor v0.4.9.16 container image with zlib 1.4. (linux/amd64, linux/arm64)

## [1.0.20] - 2026-11-04

### Changed

- Third party Tor v0.4.9.15 container image with OpenSSL 4.1.0. (linux/amd64, linux/arm64)

## [1.0.19] - 2026-10-22

### Changed

- Upgrade dependencies.

## [1.0.18] - 2026-10-08

### Changed

- Third party Tor v0.4.9.14 container image. (linux/amd64, linux/arm64)

## [1.0.17] - 2026-09-29

### Changed

- OTLP exporters trust the platform's certificate store instead of bundled Mozilla roots.
- Third party Tor v0.4.9.13 container image with OpenSSL 4.0.3. (linux/amd64, linux/arm64)

## [1.0.16] - 2026-09-19

### Changed

- Upgrade dependencies.

## [1.0.15] - 2026-09-11

### Changed

- Third party Tor v0.4.9.12 container image with OpenSSL 4.0.2 and Libevent 2.1.13. (linux/amd64, linux/arm64)

## [1.0.14] - 2026-07-07

### Added

- CLI option ONION_BALANCE_IMAGE_REPOSITORY.
- CLI option ONION_BALANCE_IMAGE_TAG.
- CLI option TOR_IMAGE_REPOSITORY.
- CLI option TOR_IMAGE_TAG.

## [1.0.13] - 2026-07-01

### Added

- CLI options full environment variable support.

### Changed

- Third party Tor v0.4.9.11 container image. (linux/amd64, linux/arm64)

### Deprecated

- Helm .Values.onionBalance. (Replaced by `.Values.env.ONION_BALANCE_*`)
- Helm .Values.tor. (Replaced by env: .Values.env.TOR\_\*)

## [1.0.12] - 2026-06-23

### Changed

- Third party Onion Balance container image with Ubuntu 26.04. (linux/amd64, linux/arm64)
- Third party Tor v0.4.9.10 container image with OpenSSL 3.6.3 and Ubuntu 26.04. (linux/amd64, linux/arm64)
- Minimum Supported Kubernetes Version: 1.32.

## [1.0.11] - 2026-06-03

### Changed

- Third party Tor v0.4.9.9 container image. (linux/amd64, linux/arm64)

## [1.0.10] - 2026-05-08

### Fixed

- Error Policy exponential backoff eviction.

### Changed

- Third party Tor v0.4.9.8 container image. (linux/amd64, linux/arm64)

## [1.0.9] - 2026-05-06

### Fixed

- Conditions Observed Generation support.
- Error Policy exponential backoff support.
- OpenTelemetry OTLP HTTP compression support.

### Changed

- Replace panics with error propagation.

## [1.0.8] - 2026-04-12

### Changed

- Third party Tor v0.4.9.6 container image with OpenSSL 3.6.2. (linux/amd64, linux/arm64)
- Upgrade dependencies.

## [1.0.7] - 2026-04-01

### Changed

- Third party Tor v0.4.9.6 container image. (linux/amd64, linux/arm64)

## [1.0.6] - 2026-03-22

### Changed

- Third party Tor v0.4.9.5 container image with zlib 1.3.2. (linux/amd64, linux/arm64)
- Upgrade dependencies.

## [1.0.5] - 2026-02-14

### Changed

- Third party Tor v0.4.9.5 container image. (linux/amd64, linux/arm64)

## [1.0.4] - 2026-01-28

### Changed

- Third party Tor v0.4.8.22 container image with OpenSSL 3.6.1. (linux/amd64, linux/arm64)

## [1.0.3] - 2025-12-07

### Changed

- Third party Tor v0.4.8.21 container image. (linux/amd64, linux/arm64)

## [1.0.2] - 2025-11-11

### Changed

- Third party Tor v0.4.8.20 container image. (linux/amd64, linux/arm64)

## [1.0.1] - 2025-10-11

### Changed

- Third party Tor v0.4.8.19 container image. (linux/amd64, linux/arm64)

## [1.0.0] - 2025-10-03

### Changed

- Third party Tor v0.4.8.18 container image with OpenSSL 3.6.0 and Ubuntu 24.04. (linux/amd64, linux/arm64)
- Target earliest supported Kubernetes API server version (1.30.0).
- Upgrade dependencies.

## [0.0.39] - 2025-08-16

### Changed

- Third party Tor v0.4.8.17 container image with OpenSSL 3.5.2 and Ubuntu 24.04. (linux/amd64, linux/arm64)
- Third party Onion Balance v0.2.4 container image with Ubuntu 24.04. (linux/amd64, linux/arm64)
- Upgrade dependencies.

## [0.0.38] - 2025-06-20

### Added

- OpenTelemetry logs.
- OpenTelemetry metrics.
- OpenTelemetry console exporter.
- OpenTelemetry OTLP compression support.
- OpenTelemetry OTLP header support.
- OpenTelemetry OTLP SSL support.

### Removed

- `/metrics` endpoint.

## [0.0.37] - 2025-04-14

### Changed

- Third party Tor v0.4.8.16 container image with OpenSSL 3.5.0 and Ubuntu 24.10. (linux/amd64, linux/arm64)
- Third party Onion Balance v0.2.3 container image with Ubuntu 24.10. (linux/amd64, linux/arm64)
- Upgrade dependencies.

## [0.0.36] - 2025-03-22

### Changed

- Third party Tor v0.4.8.15 container image. (linux/amd64, linux/arm64)

## [0.0.35] - 2025-03-06

### Changed

- Upgrade dependencies.

## [0.0.34] - 2025-03-04

### Changed

- Third party Tor v0.4.8.14 container image with OpenSSL 3.4.1. (linux/amd64, linux/arm64)
- Third party Onion Balance v0.2.3 container image. (linux/amd64, linux/arm64)
- Upgrade dependencies.

## [0.0.33] - 2024-10-29

### Changed

- Third party Tor v0.4.8.13 container image with OpenSSL 3.4.0. (linux/amd64, linux/arm64)
- Upgrade dependencies.

## [0.0.32] - 2024-06-16

### Changed

- Third party Tor v0.4.8.12 container image with OpenSSL 3.3.1. (linux/amd64, linux/arm64)

## [0.0.31] - 2024-04-20

### Changed

- Third party Tor v0.4.8.11 container image with OpenSSL 3.3.0. (linux/amd64, linux/arm64)

## [0.0.30] - 2024-04-15

### Changed

- Third party Tor v0.4.8.11 container image. (linux/amd64, linux/arm64)

## [0.0.29] - 2024-04-08

### Added

- Exposed partial init container configuration.

### Changed

- `*.spec.**.deployment.containers` configuration from map to array.
- `*.spec.**.deployment.containers.*.env` configuration from map to array.
- `*.spec.**.deployment.containers.*.ports` configuration from map to array.
- `*.spec.**.deployment.containers.*.volumeMounts` configuration from map to array.

## [0.0.28] - 2024-04-06

### Changed

- Third party Tor v0.4.8.10 container image. (linux/amd64, linux/arm64)

## [0.0.27] - 2024-04-01

### Added

- Exposed partial volume configuration.

### Changed

- `*.spec.**.deployment.containers.*.env` configuration from array to map.
- `*.spec.**.deployment.containers.*.ports` configuration from array to map.
- `*.spec.**.deployment.containers.*.volumeMounts` configuration from array to map.

### Removed

- `*.spec.**.deployment.containers.*.envFrom`.

## [0.0.26] - 2024-03-29

### Added

- Exposed partial container configuration.
- Exposed torrc configuration.
- Distributed gettext in third party Onion Balance v0.2.2 container image. (linux/amd64, linux/arm64)
- Distributed gettext in third party Tor v0.4.8.9 container image. (linux/amd64, linux/arm64)

### Changed

- `*.spec.**.deployment.containers.onionBalance` renamed to `*.spec.**.deployment.containers.onionbalance`.

## [0.0.25] - 2024-03-05

### Changed

- Upgrade dependencies.

## [0.0.24] - 2024-01-27

### Changed

- Upgrade dependencies.

## [0.0.23] - 2024-01-18

### Changed

- Upgrade dependencies.

## [0.0.22] - 2024-01-01

### Added

- Drop all Linux capabilities.
- Expose pod security context configuration.
- Run as non-root UID by default.

## [0.0.21] - 2023-12-31

### Changed

- Upgrade dependencies.

## [0.0.20] - 2023-11-20

### Changed

- Third party Tor v0.4.8.9 container image. (linux/amd64, linux/arm64)

## [0.0.19] - 2023-09-29

### Changed

- Third party Tor v0.4.8.7 container image. (linux/amd64, linux/arm64)

## [0.0.18] - 2023-09-21

### Changed

- Third party Tor v0.4.8.6 container image. (linux/amd64, linux/arm64)

## [0.0.17] - 2023-09-02

### Changed

- Third party Tor v0.4.8.5 container image. (linux/amd64, linux/arm64)

## [0.0.16] - 2023-08-27

### Added

- Tor Operator observability. (tracing)

## [0.0.15] - 2023-08-25

### Changed

- Third party Tor v0.4.8.4 container image. (linux/amd64, linux/arm64)

## [0.0.14] - 2023-08-22

### Fixed

- TorProxy controller watch services.

## [0.0.13] - 2023-08-21

### Added

- Helm test support.
- TorProxy Custom Resource Definition.
- TorProxy controller.

### Changed

- Upgrade dependencies.

## [0.0.12] - 2023-08-08

### Changed

- Upgrade dependencies.

## [0.0.11] - 2023-08-04

### Changed

- Third party Tor v0.4.7.14 container image. (linux/amd64, linux/arm64)

## [0.0.10] - 2023-07-26

### Changed

- Upgrade dependencies.

## [0.0.9] - 2023-07-15

### Added

- Expose affinity, image pull secrets, node selector, tolerations and topology spread constraints configuration.
- Expose output parameter for CLI onion-key generate.

### Fixed

- TorIngress ownership references for OnionBalance, OnionService and HorizontalPodAutoscaler.
- OnionBalance, OnionKey, OnionService and TorIngress Custom Resource Definition additional printer columns.

## [0.0.8] - 2023-07-13

### Changed

- Upgrade dependencies.

## [0.0.7] - 2023-07-10

### Changed

- Upgrade dependencies.

## [0.0.6] - 2023-07-09

### Added

- Exposed full annotation and label configuration.

## [0.0.5] - 2023-07-08

### Added

- Exposed full container resource management configuration.

## [0.0.4] - 2023-07-07

### Added

- TorIngress HorizontalPodAutoscaler spec.
- OnionBalance, OnionKey, OnionService and TorIngress status conditions.
- Recreate Pods when ConfigYaml, Hostname, OBConfig or Torrc changes.

### Removed

- OnionBalance, OnionKey, OnionService and TorIngress status state.

## [0.0.3] - 2023-07-06

### Added

- OnionBalance, OnionService and TorIngress configurable resources.
- TorIngress Custom Resource Definition scale subresource.
- TorIngress HorizontalPodAutoscaler support.

### Changed

- Use camel case for Custom Resource Definition schema.
- Use upper camel case for Custom Resource Definition.

## [0.0.2] - 2023-07-05

### Added

- OnionBalance, OnionKey, OnionService and TorIngress Custom Resource Definition additional printer columns.

## [0.0.1] - 2023-07-04

### Added

- OnionBalance, OnionKey, OnionService and TorIngress Custom Resource Definition.
- OnionBalance, OnionKey, OnionService and TorIngress controller.
- Tor Operator binary. (aarch64-macos, x86_64-linux, x86_64-macos, x86_64-windows)
- Tor Operator container image. (linux/amd64, linux/arm64)
- Tor Operator helm chart.
- Tor Operator observability. (logs, metrics)
- Third party Onion Balance v0.2.2 container image. (linux/amd64, linux/arm64)
- Third party Tor v0.4.7.13 container image. (linux/amd64, linux/arm64)

<!-- ANCHOR_END: releases -->

<!-- next-url -->

[Unreleased]: https://github.com/agabani/tor-operator/compare/v2.0.2...HEAD
[2.0.2]: https://github.com/agabani/tor-operator/compare/v2.0.1...v2.0.2
[2.0.1]: https://github.com/agabani/tor-operator/compare/v2.0.0...v2.0.1
[2.0.0]: https://github.com/agabani/tor-operator/compare/v1.1.0...v2.0.0
[1.1.0]: https://github.com/agabani/tor-operator/compare/v1.0.22...v1.1.0
[1.0.22]: https://github.com/agabani/tor-operator/compare/v1.0.21...v1.0.22
[1.0.21]: https://github.com/agabani/tor-operator/compare/v1.0.20...v1.0.21
[1.0.20]: https://github.com/agabani/tor-operator/compare/v1.0.19...v1.0.20
[1.0.19]: https://github.com/agabani/tor-operator/compare/v1.0.18...v1.0.19
[1.0.18]: https://github.com/agabani/tor-operator/compare/v1.0.17...v1.0.18
[1.0.17]: https://github.com/agabani/tor-operator/compare/v1.0.16...v1.0.17
[1.0.16]: https://github.com/agabani/tor-operator/compare/v1.0.15...v1.0.16
[1.0.15]: https://github.com/agabani/tor-operator/compare/v1.0.14...v1.0.15
[1.0.14]: https://github.com/agabani/tor-operator/compare/v1.0.13...v1.0.14
[1.0.13]: https://github.com/agabani/tor-operator/compare/v1.0.12...v1.0.13
[1.0.12]: https://github.com/agabani/tor-operator/compare/v1.0.11...v1.0.12
[1.0.11]: https://github.com/agabani/tor-operator/compare/v1.0.10...v1.0.11
[1.0.10]: https://github.com/agabani/tor-operator/compare/v1.0.9...v1.0.10
[1.0.9]: https://github.com/agabani/tor-operator/compare/v1.0.8...v1.0.9
[1.0.8]: https://github.com/agabani/tor-operator/compare/v1.0.7...v1.0.8
[1.0.7]: https://github.com/agabani/tor-operator/compare/v1.0.6...v1.0.7
[1.0.6]: https://github.com/agabani/tor-operator/compare/v1.0.5...v1.0.6
[1.0.5]: https://github.com/agabani/tor-operator/compare/v1.0.4...v1.0.5
[1.0.4]: https://github.com/agabani/tor-operator/compare/v1.0.3...v1.0.4
[1.0.3]: https://github.com/agabani/tor-operator/compare/v1.0.2...v1.0.3
[1.0.2]: https://github.com/agabani/tor-operator/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/agabani/tor-operator/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/agabani/tor-operator/compare/v0.0.39...v1.0.0
[0.0.39]: https://github.com/agabani/tor-operator/compare/v0.0.38...v0.0.39
[0.0.38]: https://github.com/agabani/tor-operator/compare/v0.0.37...v0.0.38
[0.0.37]: https://github.com/agabani/tor-operator/compare/v0.0.36...v0.0.37
[0.0.36]: https://github.com/agabani/tor-operator/compare/v0.0.35...v0.0.36
[0.0.35]: https://github.com/agabani/tor-operator/compare/v0.0.34...v0.0.35
[0.0.34]: https://github.com/agabani/tor-operator/compare/v0.0.33...v0.0.34
[0.0.33]: https://github.com/agabani/tor-operator/compare/v0.0.32...v0.0.33
[0.0.32]: https://github.com/agabani/tor-operator/compare/v0.0.31...v0.0.32
[0.0.31]: https://github.com/agabani/tor-operator/compare/v0.0.30...v0.0.31
[0.0.30]: https://github.com/agabani/tor-operator/compare/v0.0.29...v0.0.30
[0.0.29]: https://github.com/agabani/tor-operator/compare/v0.0.28...v0.0.29
[0.0.28]: https://github.com/agabani/tor-operator/compare/v0.0.27...v0.0.28
[0.0.27]: https://github.com/agabani/tor-operator/compare/v0.0.26...v0.0.27
[0.0.26]: https://github.com/agabani/tor-operator/compare/v0.0.25...v0.0.26
[0.0.25]: https://github.com/agabani/tor-operator/compare/v0.0.24...v0.0.25
[0.0.24]: https://github.com/agabani/tor-operator/compare/v0.0.23...v0.0.24
[0.0.23]: https://github.com/agabani/tor-operator/compare/v0.0.22...v0.0.23
[0.0.22]: https://github.com/agabani/tor-operator/compare/v0.0.21...v0.0.22
[0.0.21]: https://github.com/agabani/tor-operator/compare/v0.0.20...v0.0.21
[0.0.20]: https://github.com/agabani/tor-operator/compare/v0.0.19...v0.0.20
[0.0.19]: https://github.com/agabani/tor-operator/compare/v0.0.18...v0.0.19
[0.0.18]: https://github.com/agabani/tor-operator/compare/v0.0.17...v0.0.18
[0.0.17]: https://github.com/agabani/tor-operator/compare/v0.0.16...v0.0.17
[0.0.16]: https://github.com/agabani/tor-operator/compare/v0.0.15...v0.0.16
[0.0.15]: https://github.com/agabani/tor-operator/compare/v0.0.14...v0.0.15
[0.0.14]: https://github.com/agabani/tor-operator/compare/v0.0.13...v0.0.14
[0.0.13]: https://github.com/agabani/tor-operator/compare/v0.0.12...v0.0.13
[0.0.12]: https://github.com/agabani/tor-operator/compare/v0.0.11...v0.0.12
[0.0.11]: https://github.com/agabani/tor-operator/compare/v0.0.10...v0.0.11
[0.0.10]: https://github.com/agabani/tor-operator/compare/v0.0.9...v0.0.10
[0.0.9]: https://github.com/agabani/tor-operator/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/agabani/tor-operator/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/agabani/tor-operator/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/agabani/tor-operator/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/agabani/tor-operator/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/agabani/tor-operator/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/agabani/tor-operator/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/agabani/tor-operator/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/agabani/tor-operator/compare/e5f4f5d8a63d3ef610629b7575a188aca79d58cd...v0.0.1
