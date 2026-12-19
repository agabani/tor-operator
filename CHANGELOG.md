<!-- next-header -->

## [Unreleased] - ReleaseDate

<!-- ANCHOR: releases -->

### Breaking

[Upgrading to 2.0](https://agabani.github.io/tor-operator/docs/upgrading/upgrading_to_2_0.html) says who each change affects and what to do.

- `tor` container probes ask tor over its control socket instead of connecting to `127.0.0.1:9050`, and liveness restarts tor after 6 failed checks instead of 3. (OnionBalance, OnionService, TorIngress, TorProxy)
- Status redesigned around the `Ready` condition, with `Reconciling` or `Stalled`. `status.summary`, the `Initialized` condition and the per-dependency conditions are removed, and the `State` printer column is replaced by `Ready` and `Reason`. (all kinds)
- `SecretKeyNotFound`, `PublicKeyNotFound` and `HostnameNotFound` reasons renamed to `SecretKeyMissing`, `PublicKeyMissing` and `HostnameMissing`. (OnionKey)
- Pods pull the operator's image for an init container: from a private registry, set `spec.deployment.imagePullSecrets`. (OnionBalance, OnionService, TorIngress, TorProxy)
- Generated torrc closes tor's default SOCKS port, `127.0.0.1:9050`, unless the torrc template sets `SocksPort` or a TorProxy has a `SOCKS` port. (OnionBalance, OnionService, TorIngress, TorProxy)
- Cookie authentication is on by default for every control listener, including a `ControlPort` in the torrc template. (OnionBalance, OnionService, TorIngress, TorProxy)
- Generated torrc no longer has `ControlPort 127.0.0.1:6666`. (OnionBalance, TorIngress)
- Containers default to `allowPrivilegeEscalation: false`, and pods to the `RuntimeDefault` seccomp profile, so pods meet the `restricted` Pod Security Standard. (operator, OnionBalance, OnionService, TorIngress, TorProxy)
- A container's own `securityContext` is kept, with only unset fields filled in, instead of being replaced. (OnionBalance, OnionService, TorIngress, TorProxy)
- `tor`, `onionbalance` and `tor-operator` containers default to `readOnlyRootFilesystem: true`, and `tor` and `onionbalance` write to an `emptyDir` volume at their `TOR_TMP_DIR`. (OnionBalance, OnionService, TorIngress, TorProxy)
- Pods no longer mount a service account token, unless `spec.deployment.automountServiceAccountToken` is `true`. (OnionBalance, OnionService, TorIngress, TorProxy)
- An existing object that the operator didn't create is left alone, and the resource that needs its name is `Stalled` with the reason `NameConflict`, instead of the object being overwritten, and deleted with the resource. (all kinds)
- At most 10 OnionServices can share an address, because tor clients reject one with more: `spec.onionService.replicas` and `spec.horizontalPodAutoscaler.maxReplicas` (TorIngress), and `spec.onionServices` (OnionBalance).
- `spec.service.ports[].protocol` must be `HTTP_TUNNEL` or `SOCKS`. One TorProxy with another value, which 1.x ignored, stops updates to every TorProxy. (TorProxy)
- `onion-key generate` stops when a key file already exists, instead of overwriting it. (CLI)
- The deprecated Helm values `onionBalance.image` and `tor.image` are removed: use `env.ONION_BALANCE_IMAGE_*` and `env.TOR_IMAGE_*`.
- `--*-image-pull-policy` options accept only `Always`, `IfNotPresent` or `Never`, so an empty value stops the operator from starting. (operator)

### Added

- `status.observedGeneration`. (all kinds)
- `status.availableReplicas` and an `Available` printer column. (TorIngress, TorProxy)
- `progressDeadlineSeconds` Deployment setting, past which the resource is `Stalled`. (OnionBalance, OnionService, TorIngress, TorProxy)
- `Ready` events, and `Warning` events when a resource becomes not ready. (all kinds)
- `KeyGenerated` and `KeyReplaced` events. (OnionKey)
- `tor_operator_resource_condition` metric.
- Control socket at `/run/tor/control/socket`, for your own containers to control tor. (OnionBalance, OnionService, TorIngress, TorProxy)
- `--tor-operator-image-*` options for the operator's own image.
- 2-minute drain on the `tor` container, so requests in flight finish when an OnionService is removed or restarted, and a 150-second termination grace period. (OnionService with an OnionBalance, TorIngress)
- `tests.timeoutSeconds` Helm value, for how long each `helm test` request keeps trying.
- `tests.extended` Helm value, for `helm test` to also wait for its resources to report `Ready`, with a Role that can only read them.
- `tests.affinity`, `tests.nodeSelector`, `tests.resources` and `tests.tolerations` Helm values, for the pods `helm test` runs.
- CLI binary for Linux (arm64).

### Changed

- `emptyDir` volumes have a `sizeLimit`, 256Mi for tor's `TOR_TMP_DIR` and 64Mi for the others, unless a volume of the same name in `spec.deployment.volumes` sets its own, so a runaway tor evicts its pod instead of filling the node's disk. (OnionBalance, OnionService, TorIngress, TorProxy)
- `tor` and `onionbalance` containers start with the operator's binary instead of `/bin/bash`, so your own Tor or Onion Balance image needs only `tor` or `onionbalance` on its `PATH`. (OnionBalance, OnionService, TorIngress, TorProxy)
- Tor and Onion Balance images are based on distroless images instead of Ubuntu, so they have no shell, and Onion Balance runs on Python 3.13 instead of 3.14. (Tor and Onion Balance images)
- Status updates when a referenced OnionKey or Secret changes. (OnionBalance, OnionKey, OnionService)
- Status message says when the previous configuration is still being served. (OnionBalance, OnionService, TorIngress, TorProxy)
- `status.hostname` is kept while the OnionKey is not ready. (OnionBalance, OnionService, TorIngress)
- `status.hostname` is kept when the ports are removed. (TorProxy)
- `status.replicas` is the observed number of replicas. (TorIngress, TorProxy)
- A `livenessProbe` or `readinessProbe` set on the `tor` container is kept instead of replaced. Without its own handler, the operator fills in its check and any timing left unset. (OnionBalance, OnionService, TorIngress, TorProxy)
- Operator watches only the objects it creates, by their `app.kubernetes.io/managed-by` label.
- Cluster role can create and patch `events.k8s.io` events.
- Container image is based on distroless `static`, with a static (musl) binary, instead of distroless `cc`.
- CLI binary for Linux (x86-64) is static (musl), so it runs on any distribution, not only those with a recent glibc.
- Onion Balance image `onion-balance-0.2.4.1` publishes a changed OnionService within 2 minutes instead of up to 15. (OnionBalance, TorIngress)
- `helm test` runs only the operator's image, pulled with your `image` and `imagePullSecrets` values, instead of images from Docker Hub, and its log says which step failed.

### Fixed

- `onionbalance` container restarting until tor has a consensus. (OnionBalance, TorIngress)
- `OnionServices` printer column described as a hostname. (OnionBalance)
- `onion-key generate` writing `hs_ed25519_secret_key` readable by other users.
- `crd generate` without `--output` printing the CRDs as one YAML document, so `kubectl apply -f -` applied only the last.
- Image URIs with a registry port or a digest, and repository and tag options for a URI without a tag, being mishandled. (`--*-image-*`)
- A telemetry shutdown failure changing the exit code.
- A failing command losing the telemetry it had not sent yet, and printing its error in Rust's debug form.
- `--otel-resource-attributes` being ignored, where only the environment variable worked.
- `--otel-exporter-otlp-compression` and `--otel-exporter-otlp-*-compression` options being ignored over HTTP, where only the environment variables worked.
- `autoGenerate` OnionKeys fetching and listing their Secret again on every reconcile, even when it had not changed. (OnionKey, TorIngress)
- Operator crashing when a resource names an existing ConfigMap or Secret that has no `data`.
- `--help` printing the values of the `OTEL_EXPORTER_OTLP_*HEADERS` environment variables, which can hold credentials.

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

- Helm .Values.onionBalance. (Replaced by .Values.env.ONION*BALANCE*\*)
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

[Unreleased]: https://github.com/agabani/tor-operator/compare/v1.1.0...HEAD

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
