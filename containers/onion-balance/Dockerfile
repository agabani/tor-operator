# The build matches the runtime image's Python, and links /usr/bin/python, its path there, so
# the virtualenv works in it: https://github.com/GoogleContainerTools/distroless/blob/main/python3/README.md
FROM python:3.13-slim-trixie AS build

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

# Publish changed instances within 2 minutes instead of up to 15.
RUN sed -i \
    -e 's/^INITIAL_CALLBACK_DELAY = 45$/INITIAL_CALLBACK_DELAY = 30/' \
    -e 's/^FETCH_DESCRIPTOR_FREQUENCY = 10 \* 60$/FETCH_DESCRIPTOR_FREQUENCY = 60/' \
    -e 's/^PUBLISH_DESCRIPTOR_CHECK_FREQUENCY = 5 \* 60$/PUBLISH_DESCRIPTOR_CHECK_FREQUENCY = 30/' \
    onionbalance/hs_v3/params.py && \
    grep -qx 'INITIAL_CALLBACK_DELAY = 30' onionbalance/hs_v3/params.py && \
    grep -qx 'FETCH_DESCRIPTOR_FREQUENCY = 60' onionbalance/hs_v3/params.py && \
    grep -qx 'PUBLISH_DESCRIPTOR_CHECK_FREQUENCY = 30' onionbalance/hs_v3/params.py && \
    git diff > /sources/onionbalance-${ONIONBALANCE_VERSION}-timings.patch

RUN /venv/bin/pip install --disable-pip-version-check .

FROM scratch AS rootfs

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /onionbalance/COPYING /licenses/onionbalance/LICENSE

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /sources/ /usr/src/onionbalance/
COPY --chown=0:0 --chmod=644 Dockerfile /usr/src/onionbalance/Dockerfile

COPY --from=build --chown=0:0 /venv/ /venv/

FROM gcr.io/distroless/python3-debian13

COPY --from=rootfs / /

ENV PATH="/venv/bin:${PATH}"

ENTRYPOINT []
CMD ["onionbalance"]
