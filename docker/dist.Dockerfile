# Build environment for the static Linux binaries: the pinned Rust toolchain
# with the musl targets, and zig as the C cross-compiler and linker.
FROM rust:1

RUN apt-get update \
 && apt-get install -y --no-install-recommends python3-pip \
 && rm -rf /var/lib/apt/lists/* \
 && pip3 install --no-cache-dir --break-system-packages cargo-zigbuild

COPY rust-toolchain.toml /toolchain/
RUN cd /toolchain && rustup toolchain install
