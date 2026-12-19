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

The `tor` container substitutes the environment variables, such as `${TOR_TMP_DIR}`, when it starts, as `envsubst` does: `$NAME` and `${NAME}` become the variable's value, or nothing if it isn't set, and any other `$` is kept. An OnionBalance and a TorProxy generate different lines.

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

```text
SafeLogging 1

DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
```

### Placeholder

The generated lines replace the template's `%{generated}` line. Use it for options that tor only accepts after `HiddenServiceDir`:

```yaml
spec:
  torrc:
    template: |
      SafeLogging 1
      %{generated}
      HiddenServiceMaxStreams 32
    templateEngine: Placeholder
```

```text
SafeLogging 1
DataDirectory ${TOR_TMP_DIR}/home/.tor
ControlSocket /run/tor/control/socket
CookieAuthentication 1
CookieAuthFile /run/tor/control/cookie
SocksPort 0
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
HiddenServiceMaxStreams 32
```

The rules of a template engine do not change between releases; an incompatible change would come as a new template engine.

## Keep the generated lines

The operator relies on them: the `tor` container's [health checks](../operations/health_checks.md) and the `onionbalance` container use the control socket they open.

- For an option that takes one value, tor uses the last line that sets it. With `Placeholder`, a template line after `%{generated}` replaces the generated value; with `Prepend`, the generated value wins.
- Tor does not start if the template sets `ControlSocket 0`.
- If the control socket stops working, the pods never become ready, and the resource reports `ProgressDeadlineExceeded`.

To control tor from another container, see [Control Socket](control_socket.md).

## SOCKS port

An OnionBalance and an OnionService do not need a SOCKS port, so their torrc closes tor's default one with `SocksPort 0`, and so does a TorProxy without a `SOCKS` port. To send traffic out through Tor, use a [TorProxy](../custom_resource_definitions/torproxy.md).

If the template sets `SocksPort`, the generated torrc leaves out `SocksPort 0`, because tor does not start with both.

## Invalid templates

`Prepend` accepts any template. `Placeholder` rejects a template that:

- is missing,
- has no `%{generated}` line,
- has more than one `%{generated}` line, or
- has another line starting with `%{`, which is reserved.

The resource then reports `TorrcTemplateInvalid` and changes nothing until the template is fixed; the pods it created earlier keep running with their previous torrc. A TorIngress reports it as `OnionBalanceStalled` or `OnionServicesStalled`, with the message of the resource whose template is invalid.
