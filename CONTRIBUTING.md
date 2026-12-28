# Contributing

For a question or an idea, start a [discussion](https://github.com/agabani/tor-operator/discussions). For a bug, open an [issue](https://github.com/agabani/tor-operator/issues). For a vulnerability, see [SECURITY.md](SECURITY.md).

## Setup

You need [Rust](https://rustup.rs) and [just](https://just.systems). `just` lists every recipe.

| To                                                     | Run                                           |
| ------------------------------------------------------ | --------------------------------------------- |
| Run the unit tests                                     | `just test-unit`                              |
| Format and lint                                        | `just format lint`                            |
| Update the generated definitions and command-line help | `just cli-crd-generate cli-markdown-generate` |
| Read the documentation locally                         | `just mdbook-install mdbook-serve`            |

### In a cluster

These need Docker, Helm, kubectl and [kind](https://kind.sigs.k8s.io):

| To                                                        | Run                    |
| --------------------------------------------------------- | ---------------------- |
| Run everything in a local cluster, and rebuild on changes | `just kube-run`        |
| Test the images end to end in a local cluster             | `just test-e2e`        |
| Test that the pods cope with outages and restarts         | `just test-resilience` |

`just test-resilience` creates its own cluster. Otherwise, run `kind create cluster` first. `just kube-run` also needs [Tilt](https://tilt.dev), and the tests need the Tor network.

## Pull requests

- Use a [conventional commit](https://www.conventionalcommits.org) title, such as `feat: control socket`.
- Add a line to [CHANGELOG.md](CHANGELOG.md), under `Unreleased`, if a user could notice the change. A change that can break an existing setup goes under `Breaking`.
- Give each test one thing to check.
