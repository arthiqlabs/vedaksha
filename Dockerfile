# Multi-arch build. `docker buildx build --platform linux/amd64,linux/arm64 .`
# builds each platform in its target-arch container, so TARGETARCH selects the
# right codegen below.
# Both stages name the Debian release. `rust:1.89-slim` moved to trixie
# (Debian 13) while the runtime stayed on bookworm (Debian 12), so the binary
# was linked against a newer glibc than the image it ran in. Naming the release
# in both tags keeps them from drifting apart again.
FROM rust:1.89-slim-trixie AS builder

# Populated by buildx: "amd64", "arm64", …
ARG TARGETARCH

WORKDIR /app
COPY . .

# Arch-appropriate codegen for the 4-wide SIMD lunar kernel:
#   amd64 → AVX2 (x86-64-v3, Haswell 2013+). Hosts without AVX2 will SIGILL;
#           relax to x86-64-v2 if pre-2013 x86 must be supported.
#   arm64 → NEON is the aarch64 baseline, so no target-cpu flag is needed.
RUN case "$TARGETARCH" in \
      amd64) export RUSTFLAGS="-C target-cpu=x86-64-v3" ;; \
      *)     export RUSTFLAGS="" ;; \
    esac; \
    cargo build --release --locked -p vedaksha-mcp

FROM debian:trixie-slim

# Ownership proof for the official MCP Registry. It refuses to list an OCI
# package unless the image itself carries this label matching server.json's
# `name` — the image is the claim, so the image has to make it. The v7.3.0
# image predates this and is therefore not listable; the registry entry
# regains its package block at the next release, when the image built from
# that tag carries the label. `check_mcp_image_label.py` keeps the two in step.
LABEL io.modelcontextprotocol.server.name="io.github.arthiqlabs/vedaksha-vedic-astrology"

COPY --from=builder /app/target/release/vedaksha-mcp /usr/local/bin/vedaksha-mcp

# Run as an unprivileged system user, named by number so Kubernetes can
# verify `runAsNonRoot` against it. The group is created first with the
# same id: `useradd --system` alone makes its group with a gid from the
# system range (999), which `USER 10001:10001` would not match.
RUN groupadd --system --gid 10001 vedaksha \
    && useradd --system --uid 10001 --gid 10001 --no-create-home \
       --shell /usr/sbin/nologin vedaksha
USER 10001:10001

EXPOSE 3100

# HTTP mode now requires auth: set VEDAKSHA_MCP_TOKEN at runtime, e.g.
#   docker run -e VEDAKSHA_MCP_TOKEN=… -p 3100:3100 <image>
# The container exits immediately if the token is absent (pass
# --insecure-no-auth only behind a trusted network boundary).
# The server runs as uid 10001 and writes no files; a change that adds file
# writes needs a path that user can write.
ENTRYPOINT ["vedaksha-mcp"]
CMD ["--http"]
