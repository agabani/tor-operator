# Troubleshooting

Start with `kubectl get`. Every resource shows whether it is ready, and if not, why:

```console
$ kubectl get onionservice web
NAME   HOSTNAME        ONIONBALANCE HOSTNAME   READY   REASON   AGE
web    example.onion                           True    Ready    5m
```

When it is not ready, `-o wide` adds a message that names the objects involved:

```console
$ kubectl get onionservice web -o wide
NAME   HOSTNAME        ONIONBALANCE HOSTNAME   READY   REASON                 AGE   MESSAGE
web    example.onion                           False   TorrcTemplateInvalid   5m    The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey "web-key" was not found. Deployment "web" is still serving the previous configuration.
```

Look up the reason [below](#what-to-do-about-each-reason). When there is more than one problem, the message starts with the most severe and lists the others after `Also:`. A resource that stops being ready keeps serving its previous configuration, and the message says so.

If `READY` and `REASON` are empty, the operator has not handled the resource. If you set `scope.namespaces`, its namespace must be [in the list](../security/cluster_role.md#only-some-namespaces). Otherwise check that it runs with `kubectl get pods -n tor-operator`, and read its [logs](logs.md). If the columns are missing, the custom resource definitions are older than the operator: upgrade them as in [How to Upgrade](../upgrading/how_to_upgrade.md).

The events show what happened and when:

```console
$ kubectl events --for onionservice/web
LAST SEEN   TYPE      REASON                 OBJECT             MESSAGE
5m          Normal    Ready                  OnionService/web   Deployment "web" has 1/1 available replicas.
2m          Warning   OnionKeyNotFound       OnionService/web   OnionKey "web-key" was not found. Deployment "web" is still serving the previous configuration.
1m          Warning   TorrcTemplateInvalid   OnionService/web   The torrc template is invalid: template has no line consisting only of %{generated}. Also: OnionKey "web-key" was not found. Deployment "web" is still serving the previous configuration.
```

A resource records a `Normal` `Ready` event when it becomes ready, and a `Warning` event with the reason when it stops being ready or its reason changes. Rollouts and scaling record none. `kubectl describe` shows the same events.

## What to do about each reason

The outcome says whether the problem clears by itself. [Status Conditions](status_conditions.md) explains the outcomes.

### Every kind

| Reason           | Outcome | What to do                                                                                                                                                                                                                                                                                                                                                    |
| ---------------- | ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ApplyRejected`  | Stalled | The Kubernetes API rejected a request; the message quotes it. Fix the cause: an admission webhook, a `ResourceQuota`, the operator's cluster role, or a value the API does not accept.                                                                                                                                                                        |
| `NameConflict`   | Stalled | An object that the operator would create already exists, and belongs to something else; the message names it. Choose another name, or delete the object if you no longer need it. An OnionService and a TorProxy with one name need another `spec.deployment.name` on one of them. For a Secret with your own key, set `autoGenerate: false` on the OnionKey. |
| `ReconcileError` | Blocked | Requests to the Kubernetes API keep failing. If the message names a field, such as `duplicate entries for key`, correct it in the spec. Otherwise, check the API server and the operator's logs. The operator retries.                                                                                                                                        |

### OnionKey

These only occur with `autoGenerate: false`. Fix the Secret from your copy of the key: setting `autoGenerate: true` would replace a missing or malformed secret key, and so the address, for good.

| Reason                                                        | Outcome | What to do                                                                                                 |
| ------------------------------------------------------------- | ------- | ---------------------------------------------------------------------------------------------------------- |
| `SecretNotFound`                                              | Blocked | Create the Secret from your copy of the key, as in [OnionKey](../custom_resource_definitions/onionkey.md). |
| `SecretKeyMissing`, `SecretKeyMalformed`                      | Stalled | Restore `hs_ed25519_secret_key` from your copy of the key.                                                 |
| `PublicKeyMissing`, `PublicKeyMalformed`, `PublicKeyMismatch` | Stalled | Restore `hs_ed25519_public_key` from your copy of the key.                                                 |
| `HostnameMissing`, `HostnameMalformed`, `HostnameMismatch`    | Stalled | Restore `hostname` from your copy of the key.                                                              |

### OnionService and OnionBalance: the OnionKey

| Reason             | Outcome     | What to do                                                                        |
| ------------------ | ----------- | --------------------------------------------------------------------------------- |
| `OnionKeyPending`  | Progressing | Nothing: it clears once the OnionKey has processed its latest change.             |
| `OnionKeyNotFound` | Blocked     | Create the OnionKey named in `spec.onionKey.name`, or correct the name.           |
| `OnionKeyNotReady` | Blocked     | Fix the OnionKey, as [above](#onionkey). The message includes the OnionKey's own. |
| `OnionKeyStalled`  | Stalled     | Fix the OnionKey, as [above](#onionkey). The message includes the OnionKey's own. |

### OnionService, OnionBalance and TorProxy: the spec

| Reason                 | Outcome | What to do                                                                                                                              |
| ---------------------- | ------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `TorrcTemplateInvalid` | Stalled | Correct the template, as in [Invalid templates](../templating/torrc.md#invalid-templates).                                              |
| `NoPortsConfigured`    | Stalled | TorProxy from before 2.0 only. Add a port to `spec.service.ports`.                                                                      |
| `TooManyOnionServices` | Stalled | OnionBalance from before 2.0 only. List at most 10 OnionServices in `spec.onionServices`.                                               |
| `HostnameMalformed`    | Stalled | An onion address in the spec is not one, or has a typo; the message names the field. Copy it again from the `hostname` of its OnionKey. |

### OnionService, OnionBalance and TorProxy: the Deployment

| Reason                     | Outcome     | What to do                                                                                                                                                 |
| -------------------------- | ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `RolloutInProgress`        | Progressing | Nothing. If the rollout does not finish in time, it becomes `ProgressDeadlineExceeded`.                                                                    |
| `WaitingForReplicas`       | Progressing | Nothing: some replicas are available but not all, for example while scaling up.                                                                            |
| `ReplicaFailure`           | Blocked     | The Deployment cannot create pods, often because of a `ResourceQuota` or an admission webhook; the message says why. Fix that, and the Deployment retries. |
| `Unavailable`              | Blocked     | No pod is available. Look at the pods with `kubectl describe deployment <name>` and `kubectl logs deployment/<name> -c tor`, or `-c onionbalance`.         |
| `ProgressDeadlineExceeded` | Stalled     | The rollout did not finish within `progressDeadlineSeconds`. Look at the pods as for `Unavailable`. It clears when a rollout finishes.                     |

If tor's log says `Unparseable address in hidden service port configuration`, the host of a `target` does not exist. Create the Service, or correct the `target`.

### TorIngress

A TorIngress reports the state of the OnionBalance, OnionServices and OnionKeys it creates. Fix them through the TorIngress: `spec.onionBalance` and `spec.onionService` configure them.

| Reason                                                                       | Outcome     | What to do                                                                                                                                                                    |
| ---------------------------------------------------------------------------- | ----------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `OnionKeyPending`, `OnionKeyNotFound`, `OnionKeyNotReady`, `OnionKeyStalled` | As above    | The OnionKey named in `spec.onionBalance.onionKey.name`, or one generated for an OnionService; the message names it. As [above](#onionservice-and-onionbalance-the-onionkey). |
| `OnionBalancePending`                                                        | Progressing | Nothing: the OnionBalance is being created or updated.                                                                                                                        |
| `OnionBalanceNotReady`                                                       | Blocked     | Fix the OnionBalance through `spec.onionBalance`. The message includes the OnionBalance's own.                                                                                |
| `OnionBalanceStalled`                                                        | Stalled     | Fix the OnionBalance through `spec.onionBalance`. The message includes the OnionBalance's own.                                                                                |
| `OnionServicesPending`                                                       | Progressing | Nothing: an OnionService is being created or updated.                                                                                                                         |
| `WaitingForReplicas`                                                         | Progressing | Nothing: some OnionServices are ready but not all. If it persists, the message names those that are not.                                                                      |
| `OnionServicesNotReady`                                                      | Blocked     | Fix the OnionServices through `spec.onionService`. The message names up to three, with their own messages.                                                                    |
| `OnionServicesStalled`                                                       | Stalled     | Fix the OnionServices through `spec.onionService`. The message names up to three, with their own messages.                                                                    |
| `TooManyOnionServices`                                                       | Stalled     | From before 2.0 only. Lower `spec.onionService.replicas` to 10 or less.                                                                                                       |

The OnionKeys a TorIngress generates for its OnionServices repair themselves, so a problem with one is usually a rejected Secret write, `ApplyRejected`.

## Ready, but the address does not load

A new address can take a few minutes to become reachable over Tor. If it still does not load, check that the `target` of each port answers from the resource's namespace:

```shell
kubectl run target-test -n <namespace> --rm -i --restart=Never --image=curlimages/curl -- -sS http://example:80
```

If it answers, tor may still use an old IP address of the `target`: see [Targets](../custom_resource_definitions/onionservice.md#targets).
