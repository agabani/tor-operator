# Control Socket

Your own containers can control tor through its control socket, `/run/tor/control/socket`, with cookie authentication. The socket and its cookie, `/run/tor/control/cookie`, are on the pod's `run-tor` volume, in a directory only tor's user can open.

Mount the `run-tor` volume at `/run/tor` in your container. Tor reports the cookie's path, so it must be mounted there. On a TorIngress, add the container under `spec.onionBalance.deployment` or `spec.onionService.deployment`.

```yaml
apiVersion: tor.agabani.co.uk/v1
kind: OnionService
metadata:
  name: example
spec:
  deployment:
    containers:
      - name: controller
        image: example
        volumeMounts:
          - name: run-tor
            mountPath: /run/tor
```

- Run the container as tor's user. Every container in the pod runs as user `10001`, or the pod's `runAsUser`, unless it sets its own `runAsUser`: don't.
- Any container that mounts the `run-tor` volume can fully control tor. Mount it only in containers you trust.
- Tor requires cookie authentication on every control listener, including a `ControlPort` set in the [torrc template](torrc.md). To use a `ControlPort` instead of the socket, set `HashedControlPassword` in the template.
