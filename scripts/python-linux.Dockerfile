# Linux CPython 3.14 with the pinned Rust toolchain, for `make python-linux`.
#
# The Python binding's CI job builds the wasm blob, regenerates the native
# parity fixture and runs pytest on ubuntu with the Python under test. This
# image holds the same three ingredients (Python, cargo, the wasm32 target) so
# scripts/python_linux.sh can run that job without a Linux host.
#
# Both bases are pinned by index digest, so a base-image change is a reviewed
# edit. python:3.14-slim was 3.14.11 and rust:1.100.1-slim-trixie matches
# rust-toolchain.toml; both are Debian trixie, so the toolchain copies across.
ARG PYTHON_IMAGE=python:3.14-slim@sha256:f184ac0582d6fbb935f7398493e0e2dc0a378afb0ee0ce9fe9cf42529e419f76
ARG RUST_IMAGE=rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819

FROM ${RUST_IMAGE} AS rust

FROM ${PYTHON_IMAGE}
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc libc6-dev \
 && rm -rf /var/lib/apt/lists/*
COPY --from=rust /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo /usr/local/cargo
# RUSTUP_TOOLCHAIN overrides rust-toolchain.toml, which would otherwise fetch
# clippy and rustfmt on first use; the Python job needs neither.
ENV RUSTUP_HOME=/usr/local/rustup \
    PATH=/usr/local/cargo/bin:$PATH \
    RUSTUP_TOOLCHAIN=1.100.1 \
    PIP_ROOT_USER_ACTION=ignore \
    PIP_DISABLE_PIP_VERSION_CHECK=1
RUN rustup target add wasm32-unknown-unknown
