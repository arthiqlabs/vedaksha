# Linux CPython 3.14 with the pinned Rust toolchain, for `make python-linux`.
#
# The Python binding's CI job builds the wasm blob, regenerates the native
# parity fixture and runs pytest on ubuntu with the Python under test. This
# image holds the same three ingredients (Python, cargo, the wasm32 target) so
# scripts/python_linux.sh can run that job without a Linux host.
#
# The Python is the build setup-python installs in CI (actions/python-versions,
# ubuntu 24.04, x64), not the official Docker image: on the same input the
# Docker build re-encodes 100000 levels of JSON nesting while this one
# overflows, and only this one matches CI. The tarball is pinned by sha256 and
# both bases by index digest, so any change to them is a reviewed edit.
ARG UBUNTU_IMAGE=ubuntu:24.04@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09
ARG RUST_IMAGE=rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819
ARG PYTHON_URL=https://github.com/actions/python-versions/releases/download/3.14.11-48195171397/python-3.14.11-linux-24.04-x64.tar.gz
ARG PYTHON_SHA256=ded22299dc644bb22b77e27ab224515d19b8488b8bae5693b1504c1fe0926636

FROM ${RUST_IMAGE} AS rust

FROM ${UBUNTU_IMAGE}
ARG PYTHON_URL
ARG PYTHON_SHA256
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev \
 && rm -rf /var/lib/apt/lists/*
# setup.sh is the tarball's own installer, the one setup-python runs: it
# unpacks into the tool cache, links python3 and runs ensurepip.
RUN curl -fsSL -o /tmp/python.tar.gz "$PYTHON_URL" \
 && echo "$PYTHON_SHA256  /tmp/python.tar.gz" | sha256sum -c - \
 && mkdir /tmp/python && tar -C /tmp/python -xzf /tmp/python.tar.gz \
 && cd /tmp/python && AGENT_TOOLSDIRECTORY=/opt/hostedtoolcache RUNNER_TOOL_CACHE=/opt/hostedtoolcache bash ./setup.sh \
 && rm -rf /tmp/python /tmp/python.tar.gz
COPY --from=rust /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo /usr/local/cargo
# RUSTUP_TOOLCHAIN overrides rust-toolchain.toml, which would otherwise fetch
# clippy and rustfmt on first use; the Python job needs neither.
ENV RUSTUP_HOME=/usr/local/rustup \
    PATH=/opt/hostedtoolcache/Python/3.14.11/x64/bin:/usr/local/cargo/bin:$PATH \
    RUSTUP_TOOLCHAIN=1.100.1 \
    PIP_ROOT_USER_ACTION=ignore \
    PIP_DISABLE_PIP_VERSION_CHECK=1
RUN python --version && pip --version && rustup target add wasm32-unknown-unknown
