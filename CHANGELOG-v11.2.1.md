# v11.2.1

Patch release of internal audit follow-ups. Some change a value a caller
reads: the house cusps of `compute_natal_chart` on the MCP server and the
WebAssembly binding, the `motion` of an aspect near exact, and a transit exact
at the start of a search, which is now returned.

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

## Aspects and transits

- **`find_aspects` reads applying or separating from the rate of the orb.**
  It used to step the faster body 0.01 day forward and compare orbs, so a fast
  body within that step's travel of exact (the Moon covers about 0.13 degrees)
  stepped through exact and an applying aspect was reported as separating.
  Internal audit finding.
- **`search_transits` reports a transit that is exact at `start_jd`.** An
  exact sample was credited to the scan window it ends, and the first sample
  ends none, so a body exact at the start of the search was never reported.
  Internal audit finding.

## Graph export

- **`SurrealDB` record ids drop a backslash.** An id ending in a backslash
  could escape the closing bracket of the record id. Node ids never contain
  one. Internal audit finding.

## Python binding

- **The REST server compares its bearer token in constant time**, as the MCP
  HTTP server already did. A non-ASCII `Authorization` header is a 401.

## Release and maintenance

- **The release stops when a crate does not reach the crates.io index in
  time**, instead of publishing crates that depend on it and failing on them.
  A rerun skips what is already published.
- **The npm package is published with provenance.**
- **The weekly coefficient checks treat a truncated download as an unreachable
  source, not as drift.** A dropped connection used to fail the VSOP87A check
  with a traceback, and a short file failed either check as if the
  coefficients had changed.

## Dependencies

- **`serde_json` 1.0.157 in the lockfile** for the MCP server binaries, the
  Docker image and the WebAssembly package, which ship with it. 1.0.154 is
  affected by RUSTSEC-2026-0649, RUSTSEC-2026-0650 (a stack overflow when
  parsing untrusted input) and RUSTSEC-2026-0659. `serde`, `serde_derive`,
  `serde_core` and `pin-project-lite` move off yanked versions. Library users
  resolve their own versions and should update `serde_json` too.
