FROM rust:trixie AS build

# 1a: Prepare toolchain
RUN apt-get update \
  && apt-get install -y --no-install-recommends musl-tools \
  && rm -rf /var/lib/apt/lists/*

RUN rustup target add "$(uname -m)-unknown-linux-musl"

RUN cargo install cargo-auditable

# gcc's default outline atomics on aarch64 need glibc's `__getauxval`
ENV CFLAGS_aarch64_unknown_linux_musl=-mno-outline-atomics

# 1b: Download and compile Rust dependencies using fake source code and store as a separate Docker layer
WORKDIR /root

COPY --chown=0 .docker/main.rs src/
COPY --chown=0 Cargo.toml Cargo.lock ./

RUN cargo auditable build --release --target "$(uname -m)-unknown-linux-musl"

# 1c: Build the application using the real source code
COPY --chown=0 . .

RUN cargo auditable build --release --target "$(uname -m)-unknown-linux-musl" \
  && cp "target/$(uname -m)-unknown-linux-musl/release/tor-operator" /root/tor-operator

# 2: Copy the static excutable to an empty Docker image
FROM gcr.io/distroless/static

COPY --chown=0 --from=build /root/tor-operator /usr/bin/tor-operator

ENTRYPOINT [ "tor-operator" ]
CMD [ "--help" ]
