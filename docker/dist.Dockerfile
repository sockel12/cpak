# Build environment for the static Linux binaries: the pinned Rust toolchain
# with the musl targets, and zig as the C cross-compiler and linker. The Rust
# version comes from rust-toolchain.toml; the image's own is only a start.
FROM rust:1.100.1-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f

COPY docker/dist-requirements.txt /toolchain/
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3-pip \
 && rm -rf /var/lib/apt/lists/* \
 && pip3 install --no-cache-dir --break-system-packages --only-binary :all: \
      --require-hashes --requirement /toolchain/dist-requirements.txt

COPY rust-toolchain.toml /toolchain/
RUN cd /toolchain && rustup toolchain install
