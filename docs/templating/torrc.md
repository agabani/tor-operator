# Torrc

The operator generates tor's configuration file, the torrc. Add your own options with a template in `spec.torrc.template`, or on a TorIngress in `spec.onionBalance.torrc` and `spec.onionService.torrc`.

## The generated torrc

For an OnionService with one port, the operator generates:

```text
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
```

An OnionBalance and a TorProxy generate different lines.

Without IPv4 in the Helm value [`podNetwork.ipFamilies`](../installation/helm.md#ipv6), every torrc also has `ClientUseIPv4 0`, unless your template sets `ClientUseIPv4`.

For each protocol in its `spec.service.ports`, a TorProxy has a line for each IP version: `SocksPort` on port 9050, such as `SocksPort 0.0.0.0:9050`, and `HTTPTunnelPort` on port 1080. To add flags, write the line yourself with the same address: the operator then leaves its own out, as in `SocksPort [::]:9050 IsolateDestAddr`.

## Adding your own options

`spec.torrc.templateEngine` decides how your template and the generated lines combine.

### Prepend (default)

The template goes before the generated lines:

```yaml
spec:
  torrc:
    template: |
      SafeLogging 1
```

### Placeholder

The generated lines take the place of the template's `%{generated}` line. Use it for options that tor only accepts after `HiddenServiceDir`:

```yaml
spec:
  torrc:
    template: |
      SafeLogging 1
      %{generated}
      HiddenServiceMaxStreams 32
    templateEngine: Placeholder
```

### Environment variables

When the `tor` container starts, it replaces `${NAME}` with the value of that environment variable, or with nothing if it isn't set. Any other `$` is kept, such as in a relay's fingerprint. To use your own variables, set them on the `tor` container:

```yaml
spec:
  deployment:
    containers:
      - name: tor
        env:
          - name: METRICS_PORT
            value: 127.0.0.1:9035
  torrc:
    template: |
      MetricsPort ${METRICS_PORT}
      MetricsPortPolicy accept 127.0.0.1
```

Take a credential from a Secret, so that it is not in the resource:

```yaml
spec:
  deployment:
    containers:
      - name: tor
        env:
          - name: CONTROL_PASSWORD_HASH
            valueFrom:
              secretKeyRef:
                name: control-password
                key: hash
  torrc:
    template: |
      HashedControlPassword ${CONTROL_PASSWORD_HASH}
```

## Keep the generated lines

The operator relies on them: the `tor` container's [health checks](../operations/health_checks.md) and the `onionbalance` container use the control socket they open.

- For an option that takes one value, tor uses the last line that sets it. With `Placeholder`, a template line after `%{generated}` replaces the generated value; with `Prepend`, the generated value wins.
- Tor does not start if the template sets `ControlSocket 0`.
- If the control socket stops working, the pods never become ready, and the resource reports `ProgressDeadlineExceeded`.

To control tor from another container, see [Control Socket](control_socket.md).

## Files

tor can write only to `${TOR_TMP_DIR}`, `/run/tor` and volumes that you mount. `${TOR_TMP_DIR}` is the pod's `tmp-tor` volume, which holds tor's state. It is empty in each new pod, whose tor therefore chooses new entry guards. An OnionService without `spec.onionBalance` can keep its state: define `tmp-tor` in `spec.deployment.volumes` with another source, such as a PersistentVolumeClaim. A TorProxy and a TorIngress's OnionServices can't: their old and new pods run side by side during a restart, and a second tor doesn't start on the same state.

The image has no GeoIP files, so a country code, as in `ExcludeExitNodes {de}`, matches no relay. To use them, mount the files and set `GeoIPFile` and `GeoIPv6File`.

## SOCKS port

The generated `SocksPort 0` closes tor's default SOCKS port, which publishing a service does not need. If the template sets `SocksPort`, the operator leaves it out. To send traffic out through Tor, use a [TorProxy](../custom_resource_definitions/torproxy.md) instead.

## Metrics port

With [`spec.metrics`](../operations/tor_metrics.md) enabled, the operator also generates `MetricsPort 127.0.0.1:9035`. If the template sets `MetricsPort`, the operator leaves its own out, because tor opens only the first. Set `TOR_METRICS_ADDRESS` on the `tor-metrics` container to yours, and let `127.0.0.1` in with `MetricsPortPolicy`.

## Invalid templates

`Prepend` accepts any template. `Placeholder` rejects a template that:

- is missing,
- has no `%{generated}` line,
- has more than one `%{generated}` line, or
- has another line starting with `%{`, which is reserved.

The resource then reports `TorrcTemplateInvalid` and changes nothing until the template is fixed; the pods it created earlier keep running with their previous torrc. A TorIngress reports it as `OnionBalanceStalled` or `OnionServicesStalled`, with the message of the resource whose template is invalid.
