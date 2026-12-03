# v11.2.0

Minor release of internal audit findings, grouped by surface. Several change a
value a caller reads: the Sanskrit locale strings, the `applying` flag of an
aspect, Sun rise and set, the cusps of Porphyry and Sripathi at polar
latitudes, which transits a search returns, and the limits and refusals listed
under the MCP server and the WebAssembly binding.

**One change breaks a call form in the Python library.** `call_tool` takes the
tool name positional-only, so `call_tool(name="compute_houses", ...)` now raises
`TypeError`. Pass the name first: `call_tool("compute_houses", ...)`. The
details are under Python library and server.

## Aspects, transits and returns (`vedaksha-astro`)

- **The `applying` flag of an aspect was inverted when the first body trailed
  the second.** `determine_motion` measured the orb against the aspect angle
  only. When the first body sits behind the second, the directed longitude
  difference is above 180 degrees and the same aspect lies at 360 minus its
  angle, which the orb function never considered. Applying and separating came
  out swapped for every aspect except the conjunction and the opposition. The
  orb is now the distance to the nearer of the two angles, for the current and
  the stepped position. `compute_natal_chart` and every surface built on the
  same aspect search report the corrected flag, so some aspects change from
  applying to separating and the reverse.
- **Transits the search dropped are found.** The scan refused a sign change
  unless the opening sample of the window lay within `max_orb + 5` degrees of
  the target. The guard was meant to reject the jump at the 180 degree branch
  cut of the signed aspect function. It also rejected most crossings by a fast
  body, since the Moon covers 12 to 15 degrees a day against a guard of about
  6. The scan now rejects the branch cut by its size (a real crossing changes
  the function by under 180 degrees between samples, a jump by over 180), so
  every real crossing reaches the bisection.
- **A solar or lunar return no longer lands on the antipode.**
  `longitude_crosses` also flipped where the body passes the opposite point of
  the target, so `lunar_return` and `find_return` could report the opposition.
  `find_return` bisected without checking that the window held the target, so
  `solar_return` answered the end of the window for a search start a few days
  off. It now returns `None` when the window holds no crossing.
- **`TransitEvent.applying` is true for every event `search_transits`
  returns.** It compared the orb at the window's two grid samples, so the same
  crossing read true or false by grid phase. An exact crossing is always
  reached by a closing orb, so the flag is now computed from the direction of
  motion and is always true. The field stays so the type and the MCP output
  keep their shape. Its documentation and the `search_transits` output schema
  say so. `compute_transit` reports a flag that varies, as described under the
  MCP server.
- **Bisection returns an exact midpoint.** When the aspect function was
  exactly zero at a midpoint, the product test moved the bracket to the half
  without a crossing and the search ran to the end of the window. A Sun at one
  degree a day against a natal point at 30.5 over days 30 to 31 returned day
  31 instead of 30.5.
- **A stellium is reported once.** `detect_stelliums` emitted every three-body
  subset of a cluster before the cluster itself, so a cluster of `k` bodies
  appeared `2^k - k(k-1)/2 - k - 1` times (five bodies gave sixteen
  patterns). Only maximal groups are reported now. Two maximal groups can
  still overlap, because conjunction within an orb is not transitive.
- `Sign::from_index` documents what it does: it wraps modulo 12 in every build
  profile and never panicked. No behaviour changed.

## Sun rise and set, and houses (`vedaksha-astro`)

- **The Sun's rise, set and transit use the true obliquity.** The Sun's
  apparent ecliptic place already carries nutation, and it was rotated onto the
  equator by the mean obliquity, which left the nutation in obliquity (up to
  about 9 arcseconds) in the Sun's declination and right ascension and put the
  Sun in a different frame from the Moon. Sunrise, sunset and transit instants
  move by 0.01 to 0.7 s at mid latitudes, by 2.5 to 3.2 s at 64 degrees north
  and at the Arctic circle, and by more nearer a pole. Values anchored to them
  move with them, for example the panchanga vara and the rahu and gulika kalam
  windows (by 0.06 to 0.14 s at Chennai). The position-only analytical digest
  does not read this function and is unchanged.
- **Porphyry and Sripathi fall back at polar latitudes.**
  Porphyry trisects the forward arcs between the angles and assumes each is
  under 180 degrees. Where the ascendant lies 180 degrees or more ahead of the
  midheaven (RAMC 270, latitude 80, obliquity 23.44) the twelve cusps wrapped
  the zodiac three times while `polar_fallback` stayed false. When any arc
  reaches 180 degrees Porphyry now returns equal houses with
  `polar_fallback` true, as Placidus and Koch already do, and Sripathi takes its
  usual midpoints of those cusps and carries the same flag. The trigger is the
  arc, so a polar chart with sound quadrants keeps its trisected cusps.

## Ephemeris providers (`vedaksha-ephem-core`)

- **A non-finite Julian Date is refused.** NaN passed the range guard
  (`jd < MIN || jd > MAX` is false for NaN) and the analytical and Chebyshev
  providers returned `Ok` with NaN coordinates, the Chebyshev provider after
  fitting and caching a segment for it. All entry points now reject it, and
  `SpkReader` answers `DateOutOfRange`. Output for a finite date in range is
  unchanged.
- **DAF and SPK parsing is stricter.** `DafFile::parse` used the record counts
  and segment addresses unchecked, so a malformed file could panic on an
  overflow or an out-of-bounds slice. It now requires ND = 2 and NI >= 6,
  checks that each summary fits a record, that each count and record number
  lies inside the file, that the summary chain does not loop, and that
  `1 <= start <= end` lies within the file. The SPK Type 2 reader checks the
  interval length, record size, record count and the segment's extent, and
  refuses a zero or non-finite half-span. Each of these returns
  `InvalidFormat`.
- **The SPK reader picks the segment that covers the epoch.** `find_segment`
  returned the first segment for the target and ignored the epoch, so a second
  segment covering the query was never used. It returns the first segment whose
  range covers the epoch, and when none does it reports the union of the
  body's spans.

## Vedic (`vedaksha-vedic`)

- **New API.** `VargaType` implements `FromStr` (by name, `dN` or `d-N`, in any
  case, for all sixteen) with an `UnknownVargaType` error, and
  `VargaType::ALL` lists the sixteen in order. The MCP server and the
  WebAssembly binding use it in place of their own tables.
- **Dasha balance follows the normalized longitude.** Vimshottari, Ashtottari
  and Yogini chose the starting lord from a longitude that was normalized and
  snapped to a nakshatra boundary, but measured the elapsed share from the raw
  value. An input of 360.0, -10.0 or 370.0, or a value just below 360 inside
  the snap tolerance, gave a balance outside 0 to 1 and a negative or inflated
  first maha dasha. Both now read the same longitude. Input in `[0, 360)` and
  clear of a boundary gives identical results.
- **Shadbala guards.** `dig_bala` subtracted on a `u8` for a bhava far from the
  strong house, which underflowed for a bhava such as 20 (a panic in a debug
  build, a wrapped value in release). A bhava outside 1 to 12 now scores 0, as
  `kendradi_bala` does. `uccha_bala` folded an unreduced longitude difference
  (740 degrees gave 183.3 virupas) and now reduces it first. `cheshta_bala`
  tested the sign of the speed before the stationary band, so -0.005 graded 60
  and +0.005 graded 30. The band is tested first and is symmetric.

## Locale (`vedaksha`)

- **The Sanskrit dignity, aspect and karana strings follow the documented
  index maps.** The Sanskrit dignity table listed exaltation, moolatrikona,
  own sign, fall and enemy sign, where the documented map and every other
  language use domicile, exaltation, detriment, fall and peregrine. The aspect
  table listed Vedic house-count names for the angular aspects, so index 1 was
  the 7th aspect. The karana names at indices 7 to 10 were each one position
  off. Each Sanskrit dignity and aspect entry is now the Hindi term at the same
  index with a nominative ending, or the same transliteration where Hindi
  transliterates an English word, and the karana names follow the documented
  order. This changes returned strings. The other languages are unchanged.

## Graph (`vedaksha-graph`)

- **Cypher emitter escapes node and edge ids.** Ids went into single-quoted
  literals unescaped while every property string was escaped, so an id such as
  `x'}) DETACH DELETE n //` in a caller-supplied graph closed the literal and
  ran as statement text. Ids take the same escaping as the other literals.
- **JSON-LD output carries an `@vocab`.** The context defined the class and
  relation terms but no vocabulary, and a processor drops a key that is neither
  a defined term nor an IRI. Property keys such as `name`, `longitude`,
  `julianDay`, `from`, `to`, `orb` and `aspectType` disappeared on expansion.
  The context now sets `@vocab` to the ontology base.
- **SurrealQL output is idempotent and its edges resolve.** Sign, nakshatra and
  fixed-star nodes share record ids across charts but were written with
  `CREATE`, so loading a second chart into one database failed on all twelve
  signs. They use `UPSERT`, and chart-scoped nodes keep `CREATE`. `RELATE`
  joined records in a `node` table that nothing creates, so every edge
  dangled. It now names the typed table each endpoint was created in. An edge
  whose endpoint is not a node of the graph is an emit error.
- **An out-of-range `sign_index` no longer wraps onto another sign.**
  `chart_to_graph` reduced it modulo 12, so index 13 produced a planet node
  that said 13, a `PlacedIn` edge to Taurus and Taurus's ruler as dispositor.
  Such a planet now gets no `PlacedIn` edge and no dispositor. The new
  `try_chart_to_graph` returns an error naming the planet and the value.
  `chart_to_graph` keeps its signature.
- `ontology/vedaksha-ontology.json` no longer lists a Yoga node or a `HAS_YOGA`
  edge. Neither exists in the code. It now lists the nine node types and
  twelve edge types the crate defines.

## MCP server (`vedaksha-mcp`)

- **New input limits.** `search_transits` accepts at most 10 `bodies` and 64
  `natal_positions`, and scans a body named twice once. A repeated `aspects`
  entry (for example `Trine` and `trine`) is also scanned once, so such a
  request no longer returns every event twice. `compute_synastry`
  accepts at most 64 entries in each chart. `compute_vargas` answers a division
  named more than once a single time, and a list can name at most 16 distinct
  divisions, the sixteen vargas that exist. Spellings are resolved before they
  are counted, so `D9`, `d-9` and `navamsha` are one division, and a string that
  names no varga is refused with `Unknown varga type: {code}`. The limits are
  in the input schemas in `tools/mcp-tools.json`. Before, a body under the 1
  MiB request cap could force work and memory far out of proportion to its
  size.
- **`compute_vargas` checks `planet_longitude`.** It must be finite and in
  `[0, 360)`, like the other tools. It was echoed back unchanged.
- **`compute_transit` computes `applying` from the orb.** It was true when the
  transiting body's speed was positive, so a direct body past the exact moment
  read as applying and a retrograde body approaching it as separating. It now
  compares the orb with the orb a moment later, from the signed offset to the
  exact moment and the speed.
- **`emit_graph` refuses a planet whose `sign_index` is above 11** with an
  `INVALID_PARAMETER` error that names the planet and the index. It built the
  graph without that planet's `PlacedIn` edge before.
- The `search_transits` description and output schema say that `applying` is
  always true. `tools/mcp-tools.json` is regenerated.

## WebAssembly binding (`vedaksha-wasm`)

- **Inputs are validated.** `compute_houses` and `compute_natal_chart` accepted
  a non-finite or out-of-range latitude, longitude, RAMC or obliquity and
  returned a chart for no real place. They now refuse them: latitude in
  `[-90, 90]`, longitude in `[-180, 180]`, RAMC in `[0, 360)` and obliquity in
  `[0, 90)`, with the wording `compute_shadbala` uses. `compute_natal_chart`
  also refuses a month, day, hour, minute or second that is not a real clock
  reading, with the leap rule of `calendar_to_jd` (Julian before 1582-10-15,
  Gregorian after), and refuses 1582-10-05 to 1582-10-14, the ten days the
  Gregorian reform dropped. `sign_name`, `nakshatra_name` and `planet_name` return an
  error for an index past the table instead of trapping. `compute_bhavas`
  refuses planets JSON that is not an object instead of dropping the
  placements.
- **`compute_varga` accepts all sixteen vargas.** It kept a private table of
  seven names and refused the other nine, which the engine and the MCP tool
  accept. It uses `VargaType::from_str`, with the message `Unknown varga: {s}`.
- **The south node bodies and the alias `ketu` are accepted** by
  `body_from_name`. The engine already computed them.

## Python library and server

- **`call_tool` takes the tool name positionally.** The signature is
  `call_tool(self, name, arguments=None, /, **kwargs)`, with the name and the
  optional mapping of arguments positional-only, so a tool argument called
  `name` or `self` reaches the engine and no longer raises `TypeError`.
  `call_tool("t", a=1)` still works. The tool name can no longer be passed as
  the keyword `name=`. A repeated key, or an arguments object that is not a
  mapping, is a `TypeError`. REST and the CLI pass their parsed JSON as the
  mapping.
- **A REST body with a key called `name` is a normal call.** It came back as an
  HTTP 500. Bad arguments answer 4xx.
- **`vedaksha call` reports invalid `--args` as an error.** Invalid JSON or a
  value that is not an object printed a traceback. It now prints `error: ...`
  and exits 2, before the engine loads.
- **The HTTP server decides its Origin rule from whether auth is required.**
  With `--insecure-no-auth` and `VEDAKSHA_MCP_TOKEN` exported (even empty), the
  token was still passed to the origin check, so the default `*` admitted every
  site while every request was authorized. A page on any origin could call the
  open local engine. `python -m vedaksha.mcp` now drops the exported token when
  auth is off, and the handler passes the effective requirement.
- `tests/conformance/native_fixture.json` is regenerated.

## Tests, tooling and documentation

- Accuracy and oracle tests that logged a provider error and continued, and
  asserted only an upper bound on the survivors, now fail on an error and
  assert how many comparisons ran. A partial JPL Horizons answer fails the
  lunar test and a total outage fails it when `VEDAKSHA_REQUIRE_FIXTURES` is
  set. The lunar Horizons grid runs from -1000 to +3000 CE, and the header and
  comments now say so. The solar deflection oracle reads its UTC tag as TT.
- The MCP consistency tests for retrograde detection, non-finite input, dasha
  and invalid input call product code and require every case to pass, in place
  of a tolerance of 99% or 90%.
- The Python parity test compares the wasm and native responses as text, so a
  respelled number or a reordered key fails it. The HTTP auth test serves on a
  free port, waits for readiness and stops its server.
- `scripts/generate_vsop87a.py` uses https only, pins a SHA-256 and size per
  source file and writes downloads atomically. `check_spec_hygiene.py` scans
  the part of a line the allowlist does not cover, `check_spdx_headers.py`
  reads tracked paths with spaces or non-ASCII names, and
  `generate_horizons_oracle.py` checks each body's row count.
- CI: the benchmark step fails when `cargo bench` fails, the Docker `:latest`
  tag is pushed only for the highest `vX.Y.Z` tag, and the release test job
  runs `check_internal_dep_versions.py`.
- The abstract of the paper states the sampled span as 1564 to 2614 CE, and
  several date, ratio, count and unit slips in the audit records are corrected.
