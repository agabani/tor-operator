# The build matches the runtime image's Python, and links /usr/bin/python, its path there, so
# the virtualenv works in it: https://github.com/GoogleContainerTools/distroless/blob/main/python3/README.md
FROM python:3.13-slim-trixie@sha256:8babce8949bb000dab731bfbba037feafc24364b72a509d4d7ef925dd4ac8fac AS build

ARG ONIONBALANCE_COMMIT=36938bf60cc71745fc9ac7b44a79ec9c06ac620e
ARG ONIONBALANCE_VERSION=0.2.4

RUN apt-get update && \
    apt-get install --no-install-suggests --no-install-recommends --yes \
    ca-certificates \
    git && \
    ln -s /usr/local/bin/python /usr/bin/python && \
    /usr/bin/python -m venv /venv

RUN git clone https://gitlab.torproject.org/tpo/onion-services/onionbalance.git

WORKDIR /onionbalance

RUN git fetch && git checkout ${ONIONBALANCE_VERSION} && \
    test "$(git rev-parse HEAD)" = "${ONIONBALANCE_COMMIT}"

RUN mkdir /sources && \
    git archive --format=tar.gz --prefix=onionbalance-${ONIONBALANCE_VERSION}/ \
    -o /sources/onionbalance-${ONIONBALANCE_VERSION}.tar.gz ${ONIONBALANCE_COMMIT}

# Publish changed instances within 5 minutes instead of up to 15, and let both intervals be set. tor
# asks each of an address's 6 directories once in 15 minutes, so a fetch more often than every 150
# seconds would run out of them.
RUN cat >> onionbalance/hs_v3/params.py <<'EOF'


def _seconds(name, default):
    value = os.environ.get(name, default)
    if not (value.isascii() and value.isdigit() and int(value) > 0):
        raise SystemExit(f"{name} must be a whole number of seconds above 0, not {value!r}")
    return int(value)


INITIAL_CALLBACK_DELAY = 30
FETCH_DESCRIPTOR_FREQUENCY = _seconds("ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY", "180")
PUBLISH_DESCRIPTOR_CHECK_FREQUENCY = _seconds("ONIONBALANCE_PUBLISH_DESCRIPTOR_CHECK_FREQUENCY", "30")
EOF

# Check that onionbalance still uses them, and that a value it can't use stops it.
RUN <<'EOF'
set -eu
export PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=onionbalance/hs_v3
params() {
    python -c 'import params as p
print(p.INITIAL_CALLBACK_DELAY, p.FETCH_DESCRIPTOR_FREQUENCY, p.PUBLISH_DESCRIPTOR_CHECK_FREQUENCY)'
}
for name in INITIAL_CALLBACK_DELAY FETCH_DESCRIPTOR_FREQUENCY PUBLISH_DESCRIPTOR_CHECK_FREQUENCY; do
    grep -q "params\.$name\b" onionbalance/hs_v3/manager.py
done
test "$(params)" = "30 180 30"
export ONIONBALANCE_PUBLISH_DESCRIPTOR_CHECK_FREQUENCY=300
test "$(ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY=600 params)" = "30 600 300"
for value in "" 0 -1 1.5 fast; do
    if ONIONBALANCE_FETCH_DESCRIPTOR_FREQUENCY="$value" params 2>/dev/null; then exit 1; fi
done
EOF

# Keep onion addresses out of every log line, as tor does, and what anyone who guesses one could
# compute from it: its blinded keys and their hashes, as hex or base64, and the relays and
# positions in the hash ring that its descriptors go to.
RUN grep -qx 'import logging' onionbalance/common/log.py && \
    cat >> onionbalance/common/log.py <<'EOF'


import re

_SCRUBBED = re.compile(
    r"[a-z2-7]{56,}(?:\.onion)?|\b[0-9a-f]{64,}\b|\$?\b[0-9a-f]{40}\b(?:[~=]\w+)?|[a-z0-9+/]{43}="
    r"|(?<=position )\d+",
    re.IGNORECASE,
)
_format = logging.Formatter.format


def _format_scrubbed(self, record):
    return _SCRUBBED.sub("[scrubbed]", _format(self, record))


logging.Formatter.format = _format_scrubbed
EOF

RUN git diff > /sources/onionbalance-${ONIONBALANCE_VERSION}.patch

COPY build-requirements.txt requirements.txt /requirements/

# stem has no wheel, so it is built, like onionbalance, with the setuptools of the first step.
RUN export PIP_DISABLE_PIP_VERSION_CHECK=1 PIP_NO_DEPS=1 && \
    /venv/bin/pip install --only-binary :all: --require-hashes -r /requirements/build-requirements.txt && \
    /venv/bin/pip install --only-binary :all: --no-binary stem --no-build-isolation --require-hashes \
    -r /requirements/requirements.txt && \
    /venv/bin/pip install --no-build-isolation . && \
    /venv/bin/pip check && \
    /venv/bin/pip uninstall --yes pip && \
    /venv/bin/python -c 'import logging, onionbalance.common.log; \
    message = "a" * 56 + ".onion " + "0f" * 32 + " " + "0F" * 20 + " $" + "0F" * 20 + "~Relay b\x27" + "A+/9" * 10 + "Ab0=\x27 position 3957"; \
    record = logging.makeLogRecord({"msg": message}); \
    assert logging.Formatter().format(record) == "[scrubbed] [scrubbed] [scrubbed] [scrubbed] b\x27[scrubbed]\x27 position [scrubbed]"'

FROM scratch AS rootfs

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /onionbalance/COPYING /licenses/onionbalance/LICENSE

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /sources/ /usr/src/onionbalance/
COPY --chown=0:0 --chmod=644 Dockerfile build-requirements.txt requirements.txt /usr/src/onionbalance/

COPY --from=build --chown=0:0 /venv/ /venv/

FROM gcr.io/distroless/python3-debian13:latest@sha256:d8a7b1a5a8bacc87574b8e37fafaa834f87acfca20ee2cbeddda6f4c8fa4764d

COPY --from=rootfs / /

ENV PATH="/venv/bin:${PATH}"

USER 10001:10001

ENTRYPOINT []
CMD ["onionbalance"]
