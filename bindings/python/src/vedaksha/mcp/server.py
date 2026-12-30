# SPDX-License-Identifier: BUSL-1.1
"""MCP server transports over the wasm engine.

The engine already speaks JSON-RPC 2.0 (it *is* an MCP server compiled to wasm),
so these transports are thin: read a request, hand the raw bytes to
``Engine.call_json``, write the response. The only real logic here is the HTTP
layer the engine lacks: bearer auth, ``Origin`` validation, routing, and the
header rules of the Streamable HTTP transport, which restate the ones in
``crates/vedaksha-mcp/src/server.rs`` (``McpServer::handle_http``) and
``main.rs`` so that this surface and the Rust binary answer alike.

Protocol versions, ``server/discover``, ``initialize`` negotiation and the
modern ``_meta`` rules all live in the engine; this module repeats only the
version lists, because an HTTP header is checked against them before the
request is forwarded.
"""
from __future__ import annotations

import base64
import binascii
import hmac
import json
import re
import sys
from typing import Any

from .._engine import Engine, default_engine

# Mirror crates/vedaksha-mcp/src/protocol.rs. The test suite asserts that the
# engine's `server/discover` lists exactly SUPPORTED_VERSIONS.
MODERN_VERSIONS = ("2026-07-28",)
LEGACY_VERSIONS = ("2025-11-25", "2025-06-18", "2024-11-05")
SUPPORTED_VERSIONS = MODERN_VERSIONS + LEGACY_VERSIONS

META_PROTOCOL_VERSION = "io.modelcontextprotocol/protocolVersion"
META_CLIENT_CAPABILITIES = "io.modelcontextprotocol/clientCapabilities"

PARSE_ERROR = -32700
METHOD_NOT_FOUND = -32601
INVALID_PARAMS = -32602
HEADER_MISMATCH = -32020
UNSUPPORTED_PROTOCOL_VERSION = -32022

# The largest POST body read, whether it is framed by `Content-Length` or by
# chunked transfer coding. A request is one JSON-RPC message; the largest real
# one is a chart handed to `emit_graph`, a few tens of kilobytes.
MAX_BODY_BYTES = 1 << 20

# The longest chunk-size line, chunk extensions included, and the most trailer
# lines, that a chunked body may carry.
_MAX_FRAMING_LINE = 4096
_MAX_TRAILER_LINES = 64

_ABSENT = object()

_PARSE_ERROR = {
    "jsonrpc": "2.0", "id": None, "error": {"code": PARSE_ERROR, "message": "Parse error"},
}


def origin_allowed(origin: str | None, allowed: str = "*", auth_required: bool = True) -> bool:
    """Whether a request's ``Origin`` header is acceptable.

    No ``Origin`` is always allowed: browsers attach one to a cross-origin
    request, and a DNS-rebinding page is a browser page, while every
    non-browser client sends none. A present ``Origin`` equal to ``allowed``
    (case-insensitively, ignoring a trailing slash) is allowed. ``*``, the
    default, admits every origin only while a bearer token is required; with
    auth off it admits loopback origins alone, since nothing else would stop a
    page on any site from calling the server. Same rule as
    ``vedaksha_mcp::protocol::origin_allowed``.
    """
    if origin is None:
        return True
    if allowed == "*":
        return auth_required or _is_loopback_origin(origin)
    return origin.strip().rstrip("/").lower() == allowed.strip().rstrip("/").lower()


def _is_loopback_origin(origin: str) -> bool:
    scheme_sep = origin.strip().find("://")
    if scheme_sep < 0:
        return False
    authority = origin.strip()[scheme_sep + 3:].split("/", 1)[0]
    if authority.startswith("["):
        host = authority[1:].split("]", 1)[0]
    else:
        host = authority.split(":", 1)[0]
    return host.lower() == "localhost" or host in ("127.0.0.1", "::1")


def decode_header_value(raw: str) -> str | None:
    """Decode a header value that may be wrapped in ``=?base64?...?=``.

    A value without the sentinel is returned as it is; ``None`` means the
    sentinel was present but its payload is not valid Base64 or UTF-8.
    """
    opening, closing = "=?base64?", "?="
    wrapped = raw.startswith(opening) and raw.endswith(closing)
    if not (wrapped and len(raw) >= len(opening) + len(closing)):
        return raw
    payload = raw[len(opening):-len(closing)]
    # The shape is checked here, not left to the standard library: what
    # base64.b64decode(validate=True) accepts differs across Python
    # versions (3.11 accepts excess padding that later versions refuse).
    # Same rule as the Rust transport's base64_decode: data characters from
    # the standard alphabet, a final group of 0, 2 or 3 of them, and `=`
    # only at the end, no more of it than completes that group.
    data = payload.rstrip("=")
    padding = len(payload) - len(data)
    leftover = len(data) % 4
    if (
        not re.fullmatch(r"[A-Za-z0-9+/]*", data)
        or leftover == 1
        or padding > (4 - leftover) % 4
    ):
        return None
    try:
        padded = data + "=" * (-len(data) % 4)
        return base64.b64decode(padded, validate=True).decode("utf-8")
    except (binascii.Error, ValueError):
        return None


def _meta_version(params: Any) -> Any:
    """The ``_meta`` protocol-version value of a request's params, or ``_ABSENT``.

    A request is modern when the key is present, whatever its value.
    """
    if isinstance(params, dict):
        meta = params.get("_meta")
        if isinstance(meta, dict) and META_PROTOCOL_VERSION in meta:
            return meta[META_PROTOCOL_VERSION]
    return _ABSENT


def _names_legacy_version(version: Any) -> bool:
    """Whether a ``_meta`` version names a legacy revision this server serves."""
    return isinstance(version, str) and version in LEGACY_VERSIONS


def _is_notification(request: Any) -> bool:
    """A valid JSON-RPC 2.0 notification: ``jsonrpc`` 2.0, a string ``method``, no ``id``."""
    return (
        isinstance(request, dict)
        and request.get("jsonrpc") == "2.0"
        and isinstance(request.get("method"), str)
        and "id" not in request
    )


def _error_body(request_id: Any, code: int, message: str, data: Any = None) -> str:
    error: dict[str, Any] = {"code": code, "message": message}
    if data is not None:
        error["data"] = data
    return json.dumps({"jsonrpc": "2.0", "id": request_id, "error": error})


def _unsupported_version_body(request_id: Any, requested: str) -> str:
    return _error_body(
        request_id,
        UNSUPPORTED_PROTOCOL_VERSION,
        "Unsupported protocol version",
        {"supported": list(SUPPORTED_VERSIONS), "requested": requested},
    )


def _mismatch_body(request_id: Any, why: str) -> str:
    return _error_body(request_id, HEADER_MISMATCH, f"Header mismatch: {why}")


def _header_rejection(
    request: dict[str, Any],
    protocol_version: str | None,
    mcp_method: str | None,
    mcp_name: str | None,
) -> str | None:
    """Apply the Streamable HTTP header rules; a response body means "answer 400".

    A *modern* request (one carrying the ``_meta`` protocol version) must carry
    ``MCP-Protocol-Version`` and ``Mcp-Method``, and ``Mcp-Name`` for
    ``tools/call``, each equal to its body value. A *legacy* request needs no
    header, but an ``MCP-Protocol-Version`` it sends must name a served legacy
    revision. A request that carries the ``_meta`` version but names a legacy
    revision is served as that revision serves it, so it needs none of those
    headers; the one it sends must equal the ``_meta`` value. Mirrors
    ``check_http_headers`` in ``server.rs``.
    """
    rid = request["id"]
    params = request.get("params")
    # `initialize` opens the legacy era whatever its `_meta` says, as the
    # engine's dispatcher treats it, so the header rules must not see it as modern.
    version = _ABSENT if request["method"] == "initialize" else _meta_version(params)

    if version is _ABSENT:
        if protocol_version is None or protocol_version in LEGACY_VERSIONS:
            return None
        if protocol_version in MODERN_VERSIONS:
            return _mismatch_body(
                rid,
                f"MCP-Protocol-Version '{protocol_version}' names a revision whose "
                f"requests carry _meta {META_PROTOCOL_VERSION}, and this request does not",
            )
        return _unsupported_version_body(rid, protocol_version)

    # The unsupported-version error offers the legacy revisions too, so a
    # request retried with one of them is served as that revision serves it
    # (`names_legacy_version` in protocol.rs).
    if _names_legacy_version(version):
        if protocol_version is not None and protocol_version != version:
            return _mismatch_body(
                rid,
                f"MCP-Protocol-Version '{protocol_version}' does not match "
                f"_meta {META_PROTOCOL_VERSION} in the body",
            )
        return None
    # An unsupported revision is answered -32022 before its headers are judged,
    # as in check_http_headers.
    if isinstance(version, str) and version not in MODERN_VERSIONS:
        return _unsupported_version_body(rid, version)
    if protocol_version is None:
        return _mismatch_body(rid, "MCP-Protocol-Version header is required")
    if version != protocol_version:
        return _mismatch_body(
            rid,
            f"MCP-Protocol-Version '{protocol_version}' does not match "
            f"_meta {META_PROTOCOL_VERSION} in the body",
        )
    if mcp_method is None:
        return _mismatch_body(rid, "Mcp-Method header is required")
    if mcp_method != request["method"]:
        return _mismatch_body(
            rid, f"Mcp-Method '{mcp_method}' does not match body method '{request['method']}'"
        )
    if request["method"] == "tools/call":
        body_name = params.get("name") if isinstance(params, dict) else None
        if mcp_name is None:
            return _mismatch_body(rid, "Mcp-Name header is required for tools/call")
        if decode_header_value(mcp_name) != body_name:
            return _mismatch_body(
                rid, f"Mcp-Name '{mcp_name}' does not match body name '{body_name or ''}'"
            )
    return None


def _status_for(request: Any, response: Any) -> int:
    """The HTTP status for an engine response, from the request and the error code.

    Only era-validation failures are not ``200``: a body the engine cannot parse
    as a JSON-RPC request (``-32700``), ``-32022`` and a malformed modern
    ``_meta`` are ``400``, and an unknown method in a modern request is
    ``404``. A request naming a legacy revision in ``_meta`` is served as that
    revision serves it, so it is always ``200``. A tool's own error stays
    ``200``, because a dual-era client
    probing with a call reads any ``4xx`` without a recognised modern error as
    proof of a legacy server. Mirrors the status ``McpServer::dispatch``
    returns in ``server.rs``.
    """
    if not isinstance(response, dict):
        return 200
    error = response.get("error")
    # Valid JSON that is not a JSON-RPC request (`[]`, `{"id": 1}`) is refused
    # by the engine as a parse error, whatever the request looked like.
    if isinstance(error, dict) and error.get("code") == PARSE_ERROR:
        return 400
    if not isinstance(request, dict):
        return 200
    if not isinstance(error, dict) or request.get("method") == "initialize":
        return 200
    params = request.get("params")
    version = _meta_version(params)
    if version is _ABSENT or _names_legacy_version(version):
        return 200
    code = error.get("code")
    if code == UNSUPPORTED_PROTOCOL_VERSION:
        return 400
    if code == METHOD_NOT_FOUND:
        return 404
    if code == INVALID_PARAMS:
        meta = params.get("_meta") if isinstance(params, dict) else None
        capabilities = meta.get(META_CLIENT_CAPABILITIES) if isinstance(meta, dict) else None
        if not isinstance(version, str) or not isinstance(capabilities, dict):
            return 400
    return 200


class _BodyRefused(Exception):
    """A request body this server will not read: the status and body to answer with."""

    def __init__(self, status: int, body: str) -> None:
        super().__init__(status)
        self.status = status
        self.body = body


def _refusal(status: int, what: str) -> _BodyRefused:
    return _BodyRefused(status, json.dumps({"error": what}))


def _malformed_body() -> _BodyRefused:
    # The same answer the Rust binary gives a body it cannot read.
    return _BodyRefused(400, json.dumps(_PARSE_ERROR))


def _read_chunked(rfile: Any, limit: int) -> bytes:
    """Decode a ``Transfer-Encoding: chunked`` body, refusing more than ``limit`` bytes.

    The framing is read strictly (RFC 9112 section 7.1): a hexadecimal size, an
    optional extension that is ignored, CRLF, that many bytes, CRLF, and after
    the zero-size chunk an optional trailer section that is read and dropped.
    Anything else is malformed. A chunk whose declared size would take the body
    past ``limit`` is refused before its data is read.
    """
    body = bytearray()
    while True:
        line = rfile.readline(_MAX_FRAMING_LINE + 1)
        if len(line) > _MAX_FRAMING_LINE or not line.endswith(b"\r\n"):
            raise _malformed_body()
        # No whitespace before the size; some, before the extension, is allowed.
        size_text = line[:-2].split(b";", 1)[0].rstrip(b" \t")
        if not re.fullmatch(rb"[0-9A-Fa-f]{1,8}", size_text):
            raise _malformed_body()
        size = int(size_text, 16)
        if size == 0:
            break
        if len(body) + size > limit:
            raise _refusal(413, "request body too large")
        data = rfile.read(size)
        if len(data) != size or rfile.read(2) != b"\r\n":
            raise _malformed_body()
        body += data
    for _ in range(_MAX_TRAILER_LINES):
        line = rfile.readline(_MAX_FRAMING_LINE + 1)
        if line == b"\r\n":
            return bytes(body)
        if len(line) > _MAX_FRAMING_LINE or not line.endswith(b"\r\n"):
            raise _malformed_body()
    raise _malformed_body()


class McpServer:
    """Wraps an :class:`~vedaksha._engine.Engine` for one-request dispatch."""

    def __init__(self, engine: Engine | None = None) -> None:
        self._engine = engine or default_engine()

    def handle(self, request: dict[str, Any]) -> dict[str, Any]:
        return self._engine.call_json(request)

    def handle_raw(self, raw: str) -> str | None:
        """Dispatch a raw JSON-RPC string, returning a raw JSON string.

        Returns ``None`` for a valid notification (``"jsonrpc": "2.0"``, a
        string ``method`` and no ``id``, such as the
        ``notifications/initialized`` every MCP client sends after
        ``initialize``): JSON-RPC 2.0 forbids answering one, so the transport
        writes nothing. An explicit ``"id": null`` is a request and is
        answered, and so is an invalid message without an ``id``.

        Malformed JSON yields a JSON-RPC parse-error response rather than an
        exception, matching the protocol's requirement that the transport
        always return a well-formed envelope.
        """
        try:
            request = json.loads(raw)
        except (ValueError, RecursionError):
            # ValueError, not only JSONDecodeError (its subclass): an integer
            # past Python's digit limit raises plain ValueError, and deep
            # nesting raises RecursionError. Either used to escape and end
            # the stdio loop on one hostile line.
            return json.dumps(_PARSE_ERROR)
        if _is_notification(request):
            return None
        try:
            return json.dumps(self.handle(request))
        except RecursionError:
            # Nesting the parser accepted (CPython 3.14+ parses far deeper on
            # Linux) but re-encoding it for the engine overflowed. The engine's
            # own parser stops at depth 128 with a parse error, so answer that.
            return json.dumps(_PARSE_ERROR)

    def handle_http(
        self,
        raw: str,
        *,
        protocol_version: str | None = None,
        mcp_method: str | None = None,
        mcp_name: str | None = None,
    ) -> tuple[int, str | None]:
        """Handle one POST body of the Streamable HTTP transport.

        Returns ``(status, body)``; a ``None`` body is a notification, answered
        ``202`` with nothing. The header arguments are the values of
        ``MCP-Protocol-Version``, ``Mcp-Method`` and ``Mcp-Name``. The rules
        are those of ``McpServer::handle_http`` in the Rust crate: a body that is
        not a JSON-RPC message is ``400`` with a parse error, a modern request
        without matching headers is ``400`` with ``-32020``, a legacy one needs
        none, and the status of the response follows the era rules.
        """
        try:
            request = json.loads(raw)
        except (ValueError, RecursionError):
            # See handle_raw for why ValueError and RecursionError.
            # Input the server cannot accept is an HTTP error, not a 200 that
            # carries one: the Streamable HTTP rule is that a server that
            # cannot accept the input "MUST return an HTTP error status code
            # (e.g., 400 Bad Request)".
            return 400, json.dumps(_PARSE_ERROR)
        if _is_notification(request):
            return 202, None
        try:
            if (
                isinstance(request, dict)
                and "id" in request
                and isinstance(request.get("method"), str)
            ):
                rejection = _header_rejection(request, protocol_version, mcp_method, mcp_name)
                if rejection is not None:
                    return 400, rejection
            response = self.handle(request)
        except RecursionError:
            # See handle_raw: too deep to re-encode, for the engine or in a
            # header rejection, which echoes the request's id and tool name.
            return 400, json.dumps(_PARSE_ERROR)
        return _status_for(request, response), json.dumps(response)


def serve_stdio(server: McpServer | None = None) -> None:
    """Serve MCP over stdin/stdout, one JSON message per line."""
    server = server or McpServer()
    # Bytes, not text: MCP messages are UTF-8 whatever the locale says, and a
    # text stdin raises on an invalid byte, which would end the loop.
    for raw in sys.stdin.buffer:
        raw = raw.strip()
        if not raw:
            continue
        try:
            response = server.handle_raw(raw.decode("utf-8"))
        except UnicodeDecodeError:
            response = json.dumps(_PARSE_ERROR)
        if response is None:  # a notification gets no reply
            continue
        sys.stdout.write(response + "\n")
        sys.stdout.flush()


def _build_http_server(
    server: McpServer,
    *,
    host: str,
    port: int,
    token: str | None,
    require_auth: bool,
    allowed_origin: str,
) -> Any:
    """Bind the HTTP server without starting it. Split out so tests can pick port 0."""
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    if require_auth and not token:
        raise ValueError(
            "HTTP auth is required but no token was given; set VEDAKSHA_MCP_TOKEN "
            "or pass --insecure-no-auth to disable (only behind a trusted boundary)"
        )

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        # Socket timeout in seconds. Each connection holds a thread, and the
        # body cap bounds memory but not time: without this a client that
        # declares a body and sends it a byte at a time holds its thread for
        # as long as it likes.
        timeout = 30

        def _close_if_body_unread(self) -> None:
            """Close the connection when answering without reading a body.

            A request refused before its body is read leaves that body on the
            socket, where keep-alive would parse it as the next request
            (request smuggling). Closing is the only safe answer, since a
            body that was never read cannot be told from a request.
            """
            if self.headers.get("Content-Length", "0").strip() not in ("", "0") or (
                self.headers.get("Transfer-Encoding") is not None
            ):
                self.close_connection = True

        def _send(
            self,
            code: int,
            body: bytes = b"",
            *,
            ctype: str | None = "application/json",
            headers: tuple[tuple[str, str], ...] = (),
            cors: bool = False,
        ) -> None:
            self.send_response(code)
            if body and ctype:
                self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            if self.close_connection:
                self.send_header("Connection", "close")
            if cors:
                self.send_header("Access-Control-Allow-Origin", allowed_origin)
            for name, value in headers:
                self.send_header(name, value)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)

        def _authorized(self) -> bool:
            if not require_auth:
                return True
            header = self.headers.get("Authorization", "")
            prefix = "Bearer "
            if not header.startswith(prefix):
                return False
            # Constant-time compare to avoid leaking the token via timing, on
            # UTF-8 bytes because compare_digest refuses a non-ASCII str: a
            # header like "Bearer \u00e9" raised TypeError instead of a 401.
            return hmac.compare_digest(
                header[len(prefix):].encode("utf-8"), (token or "").encode("utf-8")
            )

        def _read_body(self) -> bytes:
            """The POST body, framed by chunked transfer coding or ``Content-Length``.

            ``http.server`` decodes neither, and reading only ``Content-Length``
            bytes made a chunked body arrive empty. Chunked bodies are decoded
            because the Rust binary's HTTP library decodes them, and a client
            that streams its request (no length known up front) sends them.
            Either framing is capped at ``MAX_BODY_BYTES``.

            When both framings are sent the transfer coding decides and the
            length is ignored, and the connection is closed after the answer: a
            sender and a front-end that disagree about where a body ends is how
            requests are smuggled (RFC 9112 section 6.1).
            """
            codings = [
                token.strip().lower()
                for value in self.headers.get_all("Transfer-Encoding", [])
                for token in value.split(",")
            ]
            if codings:
                if codings != ["chunked"]:
                    # "A server that receives a request message with a transfer
                    # coding it does not understand SHOULD respond with 501".
                    raise _refusal(501, "unsupported transfer coding")
                if self.headers.get("Content-Length") is not None:
                    self.close_connection = True
                return _read_chunked(self.rfile, MAX_BODY_BYTES)
            lengths = {v.strip() for v in self.headers.get_all("Content-Length", [])}
            if not lengths:
                return b""
            if len(lengths) != 1 or not re.fullmatch(r"[0-9]{1,18}", next(iter(lengths))):
                raise _malformed_body()
            length = int(next(iter(lengths)))
            if length > MAX_BODY_BYTES:
                raise _refusal(413, "request body too large")
            data = self.rfile.read(length)
            if len(data) != length:
                raise _malformed_body()
            return data

        def _handle(self) -> None:
            """Every method comes through here; the order is the contract.

            ``Origin`` first (a present, disallowed origin is ``403`` whatever
            the path or credentials: the DNS-rebinding defence), then the
            path, the CORS preflight, the method (only ``POST`` is served on
            the MCP endpoint), authentication, and last the body. Same order as
            ``route`` in the Rust binary.
            """
            if not origin_allowed(self.headers.get("Origin"), allowed_origin, require_auth):
                self._close_if_body_unread()
                self._send(403, b'{"error":"origin not allowed"}')
                return
            if self.path == "/health":
                self._close_if_body_unread()
                self._send(200, b'{"status":"ok"}')
                return
            if self.path not in ("/mcp", "/"):
                self._close_if_body_unread()
                self._send(404, b"Not Found", ctype="text/plain")
                return
            if self.command == "OPTIONS":
                self._close_if_body_unread()
                self._send(
                    204,
                    cors=True,
                    headers=(
                        ("Access-Control-Allow-Methods", "POST, OPTIONS"),
                        (
                            "Access-Control-Allow-Headers",
                            "Authorization, Content-Type, "
                            "MCP-Protocol-Version, Mcp-Method, Mcp-Name",
                        ),
                    ),
                )
                return
            if self.command != "POST":
                # No stream to open and no session to end; `Allow` is
                # required on a 405.
                self._close_if_body_unread()
                self._send(
                    405, b"Method Not Allowed", ctype="text/plain",
                    headers=(("Allow", "POST, OPTIONS"),),
                )
                return
            if not self._authorized():
                self._close_if_body_unread()
                self._send(401, b'{"error":"unauthorized"}', cors=True)
                return
            try:
                raw = self._read_body().decode("utf-8", "replace")
            except _BodyRefused as refusal:
                # What is left of the body is unread, so the next request on
                # this connection cannot be told from it.
                self.close_connection = True
                self._send(refusal.status, refusal.body.encode(), cors=True)
                return
            status, body = server.handle_http(
                raw,
                protocol_version=self.headers.get("MCP-Protocol-Version"),
                mcp_method=self.headers.get("Mcp-Method"),
                mcp_name=self.headers.get("Mcp-Name"),
            )
            # A notification gets no JSON-RPC reply; the MCP HTTP transport
            # answers it with 202 Accepted and an empty body.
            self._send(status, (body or "").encode(), cors=True)

        do_GET = do_POST = do_OPTIONS = do_DELETE = do_PUT = do_PATCH = do_HEAD = _handle

        def log_message(self, format: str, *args: Any) -> None:  # silence default logging
            pass

    return ThreadingHTTPServer((host, port), Handler)


def serve_http(
    server: McpServer | None = None,
    *,
    host: str = "127.0.0.1",
    port: int = 3100,
    token: str | None = None,
    require_auth: bool = True,
    allowed_origin: str = "*",
) -> None:
    """Serve MCP over HTTP (JSON-RPC 2.0 on POST ``/mcp`` or ``/``).

    Auth is on by default: requests must carry ``Authorization: Bearer <token>``.
    Set ``require_auth=False`` only behind a trusted network boundary.

    A request whose ``Origin`` header does not match ``allowed_origin`` is
    refused with ``403`` (``*``, the default, allows every origin; a request
    with no ``Origin`` is never refused for it). ``GET`` and ``DELETE`` on the
    MCP endpoint answer ``405``; ``/health`` stays open.
    """
    httpd = _build_http_server(
        server or McpServer(),
        host=host,
        port=port,
        token=token,
        require_auth=require_auth,
        allowed_origin=allowed_origin,
    )
    auth_state = "auth required" if require_auth else "AUTH DISABLED"
    print(f"vedaksha-mcp HTTP on http://{host}:{port}  ({auth_state})", file=sys.stderr)
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        httpd.shutdown()
