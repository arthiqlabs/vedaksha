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
