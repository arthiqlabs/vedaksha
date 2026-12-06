# Unreleased

The version number and the release date are set by the release step, which
renames this file to `CHANGELOG-vX.Y.Z.md`.

## House cusps on the MCP server and the WebAssembly binding

- **`compute_natal_chart` builds its houses from the true obliquity.** The
  MCP server and the WebAssembly binding built the RAMC from the true
  obliquity but passed the mean obliquity to `compute_houses`, which
  documents the true obliquity of the apparent equinox of date. Every cusp
  carried the nutation in obliquity, up to about 9 arcseconds. The ascendant,
  the MC and the twelve cusps move by that amount, more at high latitude
  (0.0016 degrees for the ascendant at 60 degrees north on 2000-01-01), and
  values built on them, such as the shadbala of a chart, move with them. The
  library's own `compute_chart` was not affected. Internal audit finding.
