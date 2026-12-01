# v11.1.0

Minor release, MCP surface only. No computed value changes. Two changes
alter what an MCP client reads: a tool that refuses its arguments now
answers with a tool result marked `isError`, and the text block of a
result carries the same JSON as its `structuredContent`, which wraps the
five list-returning tools' output in an object on every surface. The Python
library and REST keep their error contract. The rest are protocol fixes
and HTTP hardening.

## Changed on the wire

- **A tool that refuses its arguments answers with `isError: true`.**
  Until now a refusal (a date out of range, a latitude past the pole, an
  unknown ayanamsha) was a JSON-RPC `-32602` error with the engine's
  `error_code` and `suggested_action` in `error.data`. The MCP tools page
  lists input validation errors under tool execution errors, reported in
  the result with `isError: true`, so a model can read the refusal and
  retry. The result's text is now the error as JSON:
  `{"error_code": ..., "message": ..., "suggested_action": ...}`, with no
  `structuredContent`. An unknown tool, a call with no `params`, and
  `arguments` that is not an object stay `-32602` protocol errors. A client
  that read `error.data.error_code` for a refusal reads `error_code` from
  the result text instead. This applies to every protocol revision the
  server speaks, including 2025-06-18, whose tools page lists invalid
  arguments among protocol errors.
- **A result's text is its `structuredContent`, serialized.** The five
  tools that return a list (`compute_karakas`, `compute_combustion`,
  `compute_drishti`, `compute_synastry`, `compute_composite`) carried a
  bare array in the text and the array wrapped in an object in
  `structuredContent`. Both now carry the wrapped object, for example
  `{"karakas": [...]}`. Every other tool's text is unchanged byte for byte.
  The Python `call_tool` and REST `/v1/<tool>` return the wrapped object
  for these five tools.

## Python library and REST: unchanged error contract

- `Vedaksha.call_tool` raises the same `ToolError` it raised before
  (`code` `-32602`, the message, and `data` carrying `error_code` and
  `suggested_action`) when a tool refuses, and REST still answers 422.

## MCP protocol and HTTP fixes

- **A legacy revision named in `_meta` is served.** A request whose
  `_meta["io.modelcontextprotocol/protocolVersion"]` names 2025-11-25,
  2025-06-18 or 2024-11-05 was refused with `-32022`, whose `supported`
  list named that same version, so a client that retried as the error
  suggested was refused again. It is now served as that revision serves
  it. Over HTTP it needs none of the 2026-07-28 headers, although an
  `MCP-Protocol-Version` it does send must match `_meta` (400, `-32020`).
- **A body the server cannot accept answers HTTP 400** with `-32700`, in
  the Rust and Python servers, instead of 200. The Python server also
  answers 400 to valid JSON that is not a request.
- **Base64 header values decode the same in Rust and Python.** Rust
  accepted a one-character final group, `=` inside the value and excess
  padding, which Python refused. Rust now refuses them too; one 40-row
  table pins both.
- **The Python HTTP server reads chunked bodies.** It ignored
  `Transfer-Encoding: chunked`, so a chunked POST arrived empty. It now
  decodes chunked bodies, caps any body at 1 MiB (413), answers 400 to
  malformed framing or `Content-Length`, 501 to a transfer coding other
  than `chunked`, and closes the connection after every refusal and on a
  request carrying both `Transfer-Encoding` and `Content-Length`.

## HTTP hardening

- **The Rust HTTP server caps a POST body at 1 MiB**, the Python
  transport's cap, and answers a larger body 413. It buffered a body of
  any size before.
- **The Python HTTP server no longer leaves a refused body on the
  socket.** A request it answered before reading its body (401, 403, 404,
  405, the CORS preflight, `/health`) kept the connection open, so a body
  that was itself a request was answered as the next one. Those answers
  now close the connection when the request declared a body. The Rust
  server was checked the same way and answers only the first request.
- **The Python HTTP server times a connection out after 30 seconds**, so
  a client that sends its body a byte at a time no longer holds a thread
  indefinitely.

## Container image

- **The MCP server image runs as a non-root user**, uid and gid 10001
  (`vedaksha`), set by number so a Kubernetes pod with
  `runAsNonRoot: true` can verify it. The image set no user before, so the
  HTTP server ran as root inside the container. The server writes no files
  and listens on 3100, so it needs nothing the unprivileged user lacks.

## Release pipeline

- `mcp-publisher` is pinned to v1.8.21 and its download is checked
  against the release's published SHA-256.
- The REST tests use `httpx2`, which Starlette's test client now asks
  for.
- v11.0.0's metrics, `CITATION.cff` and `codemeta.json` carried v10.2.0's
  release date; they were corrected on `main` after the release.
