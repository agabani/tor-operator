# Status Conditions

Every resource reports its state in `status.conditions`. [Troubleshooting](troubleshooting.md) says what to do about each reason.

## Conditions

| Condition     | Present                               |
| ------------- | ------------------------------------- |
| `Ready`       | Always. `True`, `False` or `Unknown`. |
| `Reconciling` | Only when `True`.                     |
| `Stalled`     | Only when `True`.                     |

`Ready` has the same reason and message as the `Reconciling` or `Stalled` condition beside it.

## Outcomes

A resource is in one of four outcomes, and each reason belongs to exactly one of them:

| Outcome     | Meaning                                                                                                                           | `Ready`   | `Reconciling` | `Stalled` |
| ----------- | --------------------------------------------------------------------------------------------------------------------------------- | --------- | ------------- | --------- |
| Ready       | Everything the spec asks for exists, is up to date and is available.                                                              | `True`    |               |           |
| Progressing | A change is under way and will finish by itself.                                                                                  | `Unknown` | `True`        |           |
| Blocked     | Something is wrong outside the spec. The operator keeps retrying, and recovers once the cause is fixed, by you or by the cluster. | `False`   | `True`        |           |
| Stalled     | Nothing will change until you change this resource, one it references, or the cluster.                                            | `False`   |               | `True`    |

## Generation

`status.observedGeneration`, and each condition's `observedGeneration`, is the `metadata.generation` that the status describes. While it is behind `metadata.generation`, the operator has not yet processed the latest change.

## More than one problem

The conditions report the most severe problem: Stalled, then Blocked, then Progressing. Between problems of the same severity, problems with the resource's inputs, its spec and the resources it references, come first. The message starts with that problem and lists the others after `Also:`.

For example, an OnionService whose OnionKey was deleted, and whose torrc template was then made invalid:

```yaml
status:
  conditions:
    - type: Ready
      status: "False"
      reason: TorrcTemplateInvalid
      message: >-
        The torrc template is invalid: template has no line consisting only of
        %{generated}. Also: OnionKey "web-key" was not found. Deployment "web" is
        still serving the previous configuration.
      observedGeneration: 2
    - type: Stalled
      status: "True"
      reason: TorrcTemplateInvalid
      message: >-
        The torrc template is invalid: template has no line consisting only of
        %{generated}. Also: OnionKey "web-key" was not found. Deployment "web" is
        still serving the previous configuration.
      observedGeneration: 2
  hostname: example.onion
  observedGeneration: 2
```

While a problem stops the operator from applying the spec, the resources it created earlier keep running, and `hostname` is still the address being served.
