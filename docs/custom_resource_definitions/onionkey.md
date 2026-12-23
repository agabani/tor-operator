# OnionKey

An OnionKey holds the key of an onion address, in a Secret with three entries: `hostname`, `hs_ed25519_public_key` and `hs_ed25519_secret_key`.

```console
$ kubectl get onionkey web-key
NAME      HOSTNAME        AUTO GENERATED   READY   REASON   AGE
web-key   example.onion   false            True    Ready    5m
```

**The key is the address.** Whoever has the key can publish at the address, and nobody can publish at it without the key. For an address you share with others, generate the key yourself, keep a copy outside the cluster, and import it.

**Publish at an address from one place only.** Two OnionBalances or OnionServices with the same key, even in different clusters, replace each other's entry in the Tor network. After you delete one, the address can still fail for more than an hour.

## Examples

### Generate a Key

{{#include ../getting_started.md:key}}

Then import the key, as in [Import a Key](#import-a-key).

### Import a Key

Create a Secret from a directory with only the key's three files, and an OnionKey that refers to it:

```shell
kubectl create secret generic web-key --from-file=onion-key/
```

```yaml
# onionkey.yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionKey
metadata:
  name: web-key
spec:
  secret:
    name: web-key
```

### Auto Generate

For a test address only. The operator generates a key and stores it in the Secret named in `secret.name`.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionkey_auto_generate/onionkey.yaml}}
```

The operator keeps the Secret valid:

- A missing or malformed secret key is replaced by a new one. The address changes, the old key is gone for good, and anyone you gave the address to can no longer reach you. The operator records a `Warning` `KeyReplaced` event.
- A missing, malformed or mismatched public key is recreated from the secret key.
- A missing, malformed or mismatched hostname is recreated from the public key.

A TorIngress generates its OnionServices' keys this way. That is safe there: only its OnionBalance's address is public, and that comes from the OnionKey you give it.

### Annotations, Labels and Names

Sets your own annotations, labels and names on the Secret that the operator generates.

```yaml
# onionkey.yaml
{{#include ../../example/templates/onionkey_aln/onionkey.yaml}}
```

## Every field and reason

`kubectl explain onionkey.spec --recursive` lists every field, and leaving out `--recursive` describes them. The whole definition is in [onionkey.yaml](onionkey.yaml). [Troubleshooting](../operations/troubleshooting.md#onionkey) says what to do about each reason.
