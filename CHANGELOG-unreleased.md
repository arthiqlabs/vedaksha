# Unreleased

The version number and the release date are set by the release step, which
renames this file to `CHANGELOG-vX.Y.Z.md`.

## Release

- **Release files carry signed build provenance.** Each MCP server binary and
  WebAssembly file attached to a GitHub release has a SLSA provenance
  attestation. Check one with
  `gh attestation verify <file> -R arthiqlabs/vedaksha`.
- **crates.io and PyPI publish through trusted publishing**, a short-lived
  token issued to the release workflow itself, so no long-lived registry token
  is needed. PyPI also receives signed attestations for the wheel and sdist.
- **The Docker image moves `:latest` only for the newest release**, so a
  patch on an older major cannot move it backwards.
- **A tag whose version fields disagree with it gets no GitHub release.**

## Python MCP server

- **Hostile JSON is a parse error, not a crash.** An integer longer than
  Python's digit limit raised `ValueError` and deep nesting raised
  `RecursionError`. Neither was caught, so one such line ended the stdio
  server and dropped an HTTP connection. Both now answer with a JSON-RPC parse
  error (HTTP 400).
- **A non-ASCII bearer token is a 401**, not a dropped connection.

## Documentation

- The `vedaksha` crate's install snippet names major 11, not 10, and a guard
  now fails when it falls behind the workspace major.
- `codemeta.json` states Python 3.11 or later, as the package requires.
- `DataClassification` is documented as carried by the Chart node, which is
  what the graph does.
