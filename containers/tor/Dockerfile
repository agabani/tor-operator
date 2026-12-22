ARG LIBEVENT_SHA=f7e9383b8c0baa81b687e5b5eecc01beefaf1b19b64151d95ed61647fe7a315c
ARG LIBEVENT_VERSION=2.1.13

ARG OPENSSL_SHA=cb6a1080edd2f71fd0cf785d57df479fe67998aa166151f407cb50e50db8fc62
ARG OPENSSL_VERSION=4.1.1

ARG TOR_SHA=d40321e3b9fadd8783e2c9d1606586592f2c65184b1c6e81d1fbe3fd586cdc59
ARG TOR_VERSION=0.4.9.18

ARG ZLIB_SHA=02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584
ARG ZLIB_VERSION=1.4

FROM ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd AS build

ARG LIBEVENT_SHA
ARG LIBEVENT_VERSION
ARG OPENSSL_SHA
ARG OPENSSL_VERSION
ARG TOR_SHA
ARG TOR_VERSION
ARG ZLIB_SHA
ARG ZLIB_VERSION

RUN apt update && \
    DEBIAN_FRONTEND=noninteractive \
    apt install -y --no-install-recommends \
    automake \
    build-essential \
    ca-certificates \
    curl

# download dependencies
RUN mkdir /sources

RUN curl -fsSLO --retry 3 "https://www.openssl.org/source/openssl-${OPENSSL_VERSION}.tar.gz" && \
    echo "${OPENSSL_SHA}  openssl-${OPENSSL_VERSION}.tar.gz" | sha256sum -c && \
    tar zxvf openssl-${OPENSSL_VERSION}.tar.gz && \
    mv openssl-${OPENSSL_VERSION}.tar.gz /sources/

RUN curl -fsSLO --retry 3 "https://github.com/libevent/libevent/releases/download/release-${LIBEVENT_VERSION}-stable/libevent-${LIBEVENT_VERSION}-stable.tar.gz" && \
    echo "${LIBEVENT_SHA}  libevent-${LIBEVENT_VERSION}-stable.tar.gz" | sha256sum -c && \
    tar zxvf libevent-${LIBEVENT_VERSION}-stable.tar.gz && \
    mv libevent-${LIBEVENT_VERSION}-stable.tar.gz /sources/

RUN curl -fsSLO --retry 3 "https://github.com/madler/zlib/releases/download/v${ZLIB_VERSION}/zlib-${ZLIB_VERSION}.tar.gz" && \
    echo "${ZLIB_SHA}  zlib-${ZLIB_VERSION}.tar.gz" | sha256sum -c && \
    tar zxvf zlib-${ZLIB_VERSION}.tar.gz && \
    mv zlib-${ZLIB_VERSION}.tar.gz /sources/

RUN curl -fsSLO --retry 3 "https://dist.torproject.org/tor-${TOR_VERSION}.tar.gz" && \
    echo "${TOR_SHA}  tor-${TOR_VERSION}.tar.gz" | sha256sum -c && \
    tar zxvf tor-${TOR_VERSION}.tar.gz && \
    mv tor-${TOR_VERSION}.tar.gz /sources/

# build dependencies
RUN cd openssl-${OPENSSL_VERSION} && \
    ./config --prefix=$PWD/install --libdir=lib no-shared no-dso no-docs no-tests && \
    make -j$(nproc) && \
    make install && \
    cd ..

RUN cd libevent-${LIBEVENT_VERSION}-stable && \
    ./configure CFLAGS="-I/openssl-${OPENSSL_VERSION}/install/include" LDFLAGS="-L/openssl-${OPENSSL_VERSION}/install/lib" --prefix=$PWD/install --disable-shared --enable-static --with-pic && \
    make -j$(nproc) && \
    make install && \
    cd ..

RUN cd zlib-${ZLIB_VERSION} && \
    ./configure --prefix=$PWD/install && \
    make -j$(nproc) && \
    make install && \
    cd ..

RUN cd tor-${TOR_VERSION} && \
    ./configure --prefix=$PWD/install --enable-static-tor \
    --disable-asciidoc \
    --enable-gpl \
    --with-libevent-dir=/libevent-${LIBEVENT_VERSION}-stable/install \
    --with-openssl-dir=/openssl-${OPENSSL_VERSION}/install \
    --with-zlib-dir=/zlib-${ZLIB_VERSION}/install && \
    sed -i 's/ -static$/ -static-pie/' Makefile && \
    make -j$(nproc) LDFLAGS="-z relro -z now -rdynamic" && \
    make install && \
    ./install/bin/tor --list-modules | grep -qx 'pow: yes' && \
    readelf -h ./install/bin/tor | grep -q 'Type: *DYN' && \
    ! readelf -l ./install/bin/tor | grep -q INTERP && \
    cd ..

FROM scratch AS rootfs

ARG LIBEVENT_VERSION
ARG OPENSSL_VERSION
ARG TOR_VERSION
ARG ZLIB_VERSION

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /tor-${TOR_VERSION}/LICENSE /licenses/tor/LICENSE
COPY --from=build --chown=0:0 --chmod=a=rX,u+w /usr/share/common-licenses/LGPL-3 /licenses/tor/equix/LICENSE
COPY --from=build --chown=0:0 --chmod=a=rX,u+w /usr/share/common-licenses/GPL-3 /licenses/tor/equix/GPL-3
COPY --from=build --chown=0:0 --chmod=a=rX,u+w /openssl-${OPENSSL_VERSION}/LICENSE.txt /licenses/openssl/LICENSE
COPY --from=build --chown=0:0 --chmod=a=rX,u+w /libevent-${LIBEVENT_VERSION}-stable/LICENSE /licenses/libevent/LICENSE
COPY --from=build --chown=0:0 --chmod=a=rX,u+w /zlib-${ZLIB_VERSION}/LICENSE /licenses/zlib/LICENSE

# The SBOM of the image includes this: scanners can't see what is built into tor
COPY --chown=0:0 --chmod=a=rX,u+w <<EOF /usr/share/sbom/tor.cdx.json
{
  "bomFormat": "CycloneDX",
  "specVersion": "1.5",
  "components": [
    {"type": "library", "name": "libevent", "version": "${LIBEVENT_VERSION}", "cpe": "cpe:2.3:a:libevent_project:libevent:${LIBEVENT_VERSION}:*:*:*:*:*:*:*"},
    {"type": "library", "name": "openssl", "version": "${OPENSSL_VERSION}", "cpe": "cpe:2.3:a:openssl:openssl:${OPENSSL_VERSION}:*:*:*:*:*:*:*"},
    {"type": "application", "name": "tor", "version": "${TOR_VERSION}", "cpe": "cpe:2.3:a:torproject:tor:${TOR_VERSION}:*:*:*:*:*:*:*"},
    {"type": "library", "name": "zlib", "version": "${ZLIB_VERSION}", "cpe": "cpe:2.3:a:zlib:zlib:${ZLIB_VERSION}:*:*:*:*:*:*:*"}
  ]
}
EOF

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /sources/ /usr/src/tor/
COPY --chown=0:0 --chmod=644 Dockerfile /usr/src/tor/Dockerfile

COPY --from=build --chown=0:0 --chmod=a=rX,u+w /tor-${TOR_VERSION}/install/bin/tor /usr/local/bin/tor

FROM gcr.io/distroless/static:latest@sha256:4c2cd1dee442c9a99924a378c7c126fac8fef14771579ef567c3f2bdd7a5122a

COPY --from=rootfs / /

USER 10001:10001

CMD ["/usr/local/bin/tor"]
