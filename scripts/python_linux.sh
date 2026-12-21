#!/usr/bin/env bash
# Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
# Vedaksha — Vision from Vedas
# SPDX-License-Identifier: BUSL-1.1
#
# Run the Python binding's CI job (the `python` job in .github/workflows/ci.yml)
# on Linux CPython 3.14, inside a container: build the wasm blob, regenerate the
# native parity fixture, install, ruff, pytest. It catches what differs between
# macOS and Linux in the Python under test.
#
# The container matches the CI runner where stack use decides the result: the
# Python is setup-python's own x64 build, run as x86_64 (emulated on Apple
# silicon) with a 16 MiB stack, as GitHub's ubuntu runners give. With all three,
# CPython 3.14 parses 100000 levels of JSON nesting and then overflows
# re-encoding them, as CI did; drop any one and that failure never shows.
#
# The working tree is copied into the container (read-only mount, so nothing is
# written back to it); cargo's registry and target dir and pip's cache live in
# named volumes, so a rerun rebuilds only what changed.
#
# No Docker: one line on stderr and exit 1, because a gate that quietly skips
# this check cannot see the failures it exists for. SKIP_LINUX_PYTHON=1 opts out
# explicitly (one line on stdout, exit 0).
set -euo pipefail

if [ "${SKIP_LINUX_PYTHON:-}" = "1" ]; then
    echo "python-linux: SKIPPED (SKIP_LINUX_PYTHON=1); Linux CPython 3.14 is not checked"
    exit 0
fi

if ! docker info >/dev/null 2>&1; then
    echo "python-linux: no running Docker daemon; start Docker, or set SKIP_LINUX_PYTHON=1 to skip this check" >&2
    exit 1
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dockerfile="$root/scripts/python-linux.Dockerfile"
tag="vedaksha-python-linux:$(shasum "$dockerfile" | cut -c1-12)"

docker build --quiet --platform linux/amd64 --tag "$tag" --file "$dockerfile" "$root/scripts" >/dev/null

exec docker run --rm --platform linux/amd64 --ulimit stack=16777216 \
    --volume "$root":/src:ro \
    --volume vedaksha-python-linux-amd64-cargo:/cache/cargo \
    --volume vedaksha-python-linux-amd64-target:/work/target \
    --volume vedaksha-python-linux-amd64-pip:/cache/pip \
    --env CARGO_HOME=/cache/cargo \
    --env PIP_CACHE_DIR=/cache/pip \
    --env PYTHONDONTWRITEBYTECODE=1 \
    "$tag" bash -euxo pipefail -c '
        tar -C /src --exclude=./target --exclude=./.git -cf - . | tar -C /work -xf -
        cd /work/bindings/python
        python -VV
        ulimit -s
        ./scripts/build-wasm.sh
        python tests/conformance/generate_fixture.py
        pip install -e ".[dev,rest]" httpx2
        ruff check src tests
        pytest -q
    '
