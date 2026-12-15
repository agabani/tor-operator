# CLI

The operator does not need the CLI: [Helm](helm.md) installs it. Use the CLI to generate an onion key or the custom resource definitions on your own machine. Every command and option, with its environment variable and default, is in the [command-line help](cli_help.md).

## Installation

### Download

Each [release](https://github.com/agabani/tor-operator/releases/latest) has an archive with the `tor-operator` binary. Extract it and put `tor-operator` on your `PATH`.

| Platform              | Archive                                        |
| --------------------- | ---------------------------------------------- |
| Linux (x86-64)        | `tor-operator-v<version>-x86_64-linux.tar.gz`  |
| macOS (Apple silicon) | `tor-operator-v<version>-aarch64-macos.tar.gz` |
| macOS (Intel)         | `tor-operator-v<version>-x86_64-macos.tar.gz`  |
| Windows (x86-64)      | `tor-operator-v<version>-x86_64-windows.zip`   |

On Linux (arm64), use [Cargo](#cargo) or the [container image](#container-image).

### Cargo

```shell
cargo install --git https://github.com/agabani/tor-operator --tag v1.1.0
```

### Container Image

Run it with Docker in place of `tor-operator`:

```shell
docker run --rm ghcr.io/agabani/tor-operator:1.1.0 --help
```

Mount a directory for commands that write files:

```shell
mkdir onion-key
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD/onion-key:/keys" \
    ghcr.io/agabani/tor-operator:1.1.0 onion-key generate --output /keys
```
