# Torrc

A torrc is the configuration file of Tor.

The Tor Operator generates the torrc file of an OnionBalance, OnionService and TorProxy.

A user can add their own configuration by using the template feature controlled by `.torrc.template` and `.torrc.templateEngine`.

A TorIngress controls the template of its OnionBalance by `.onionBalance.torrc` and the template of its OnionServices by `.onionService.torrc`.

## Examples

The examples show the torrc file of an OnionService before the environment variables are substituted in.
The torrc file of an OnionBalance and a TorProxy is different.

### No Template

The Tor Operator will generate the torrc file.

```
# torrc
DataDirectory ${TOR_TMP_DIR}/home/.tor
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
```

### Prepend

The Tor Operator will prepend the template to the torrc file and substitute in the environment variables during container runtime.

```
# onionservice.yaml
spec:
  torrc:
    template: |
      SafeLogging 1
```

```
# torrc
SafeLogging 1

DataDirectory ${TOR_TMP_DIR}/home/.tor
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
```

### Placeholder

The Tor Operator will replace the `%{generated}` line of the template with the torrc file and substitute in the environment variables during container runtime.

```
# onionservice.yaml
spec:
  torrc:
    template: |
      SafeLogging 1
      %{generated}
      HiddenServiceMaxStreams 32
    templateEngine: Placeholder
```

```
# torrc
SafeLogging 1
DataDirectory ${TOR_TMP_DIR}/home/.tor
HiddenServiceDir ${TOR_TMP_DIR}/var/lib/tor/hidden_service
HiddenServicePort 80 example:80
HiddenServiceMaxStreams 32
```

## Features

### Template Engine

The Tor Operator will combine the template with the torrc file using the
template engine specified in `.torrc.templateEngine`.

- If the template engine is `Prepend`, the Tor Operator will place the
  template before the torrc file. This is the default.
- If the template engine is `Placeholder`, the Tor Operator will replace
  the `%{generated}` line of the template with the torrc file. The template
  must have exactly one `%{generated}` line. Other lines starting with `%{`
  are reserved.

The Tor Operator will not change the rules of a template engine between
releases. An incompatible change will be released as a new template engine.

### Invalid Template

The `Prepend` template engine accepts any template. The `Placeholder`
template engine does not accept:

- no template.
- a template without a `%{generated}` line.
- a template with more than one `%{generated}` line.
- a template with another line starting with `%{`.

The Tor Operator will report an invalid template instead of using it.

- If the template is invalid, the Tor Operator will report why in the
  `Torrc` condition.
- If the template is invalid, the Tor Operator will not create or change
  any resources until the template is fixed.
- If the template of a TorIngress is invalid, the Tor Operator will report
  it on the OnionBalance or OnionServices of the TorIngress, and not on the
  TorIngress itself.
