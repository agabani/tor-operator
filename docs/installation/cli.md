# CLI

The operator does not need the CLI: [Helm](helm.md) installs it. Use the CLI to generate an onion key or the custom resource definitions on your own machine. Every command and option is in the [command-line help](cli_help.md).

## Installation

### Download

Each [release](https://github.com/agabani/tor-operator/releases/latest) has an archive with the `tor-operator` binary. Extract it and put `tor-operator` on your `PATH`.

| Platform              | Archive                                        |
| --------------------- | ---------------------------------------------- |
| Linux (arm64)         | `tor-operator-v<version>-aarch64-linux.tar.gz` |
| Linux (x86-64)        | `tor-operator-v<version>-x86_64-linux.tar.gz`  |
| macOS (Apple silicon) | `tor-operator-v<version>-aarch64-macos.tar.gz` |
| macOS (Intel)         | `tor-operator-v<version>-x86_64-macos.tar.gz`  |
| Windows (x86-64)      | `tor-operator-v<version>-x86_64-windows.zip`   |

The Linux binaries are static, so they run on any distribution.

To check that an archive was built by this repository, use the [GitHub CLI](https://cli.github.com):

```shell
gh attestation verify tor-operator-v<version>-x86_64-linux.tar.gz \
  --signer-workflow agabani/tor-operator/.github/workflows/cd-post-release.yaml \
  --source-ref refs/tags/v<version> \
  --repo agabani/tor-operator
```

### Cargo

```shell
cargo install --locked --git https://github.com/agabani/tor-operator --tag v2.0.0
```

### Container Image

Run it with Docker in place of `tor-operator`:

```shell
docker run --rm ghcr.io/agabani/tor-operator:2.0.0 --help
```

To generate a key with it, see [Generate a Key](../custom_resource_definitions/onionkey.md#generate-a-key).
