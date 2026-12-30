# v11.2.2

Patch release. No computed value changes. The MCP servers no longer
stop on hostile input, the Rust MCP server moves off a `tiny_http` with two
security advisories, release files carry signed provenance, and the contact
address is now info@arthiq.com.

## Release

- **Release files carry signed build provenance.** Each MCP server binary and
  WebAssembly file attached to a GitHub release has a SLSA provenance
  attestation. Check one with
  `gh attestation verify <file> -R arthiqlabs/vedaksha`.
- **The release workflow supports trusted publishing on crates.io and PyPI**, a
  short-lived token issued to the workflow itself. It falls back to the stored
  token when a registry refuses the exchange.
- **The Docker image moves `:latest` only for the newest release**, so a
  patch on an older major cannot move it backwards.
- **A tag whose version fields disagree with it gets no GitHub release.**

## MCP servers

- **A line that is not valid UTF-8 is a parse error** on the stdio transport of
  the Rust and Python servers. It used to end the server.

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

## Dependencies

- **`tiny_http` 0.12.2** for the HTTP transport of the Rust MCP server.
  Earlier versions are affected by RUSTSEC-2026-0729 (CR and LF accepted in
  header values) and RUSTSEC-2026-0730 (request smuggling through an ignored
  `Transfer-Encoding` value). The server binaries and the Docker image ship
  with it, and the `http` feature now requires it.

## Contact address

- **The contact address is info@arthiq.com** in the licence files, the source
  headers, the package metadata, the project documents and the technical
  report. It replaces info@arthiq.net. Licence terms are unchanged.
