# v11.0.0

Major release. One answer changes: the vedha check for Venus transiting the
11th or 12th place. Three things break: the vedha table's name in Rust and
on the wire, the Python floor, and (on the MCP surface) the protocol
revisions the server speaks. Every dependency, action and toolchain moves to
its current release.

## Changed answers, Vedic

- **Venus's 11th and 12th vedha places were swapped.** Phaladeepika ch. 26
  and Muhurta Chintamani ch. 4 give Venus's favourable places as
  1, 2, 3, 4, 5, 8, 9, 12, 11 and its vedha places as 8, 7, 1, 10, 9, 5, 11,
  6, 3, read in step: the 12th is obstructed from the 6th and the 11th from
  the 3rd. The table had the favourable column sorted and the vedha column
  left in text order, so it paired the 11th with the 6th and the 12th with
  the 3rd. Every `compute_gochara` answer with Venus in the 11th or 12th
  from the reference looked for obstructing grahas in the wrong sign. The
  other six grahas' rows already agreed with both texts. Reported by a
  downstream consumer.

## Breaking changes

- **`VedhaTable::Bphs29` is now `VedhaTable::Phaladeepika26`**, and the MCP
  and wasm `vedha_table` value `"Bphs29"` is now `"Phaladeepika26"` (still
  the default, still the only value). The old name cited BPHS ch. 29, which
  is the chapter on bhava padas and carries no vedha table; the module,
  type and field docs that repeated the citation now cite Phaladeepika
  ch. 26. A caller that passed `"Bphs29"` gets an invalid-parameter error;
  one that omitted the field is unaffected.
- **Python 3.11 or later.** 3.9 and 3.10 are past end of life, and the
  `rest` extra's current FastAPI and Uvicorn require 3.11. CI tests 3.11
  to 3.15.
- **wasmtime 45 or later** for the Python binding. The engine sets
  `Config.macos_use_mach_ports = False` on macOS; that property first
  exists in wasmtime 45, and on 20 to 44 the assignment silently did
  nothing.

## MCP: revision 2026-07-28, and the initialize-based revisions

The server advertised `2024-11-05` to every client whatever it asked for.
It now speaks four revisions: 2026-07-28 (the current one, stateless) and
2025-11-25, 2025-06-18 and 2024-11-05 (initialize-based). 2025-03-26 is not
offered: it requires servers to accept JSON-RPC batches, and no surface
here does.

- **Version negotiation.** `initialize` answers with the version the client
  asked for when it is one of the three legacy revisions, otherwise with the
  newest legacy revision not newer than the request, and otherwise with
  2025-11-25. A client that asked for 2024-11-05 still gets 2024-11-05;
  through v10 a client that asked for anything else got 2024-11-05 as well.
- **Modern requests.** A request whose `params._meta` carries
  `io.modelcontextprotocol/protocolVersion` is served statelessly, with no
  handshake. `server/discover` is new. Modern results carry `resultType`,
  and `server/discover` and `tools/list` carry `ttlMs` (one hour) and
  `cacheScope: "public"`. An unsupported version gets error -32022 listing
  the supported ones.
- **`ping`** answers `{}` for legacy clients (2026-07-28 removed it).
- **HTTP.** Modern POSTs must carry `MCP-Protocol-Version`, `Mcp-Method`
  and, for `tools/call`, `Mcp-Name`, matching the body (400 with -32020
  otherwise). Legacy clients need none of these. GET and DELETE on the MCP
  endpoint return 405; the informational GET response is gone, and
  `/health` remains. An unsupported modern version is answered -32022
  before the headers are checked.
- **Origin.** Requests with no `Origin` header, which is every non-browser
  client, are unaffected. When `VEDAKSHA_MCP_CORS_ORIGIN` names an origin, a
  request carrying a different one gets 403. The default `*` admits every
  origin while a bearer token is required; under `--insecure-no-auth` it now
  admits loopback origins only (`localhost`, `127.0.0.1`, `[::1]`). Through
  v10, any web page could POST to an unauthenticated server and read the
  answer.
- **2024-11-05 over HTTP.** That revision's HTTP transport is HTTP+SSE,
  which this server has never offered. It remains supported over stdio and
  for clients that POST `initialize` to the single endpoint.
- **Python (`python -m vedaksha.mcp --http`)** applies the same HTTP rules,
  serves POST on `/mcp` and `/` only, and `/health` returns
  `{"status": "ok"}`.
- **Rust API.** New public `vedaksha_mcp::protocol` module and
  `McpServer::handle_http`, with `HttpHeaders` and `HttpReply`, so an
  embedder's transport can apply the same status rules.

## Dependencies and toolchain

- Rust 1.100.1 (was 1.99.1). MSRV is unchanged at 1.89 and still checked.
- `cargo update` to the current release of every crate, including
  wasm-bindgen 0.2.130.
- Removed, because nothing used them: `serde-wasm-bindgen` from
  `vedaksha-wasm`, `thiserror` from `vedaksha-mcp`, and the `vedaksha-*`
  entries of `[workspace.dependencies]`, which no crate inherited.
- The Docker image runs on `debian:trixie-slim`. The builder image
  (`rust:1.89-slim`) had moved to Debian 13 while the runtime stayed on
  Debian 12; both stages now name trixie.

## Release pipeline

- The GitHub release now carries the wasm package. Through v10.2.0 the
  release job downloaded it into the wrong directory and attached nothing.
- Every GitHub Action is at its latest major (Node 24 runtime). Third-party
  actions are pinned to commit SHAs and updated by a monthly Dependabot PR.
- The separate `rustsec/audit-check` job is gone; `cargo deny check` already
  checks the same advisory database. Its `version` pin, which the action
  never read, is removed.
- `wasm-pack` is pinned (0.15.1, `--locked`) in the release build.

## Docker image name

The MCP server image is now `ghcr.io/arthiqlabs/vedaksha-mcp-server`. The
previous name, `ghcr.io/arthiqlabs/vedaksha-mcp`, moved to another account
and GHCR does not let a moved name be reused, so the v11.0.0 tag's own
Docker push failed. The image was built from the v11.0.0 source and pushed
under the new name by `publish-docker.yml`, and the MCP Registry entry
points at it. Images up to v10.2.0 are not under the new name.
