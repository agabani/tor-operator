# Command-Line Help for `tor-operator`

This document contains the help content for the `tor-operator` command-line program.

**Command Overview:**

* [`tor-operator`↴](#tor-operator)
* [`tor-operator controller`↴](#tor-operator-controller)
* [`tor-operator controller run`↴](#tor-operator-controller-run)
* [`tor-operator crd`↴](#tor-operator-crd)
* [`tor-operator crd generate`↴](#tor-operator-crd-generate)
* [`tor-operator onion-key`↴](#tor-operator-onion-key)
* [`tor-operator onion-key generate`↴](#tor-operator-onion-key-generate)

## `tor-operator`

Tor Operator publishes your Kubernetes services at onion addresses, with a TorIngress, and sends your workloads' traffic through Tor, with a TorProxy.

**Usage:** `tor-operator [OPTIONS] <COMMAND>`

**Subcommands:**

* `controller` — The operator
* `crd` — The custom resource definitions
* `onion-key` — The key of an onion address

**Options:**

* `--log-format <LOG_FORMAT>` — The format of the logs on standard output

  Default value: `text`

  Possible values: `json`, `text`




## `tor-operator controller`

The operator

**Usage:** `tor-operator controller <COMMAND>`

**Subcommands:**

* `run` — Run the operator



## `tor-operator controller run`

Run the operator

**Usage:** `tor-operator controller run [OPTIONS]`

**Options:**

* `--onion-balance-image-pull-policy <ONION_BALANCE_IMAGE_PULL_POLICY>` — Onion Balance image pull policy

  Default value: `IfNotPresent`

  Possible values: `Always`, `IfNotPresent`, `Never`

* `--onion-balance-image-repository <ONION_BALANCE_IMAGE_REPOSITORY>` — Onion Balance image repository
* `--onion-balance-image-tag <ONION_BALANCE_IMAGE_TAG>` — Onion Balance image tag
* `--onion-balance-image-uri <ONION_BALANCE_IMAGE_URI>` — Onion Balance image uri

  Default value: `ghcr.io/agabani/tor-operator:onion-balance-0.2.4.1`
* `--pod-network-ip-families <POD_NETWORK_IP_FAMILIES>` — The pod network's IP versions. tor listens on each, and without IPv4 reaches the Tor network over IPv6

  Default value: `IPv4`

  Possible values: `IPv4`, `IPv6`

* `--port <PORT>` — Port of the web server for Kubernetes' probes, on every address of the pod. Without it, the web server doesn't run
* `--scope-namespaces <SCOPE_NAMESPACES>` — The only namespaces the operator works in, separated by commas. Default: all of them
* `--tor-image-pull-policy <TOR_IMAGE_PULL_POLICY>` — Tor image pull policy

  Default value: `IfNotPresent`

  Possible values: `Always`, `IfNotPresent`, `Never`

* `--tor-image-repository <TOR_IMAGE_REPOSITORY>` — Tor image repository
* `--tor-image-tag <TOR_IMAGE_TAG>` — Tor image tag
* `--tor-image-uri <TOR_IMAGE_URI>` — Tor image uri

  Default value: `ghcr.io/agabani/tor-operator:tor-0.4.9.18.1`
* `--tor-operator-image-pull-policy <TOR_OPERATOR_IMAGE_PULL_POLICY>` — Tor Operator image pull policy

  Default value: `IfNotPresent`

  Possible values: `Always`, `IfNotPresent`, `Never`

* `--tor-operator-image-repository <TOR_OPERATOR_IMAGE_REPOSITORY>` — Tor Operator image repository
* `--tor-operator-image-tag <TOR_OPERATOR_IMAGE_TAG>` — Tor Operator image tag
* `--tor-operator-image-uri <TOR_OPERATOR_IMAGE_URI>` — Tor Operator image uri

  Default value: `ghcr.io/agabani/tor-operator:1.1.0`



## `tor-operator crd`

The custom resource definitions

**Usage:** `tor-operator crd <COMMAND>`

**Subcommands:**

* `generate` — Generate the custom resource definitions



## `tor-operator crd generate`

Generate the custom resource definitions

**Usage:** `tor-operator crd generate [OPTIONS]`

**Options:**

* `--format <FORMAT>` — Format of the definitions

  Default value: `yaml`

  Possible values: `helm`, `json`, `yaml`

* `--output <OUTPUT>` — Directory to write them to, one file each. Default: standard output



## `tor-operator onion-key`

The key of an onion address

**Usage:** `tor-operator onion-key <COMMAND>`

**Subcommands:**

* `generate` — Generate a key



## `tor-operator onion-key generate`

Generate a key

**Usage:** `tor-operator onion-key generate [OPTIONS]`

**Options:**

* `--output <OUTPUT>` — Directory to write the onion key's files to. Existing files are never overwritten



<hr/>

<small><i>
    This document was generated automatically by
    <a href="https://crates.io/crates/clap-markdown"><code>clap-markdown</code></a>.
</i></small>
