FROM rust:trixie@sha256:197e079cca950a0a98a9f397bc58ba4a2f5880904437a92cd43c02bf42245401 AS build

# 1a: Prepare toolchain
RUN apt-get update \
  && apt-get install -y --no-install-recommends musl-tools \
  && rm -rf /var/lib/apt/lists/*

RUN rustup target add "$(uname -m)-unknown-linux-musl"

COPY --chown=0 tools/Cargo.toml /tmp/tools.toml
RUN cargo install cargo-auditable --locked \
  --version "$(sed -n 's/^cargo-auditable = "=\(.*\)"$/\1/p' /tmp/tools.toml)"

# gcc's default outline atomics on aarch64 need glibc's `__getauxval`
ENV CFLAGS_aarch64_unknown_linux_musl=-mno-outline-atomics

# 1b: Download and compile Rust dependencies using fake source code and store as a separate Docker layer
WORKDIR /root

COPY --chown=0 .docker/main.rs src/
COPY --chown=0 Cargo.toml Cargo.lock ./

RUN cargo auditable build --locked --release --target "$(uname -m)-unknown-linux-musl"

# 1c: Build the application using the real source code
COPY --chown=0 . .

RUN cargo auditable build --locked --release --target "$(uname -m)-unknown-linux-musl" \
  && cp "target/$(uname -m)-unknown-linux-musl/release/tor-operator" /root/tor-operator

# 2: Copy the static executable to an empty Docker image
FROM gcr.io/distroless/static:latest@sha256:4c2cd1dee442c9a99924a378c7c126fac8fef14771579ef567c3f2bdd7a5122a

COPY --chown=0 --chmod=644 LICENSE docs/licenses/third_party.yaml /licenses/tor-operator/
COPY --chown=0 --from=build /root/tor-operator /usr/bin/tor-operator

USER 10001:10001

ENTRYPOINT [ "tor-operator" ]
CMD [ "--help" ]
