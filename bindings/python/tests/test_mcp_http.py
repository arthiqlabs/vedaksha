# SPDX-License-Identifier: BUSL-1.1
"""HTTP layer of the Python MCP server: Origin, routing, header rules, status codes.

These tests restate the rules that ``crates/vedaksha-mcp/src/main.rs`` and
``server.rs`` test on the Rust side, so the two surfaces answer alike. They use
a canned engine instead of the wasm blob: what is under test is this module's
own logic, and a test that needs no blob runs everywhere. The tests that send
real requests to the engine are in ``test_mcp.py``.
"""
from __future__ import annotations

import contextlib
import http.client
import json
import socket
import threading
from collections.abc import Iterator
from typing import Any

import pytest

from vedaksha.mcp.server import (
    LEGACY_VERSIONS,
    MAX_BODY_BYTES,
    MODERN_VERSIONS,
    SUPPORTED_VERSIONS,
    McpServer,
    _build_http_server,
    _header_rejection,
    _status_for,
    decode_header_value,
    origin_allowed,
)

MODERN = "2026-07-28"
META = {
    "io.modelcontextprotocol/protocolVersion": MODERN,
    "io.modelcontextprotocol/clientCapabilities": {},
}
LIST = {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}
MODERN_LIST = {"jsonrpc": "2.0", "id": 7, "method": "tools/list", "params": {"_meta": META}}
MODERN_CALL = {
    "jsonrpc": "2.0", "id": 8, "method": "tools/call",
    "params": {"name": "compute_natal_chart", "arguments": {}, "_meta": META},
}
MODERN_HEADERS = {"MCP-Protocol-Version": MODERN, "Mcp-Method": "tools/list"}


class CannedEngine:
    """Stands in for the wasm engine: records calls, answers a fixed response."""

    def __init__(self, response: dict[str, Any] | None = None) -> None:
        self.response = response or {"jsonrpc": "2.0", "id": 1, "result": {"tools": []}}
        self.calls: list[dict[str, Any]] = []

    def call_json(self, request: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(request)
        return self.response


@contextlib.contextmanager
def running(
    engine: CannedEngine | None = None,
    *,
    token: str | None = "sekret",
    allowed_origin: str = "*",
    require_auth: bool | None = None,
) -> Iterator[tuple[int, CannedEngine]]:
    engine = engine or CannedEngine()
    httpd = _build_http_server(
        McpServer(engine=engine),  # type: ignore[arg-type]
        host="127.0.0.1",
        port=0,
        token=token,
        require_auth=token is not None if require_auth is None else require_auth,
        allowed_origin=allowed_origin,
    )
    # A short poll interval: `shutdown()` waits one, and the default is 0.5 s.
    thread = threading.Thread(
        target=httpd.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True
    )
    thread.start()
    try:
        yield httpd.server_address[1], engine
    finally:
        httpd.shutdown()
        httpd.server_close()


def send(
    port: int,
    method: str,
    path: str = "/mcp",
    *,
    headers: dict[str, str] | None = None,
    body: Any = None,
) -> tuple[int, dict[str, str], bytes]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        payload = None if body is None else json.dumps(body)
        conn.request(method, path, body=payload, headers=headers or {})
        resp = conn.getresponse()
        data = resp.read()
        return resp.status, {k.lower(): v for k, v in resp.getheaders()}, data
    finally:
        conn.close()


AUTH = {"Authorization": "Bearer sekret"}


# -- Origin ----------------------------------------------------------------


def test_a_disallowed_origin_is_403_on_every_path_and_method() -> None:
    with running(allowed_origin="https://app.example") as (port, engine):
        evil = {"Origin": "https://evil.example"}
        for method, path in [
            ("POST", "/mcp"), ("POST", "/"), ("GET", "/mcp"), ("OPTIONS", "/mcp"),
            ("GET", "/health"), ("POST", "/nope"),
        ]:
            status, headers, data = send(port, method, path, headers=evil, body=LIST)
            assert status == 403, (method, path)
            assert json.loads(data)["error"] == "origin not allowed"
            # The refusal must not invite the page to read it.
            assert "access-control-allow-origin" not in headers
        assert engine.calls == []


def test_the_origin_check_comes_before_authentication() -> None:
    with running(allowed_origin="https://app.example") as (port, _):
        status, _, _ = send(
            port, "POST", headers={"Origin": "https://evil.example"}, body=LIST
        )
        assert status == 403  # not 401: the answer must not depend on a token


def test_an_absent_or_matching_origin_is_not_refused() -> None:
    with running(allowed_origin="https://app.example") as (port, _):
        assert send(port, "POST", headers=AUTH, body=LIST)[0] == 200
        same = {**AUTH, "Origin": "https://app.example"}
        assert send(port, "POST", headers=same, body=LIST)[0] == 200


def test_the_default_wildcard_admits_every_origin() -> None:
    with running() as (port, _):
        anywhere = {**AUTH, "Origin": "https://anywhere.example"}
        status, headers, _ = send(port, "POST", headers=anywhere, body=LIST)
        assert status == 200
        assert headers["access-control-allow-origin"] == "*"


def test_origin_allowed_matches_the_rust_rule() -> None:
    assert origin_allowed(None, "*")
    assert origin_allowed(None, "https://app.example")
    assert origin_allowed("https://evil.example", "*")
    assert origin_allowed("null", "*")
    for ok in ["http://localhost", "http://localhost:5173", "http://127.0.0.1:3000", "http://[::1]:8080"]:
        assert origin_allowed(ok, "*", auth_required=False), ok
    for bad in ["https://evil.example", "http://localhost.evil.example", "null", "", "localhost"]:
        assert not origin_allowed(bad, "*", auth_required=False), bad
    allowed = "https://app.example"
    assert origin_allowed("https://app.example", allowed)
    assert origin_allowed("HTTPS://App.Example", allowed)
    assert origin_allowed("https://app.example/", allowed)
    bad_origins = [
        "https://evil.example", "http://app.example", "https://app.example:8443", "null", "",
    ]
    for bad in bad_origins:
        assert not origin_allowed(bad, allowed), bad


# -- Routing ---------------------------------------------------------------


def test_the_origin_rule_follows_the_effective_auth_requirement_not_the_token() -> None:
    # `require_auth=False` with a token still in hand (an exported
    # VEDAKSHA_MCP_TOKEN) is an open server: it must refuse a foreign Origin
    # like any other open server, or a page on any site can call it.
    with running(token="sekret", require_auth=False) as (port, engine):
        evil = {"Origin": "https://evil.example"}
        for method, path in [("POST", "/mcp"), ("GET", "/health"), ("OPTIONS", "/mcp")]:
            status, _, _ = send(port, method, path, headers=evil, body=LIST)
            assert status == 403, (method, path)
        assert engine.calls == []
        # Loopback pages and clients that send no Origin still get in.
        for origin in ("http://localhost:3000", "http://127.0.0.1:8080"):
            status, _, _ = send(port, "GET", "/health", headers={"Origin": origin})
            assert status == 200, origin
        status, _, _ = send(port, "POST", "/mcp", body=LIST)
        assert status == 200


def test_an_empty_token_is_not_a_token() -> None:
    # '' is not None, which is how `token is not None` once read an empty
    # exported variable as "auth is on".
    with pytest.raises(ValueError):
        with running(token="", require_auth=True):
            pass
    with running(token="", require_auth=False) as (port, _):
        status, _, _ = send(port, "GET", "/health", headers={"Origin": "https://evil.example"})
        assert status == 403


class _Recorder:
    """Stands in for `serve_http` and keeps the arguments `main` passed it."""

    def __init__(self) -> None:
        self.kwargs: dict[str, Any] | None = None

    def __call__(self, server: Any, **kwargs: Any) -> None:
        self.kwargs = kwargs


def _run_main(
    monkeypatch: pytest.MonkeyPatch, argv: list[str], env_token: str | None
) -> tuple[int, dict[str, Any] | None]:
    from vedaksha.mcp import __main__ as entry

    recorder = _Recorder()
    monkeypatch.setattr(entry, "McpServer", lambda: McpServer(engine=CannedEngine()))
    monkeypatch.setattr(entry, "serve_http", recorder)
    if env_token is None:
        monkeypatch.delenv("VEDAKSHA_MCP_TOKEN", raising=False)
    else:
        monkeypatch.setenv("VEDAKSHA_MCP_TOKEN", env_token)
    monkeypatch.delenv("VEDAKSHA_MCP_CORS_ORIGIN", raising=False)
    return entry.main(argv), recorder.kwargs


@pytest.mark.parametrize("exported", ["sekret", ""])
def test_insecure_no_auth_ignores_an_exported_token(
    monkeypatch: pytest.MonkeyPatch, exported: str
) -> None:
    code, kwargs = _run_main(monkeypatch, ["--http", "--insecure-no-auth"], exported)
    assert code == 0 and kwargs is not None
    assert kwargs["require_auth"] is False
    assert kwargs["token"] is None
    # End to end: the arguments `main` chose, on a real listener.
    httpd = _build_http_server(
        McpServer(engine=CannedEngine()),  # type: ignore[arg-type]
        host="127.0.0.1",
        port=0,
        token=kwargs["token"],
        require_auth=kwargs["require_auth"],
        allowed_origin=kwargs["allowed_origin"],
    )
    thread = threading.Thread(
        target=httpd.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True
    )
    thread.start()
    try:
        port = httpd.server_address[1]
        evil = {"Origin": "https://evil.example"}
        status, _, _ = send(port, "POST", "/mcp", headers=evil, body=LIST)
        assert status == 403
        status, _, _ = send(port, "POST", "/mcp", body=LIST)
        assert status == 200
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)


def test_an_empty_exported_token_without_the_opt_out_is_refused(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    code, kwargs = _run_main(monkeypatch, ["--http"], "")
    assert code == 2 and kwargs is None


def test_a_set_token_with_auth_on_is_passed_through(monkeypatch: pytest.MonkeyPatch) -> None:
    code, kwargs = _run_main(monkeypatch, ["--http"], "sekret")
    assert code == 0 and kwargs is not None
    assert kwargs["require_auth"] is True and kwargs["token"] == "sekret"


def test_get_and_delete_on_the_mcp_endpoint_are_405_with_allow() -> None:
    with running() as (port, _):
        for method in ["GET", "DELETE", "PUT", "PATCH", "HEAD"]:
            for path in ["/mcp", "/"]:
                status, headers, data = send(port, method, path)
                assert status == 405, (method, path)
                assert headers["allow"] == "POST, OPTIONS"
                if method == "HEAD":
                    assert data == b""


def test_health_stays_open_and_unknown_paths_are_404() -> None:
    with running() as (port, _):  # auth is on and no token is presented
        status, _, data = send(port, "GET", "/health")
        assert status == 200
        assert json.loads(data) == {"status": "ok"}
        assert send(port, "GET", "/nope")[0] == 404
        assert send(port, "POST", "/nope", headers=AUTH, body=LIST)[0] == 404


def test_the_preflight_allows_the_modern_request_headers() -> None:
    with running(allowed_origin="https://app.example") as (port, _):
        status, headers, _ = send(
            port, "OPTIONS", headers={"Origin": "https://app.example"}
        )
        assert status == 204
        assert headers["access-control-allow-origin"] == "https://app.example"
        allowed = headers["access-control-allow-headers"]
        for name in ["Authorization", "MCP-Protocol-Version", "Mcp-Method", "Mcp-Name"]:
            assert name in allowed, allowed


def test_a_post_without_the_token_is_401_and_never_reaches_the_engine() -> None:
    with running() as (port, engine):
        assert send(port, "POST", body=LIST)[0] == 401
        assert engine.calls == []
        assert send(port, "POST", headers=AUTH, body=LIST)[0] == 200
        assert len(engine.calls) == 1
        # A non-ASCII token is a 401, not a dropped connection: http.client
        # sends it as latin-1, and compare_digest refuses a non-ASCII str.
        assert send(port, "POST", headers={"Authorization": "Bearer \u00e9"}, body=LIST)[0] == 401
        assert len(engine.calls) == 1


# -- Body framing ------------------------------------------------------------
#
# `http.server` decodes no transfer coding. Reading only `Content-Length` bytes
# made a chunked POST arrive empty, so the engine answered a parse error to a
# well-formed request. Chunked bodies are decoded (the Rust binary's HTTP
# library decodes them too) and both framings are capped.

BODY = json.dumps(LIST).encode()


def _chunks(data: bytes, sizes: list[int]) -> bytes:
    """``data`` in chunks of the given sizes (the last repeats), then the last chunk."""
    out, i, n = b"", 0, 0
    while i < len(data):
        size = sizes[min(n, len(sizes) - 1)]
        out += b"%x\r\n" % len(data[i:i + size]) + data[i:i + size] + b"\r\n"
        i, n = i + size, n + 1
    return out + b"0\r\n\r\n"


def raw_post(
    port: int,
    headers: list[str],
    body: bytes = b"",
    *,
    half_close: bool = False,
    auth: bool = True,
) -> tuple[int, dict[str, str], bytes, bool]:
    """Send hand-framed bytes; return status, headers, body and whether the server hung up."""
    head = "POST /mcp HTTP/1.1\r\nHost: localhost\r\n"
    if auth:
        head += "Authorization: Bearer sekret\r\n"
    head += "".join(f"{h}\r\n" for h in headers) + "\r\n"
    with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
        sock.sendall(head.encode() + body)
        if half_close:
            sock.shutdown(socket.SHUT_WR)
        response = http.client.HTTPResponse(sock, method="POST")
        response.begin()
        data = response.read()
        # A server that keeps the connection stays silent; one that closes it
        # sends EOF at once.
        sock.settimeout(0.5)
        try:
            hung_up = sock.recv(1) == b""
        except TimeoutError:
            hung_up = False
        return response.status, {k.lower(): v for k, v in response.getheaders()}, data, hung_up


def test_a_chunked_body_is_decoded_and_the_connection_stays_usable() -> None:
    with running() as (port, engine):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            for pieces in ([BODY], [BODY[:7], BODY[7:30], BODY[30:]], [BODY[:1], BODY[1:]]):
                conn.request(
                    "POST", "/mcp", body=iter(pieces), headers=AUTH, encode_chunked=True
                )
                resp = conn.getresponse()
                assert resp.status == 200
                assert json.loads(resp.read())["result"] == {"tools": []}
        finally:
            conn.close()
        # Each request arrived whole, on one connection.
        assert engine.calls == [LIST, LIST, LIST]


def test_chunk_extensions_and_trailers_are_ignored() -> None:
    head, tail = BODY[:10], BODY[10:]
    framed = (
        b"%X;name=value\r\n" % len(head) + head + b"\r\n"
        + b"%x \t;x\r\n" % len(tail) + tail + b"\r\n"
        + b"0\r\nX-Checksum: abc\r\nX-Other: 1\r\n\r\n"
    )
    with running() as (port, engine):
        status, _, data, _ = raw_post(port, ["Transfer-Encoding: chunked"], framed)
        assert status == 200, data
        assert engine.calls == [LIST]


def test_an_empty_chunked_body_is_an_empty_body() -> None:
    with running() as (port, engine):
        status, _, data, _ = raw_post(port, ["Transfer-Encoding: chunked"], b"0\r\n\r\n")
        assert status == 400
        assert json.loads(data)["error"]["code"] == -32700
        assert engine.calls == []


@pytest.mark.parametrize(
    "framed",
    [
        b"zz\r\n{}\r\n0\r\n\r\n",                       # not hexadecimal
        b"+2\r\n{}\r\n0\r\n\r\n",                       # a sign is not a digit
        b" 2\r\n{}\r\n0\r\n\r\n",                       # leading space
        b"\r\n{}\r\n0\r\n\r\n",                         # no size
        b"2\n{}\r\n0\r\n\r\n",                           # bare LF after the size
        b"2\r\n{}0\r\n\r\n",                              # no CRLF after the data
        b"2\r\n{}\n0\r\n\r\n",                           # bare LF after the data
        b"2\r\n{",                                         # the data is cut short
        b"2\r\n{}\r\n",                                    # no last chunk
        b"2\r\n{}\r\n0\r\nX: 1\r\n",                     # the trailer is cut short
        b"2\r\n{}\r\n0\r\n" + b"X: 1\r\n" * 70 + b"\r\n",  # too many trailer lines
        b"2;" + b"x" * 5000 + b"\r\n{}\r\n0\r\n\r\n",     # an overlong size line
        b"000000000\r\n\r\n",                              # nine size digits
    ],
)
def test_a_malformed_chunked_body_is_400_and_closes_the_connection(framed: bytes) -> None:
    with running() as (port, engine):
        status, headers, data, hung_up = raw_post(
            port, ["Transfer-Encoding: chunked"], framed, half_close=True
        )
        assert status == 400
        assert json.loads(data)["error"]["code"] == -32700
        assert headers["connection"] == "close"
        assert hung_up
        assert engine.calls == []


def test_a_body_exactly_at_the_cap_is_served_with_either_framing() -> None:
    padded = b" " * (MAX_BODY_BYTES - len(BODY)) + BODY  # leading whitespace is valid JSON
    assert len(padded) == MAX_BODY_BYTES
    with running() as (port, engine):
        status, _, _, _ = raw_post(port, [f"Content-Length: {len(padded)}"], padded)
        assert status == 200
        status, _, _, _ = raw_post(port, ["Transfer-Encoding: chunked"], _chunks(padded, [1 << 16]))
        assert status == 200
        assert engine.calls == [LIST, LIST]


def test_a_body_over_the_cap_is_413_and_closes_the_connection() -> None:
    over = MAX_BODY_BYTES + 1
    cases = [
        # Content-Length: refused on the header, the body is never sent.
        (["Content-Length: %d" % over], b""),
        # One chunk that declares more than the cap.
        (["Transfer-Encoding: chunked"], b"%x\r\n" % over),
        # Two chunks that together pass it; the second is refused on its size
        # line, before its data is read.
        (["Transfer-Encoding: chunked"], b"1\r\n{\r\n" + b"%x\r\n" % MAX_BODY_BYTES),
    ]
    with running() as (port, engine):
        for headers, body in cases:
            status, response_headers, data, hung_up = raw_post(port, headers, body)
            assert status == 413, headers
            assert json.loads(data) == {"error": "request body too large"}
            assert response_headers["connection"] == "close"
            assert hung_up
        assert engine.calls == []


def test_transfer_encoding_decides_when_content_length_is_also_sent() -> None:
    # A wrong length that, honoured, would cut the message short.
    with running() as (port, engine):
        status, headers, data, hung_up = raw_post(
            port, ["Content-Length: 3", "Transfer-Encoding: chunked"], _chunks(BODY, [20])
        )
        assert status == 200, data
        assert engine.calls == [LIST]
        # Two framings that disagree: do not keep the connection, whoever is
        # right (RFC 9112 section 6.1).
        assert headers["connection"] == "close"
        assert hung_up


@pytest.mark.parametrize(
    "coding", ["gzip", "gzip, chunked", "chunked, gzip", "chunked, chunked", "identity"]
)
def test_an_unsupported_transfer_coding_is_501_and_closes_the_connection(coding: str) -> None:
    with running() as (port, engine):
        status, headers, data, hung_up = raw_post(
            port, [f"Transfer-Encoding: {coding}"], _chunks(BODY, [20])
        )
        assert status == 501
        assert json.loads(data) == {"error": "unsupported transfer coding"}
        assert headers["connection"] == "close"
        assert hung_up
        assert engine.calls == []


@pytest.mark.parametrize("length", ["abc", "-1", "+5", "1_0", "5, 5", "0x10", "", "9" * 19])
def test_a_malformed_content_length_is_400(length: str) -> None:
    with running() as (port, engine):
        status, headers, data, hung_up = raw_post(port, [f"Content-Length: {length}"], BODY)
        assert status == 400, length
        assert json.loads(data)["error"]["code"] == -32700
        assert headers["connection"] == "close"
        assert hung_up
        assert engine.calls == []


def test_content_length_headers_that_disagree_are_400_and_a_repeat_is_not() -> None:
    with running() as (port, engine):
        status, *_ = raw_post(port, ["Content-Length: 5", "Content-Length: 7"], BODY)
        assert status == 400
        assert engine.calls == []
        both = [f"Content-Length: {len(BODY)}", f"Content-Length: {len(BODY)}"]
        status, *_ = raw_post(port, both, BODY)
        assert status == 200
        assert engine.calls == [LIST]


def test_a_body_shorter_than_its_content_length_is_400() -> None:
    with running() as (port, engine):
        status, _, _, _ = raw_post(
            port, [f"Content-Length: {len(BODY) + 10}"], BODY, half_close=True
        )
        assert status == 400
        assert engine.calls == []


def test_an_unauthenticated_chunked_post_is_401_before_its_body_is_read() -> None:
    with running() as (port, engine):
        status, _, _, _ = raw_post(
            port, ["Transfer-Encoding: chunked"], _chunks(BODY, [20]), auth=False
        )
        assert status == 401
        assert engine.calls == []


@pytest.mark.parametrize("auth", [False, True])
def test_a_refusal_before_the_body_is_read_closes_the_connection(auth: bool) -> None:
    """A body left unread must not be parsed as the next request (smuggling).

    The body is itself a complete request. Kept alive, the server answered
    the refusal and then that smuggled request on the same socket.
    """
    smuggled = b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n"
    with running() as (port, engine):
        if auth:
            # Authenticated but on an unknown path: 404 before the body.
            head = (
                "POST /nope HTTP/1.1\r\nHost: localhost\r\n"
                "Authorization: Bearer sekret\r\n"
                f"Content-Length: {len(smuggled)}\r\n\r\n"
            )
            with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
                sock.sendall(head.encode() + smuggled)
                response = http.client.HTTPResponse(sock, method="POST")
                response.begin()
                response.read()
                status, connection = response.status, response.getheader("Connection")
                sock.settimeout(1.0)
                rest = sock.recv(4096)
            assert status == 404
        else:
            status, headers, _, hung_up = raw_post(
                port, [f"Content-Length: {len(smuggled)}"], smuggled, auth=False
            )
            assert status == 401
            assert hung_up
            connection, rest = headers.get("connection"), b""
        assert connection == "close"
        assert b"HTTP/1.1 200" not in rest, rest
        assert engine.calls == []


# -- Notifications and header rules ----------------------------------------


def test_a_notification_is_202_with_no_body_and_needs_no_header() -> None:
    with running() as (port, engine):
        status, _, data = send(
            port, "POST", headers=AUTH,
            body={"jsonrpc": "2.0", "method": "notifications/initialized"},
        )
        assert (status, data) == (202, b"")
        assert engine.calls == []


def test_a_modern_request_without_its_headers_is_400_header_mismatch() -> None:
    with running() as (port, engine):
        status, headers, data = send(port, "POST", headers=AUTH, body=MODERN_LIST)
        assert status == 400
        body = json.loads(data)
        assert body["error"]["code"] == -32020
        assert body["id"] == 7
        assert headers["access-control-allow-origin"] == "*"
        assert engine.calls == []  # refused before it reached the engine


def test_a_fully_headered_modern_request_reaches_the_engine() -> None:
    with running() as (port, engine):
        status, _, _ = send(
            port, "POST", headers={**AUTH, **MODERN_HEADERS}, body=MODERN_LIST
        )
        assert status == 200
        assert len(engine.calls) == 1


@pytest.mark.parametrize(
    "headers",
    [
        {"Mcp-Method": "tools/list"},                                      # no version
        {"MCP-Protocol-Version": "2025-11-25", "Mcp-Method": "tools/list"},  # disagrees
        {"MCP-Protocol-Version": MODERN},                                  # no method
        {"MCP-Protocol-Version": MODERN, "Mcp-Method": "tools/call"},      # method disagrees
    ],
)
def test_a_modern_request_with_a_missing_or_wrong_header_is_400(headers: dict[str, str]) -> None:
    with running() as (port, _):
        status, _, data = send(port, "POST", headers={**AUTH, **headers}, body=MODERN_LIST)
        assert status == 400
        assert json.loads(data)["error"]["code"] == -32020


def test_a_modern_tool_call_needs_a_matching_mcp_name() -> None:
    base = {**AUTH, "MCP-Protocol-Version": MODERN, "Mcp-Method": "tools/call"}
    encoded = "=?base64?Y29tcHV0ZV9uYXRhbF9jaGFydA==?="  # compute_natal_chart
    other = "=?base64?Y29tcHV0ZV9kYXNoYQ==?="  # compute_dasha
    cases = [
        ({"Mcp-Name": "compute_natal_chart"}, 200),
        ({}, 400),
        ({"Mcp-Name": "compute_dasha"}, 400),
        ({"Mcp-Name": encoded}, 200),
        ({"Mcp-Name": other}, 400),
        ({"Mcp-Name": "=?base64?***?="}, 400),
    ]
    with running() as (port, _):
        for extra, expected in cases:
            status, _, _ = send(port, "POST", headers={**base, **extra}, body=MODERN_CALL)
            assert status == expected, extra


def test_a_legacy_request_needs_no_header() -> None:
    # The client that POSTs initialize and then tools/call and has never heard
    # of Mcp-Method must keep working.
    with running() as (port, engine):
        for body in [
            {
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18"},
            },
            {
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "x", "arguments": {}},
            },
            LIST,
        ]:
            assert send(port, "POST", headers=AUTH, body=body)[0] == 200
        assert len(engine.calls) == 3


def test_initialize_is_legacy_over_http_even_when_it_carries_modern_meta() -> None:
    # The engine and stdio treat it so; the header rules must agree, or the
    # same message is served on one transport and refused on the other.
    body = {"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "_meta": META}}
    with running() as (port, engine):
        assert send(port, "POST", headers=AUTH, body=body)[0] == 200
        assert len(engine.calls) == 1


def test_a_legacy_request_ignores_the_modern_only_headers() -> None:
    headers = {
        **AUTH, "MCP-Protocol-Version": "2025-11-25", "Mcp-Method": "other/thing", "Mcp-Name": "x",
    }
    with running() as (port, _):
        assert send(port, "POST", headers=headers, body=LIST)[0] == 200


def test_a_legacy_request_naming_an_unsupported_version_in_the_header_is_400() -> None:
    with running() as (port, _):
        for sent in ["1900-01-01", "2025-03-26", "garbage"]:
            headers = {**AUTH, "MCP-Protocol-Version": sent}
            status, _, data = send(port, "POST", headers=headers, body=LIST)
            assert status == 400, sent
            error = json.loads(data)["error"]
            assert error["code"] == -32022
            assert error["data"]["requested"] == sent
            assert error["data"]["supported"] == list(SUPPORTED_VERSIONS)


def test_a_header_that_says_modern_over_a_body_with_no_meta_is_400() -> None:
    with running() as (port, _):
        headers = {**AUTH, "MCP-Protocol-Version": MODERN}
        status, _, data = send(port, "POST", headers=headers, body=LIST)
        assert status == 400
        assert json.loads(data)["error"]["code"] == -32020


def test_an_unparseable_body_is_400_with_a_parse_error_and_never_reaches_the_engine() -> None:
    # "If the server cannot accept [the input], it MUST return an HTTP error
    # status code (e.g., 400 Bad Request)": a 200 would say it was accepted.
    engine = CannedEngine()
    server = McpServer(engine=engine)  # type: ignore[arg-type]
    for raw in ["this is not json", "", "   ", "[", '{"jsonrpc":']:
        status, body = server.handle_http(raw)
        assert status == 400, raw
        assert body is not None
        assert json.loads(body) == {
            "jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Parse error"}
        }
    assert engine.calls == []
    with running() as (port, _):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            conn.request("POST", "/mcp", body=b"not json", headers=AUTH)
            resp = conn.getresponse()
            assert resp.status == 400
            assert json.loads(resp.read())["error"]["code"] == -32700
        finally:
            conn.close()


# -- A legacy revision named in `_meta` --------------------------------------
#
# The unsupported-version error offers every served revision, so a client may
# retry the same request form with a legacy one. It is served as that revision
# serves it; the mirror of `a_legacy_version_in_meta_*` in server.rs.


def _naming(version: str, method: str = "tools/list", **params: Any) -> dict[str, Any]:
    # No `clientCapabilities`: that field is the modern revision's.
    meta = {"io.modelcontextprotocol/protocolVersion": version}
    return {"jsonrpc": "2.0", "id": 3, "method": method, "params": {**params, "_meta": meta}}


@pytest.mark.parametrize("version", LEGACY_VERSIONS)
def test_a_legacy_version_in_meta_needs_no_modern_header(version: str) -> None:
    request = _naming(version)
    assert _header_rejection(request, None, None, None) is None
    assert _header_rejection(request, version, None, None) is None
    # Headers a modern client would add are not required and not judged.
    assert _header_rejection(request, version, "other/thing", "x") is None


@pytest.mark.parametrize("version", LEGACY_VERSIONS)
def test_a_header_that_disagrees_with_a_legacy_version_in_meta_is_header_mismatch(
    version: str,
) -> None:
    other = next(v for v in SUPPORTED_VERSIONS if v != version)
    for sent in (other, "1900-01-01"):
        body = _header_rejection(_naming(version), sent, "tools/list", None)
        assert body is not None, sent
        error = json.loads(body)["error"]
        assert error["code"] == -32020, sent
        assert json.loads(body)["id"] == 3


@pytest.mark.parametrize("version", LEGACY_VERSIONS)
def test_a_legacy_version_in_meta_is_never_a_4xx_for_the_modern_rules(version: str) -> None:
    for code in (-32601, -32602, -32022):
        assert _status_for(_naming(version), _error(code)) == 200, code
    with running() as (port, engine):
        status, _, _ = send(port, "POST", headers=AUTH, body=_naming(version))
        assert status == 200
        assert len(engine.calls) == 1
        # A header that disagrees is refused before the engine sees it.
        wrong = {**AUTH, "MCP-Protocol-Version": MODERN, "Mcp-Method": "tools/list"}
        status, _, data = send(port, "POST", headers=wrong, body=_naming(version))
        assert status == 400
        assert json.loads(data)["error"]["code"] == -32020
        assert len(engine.calls) == 1


# -- Status mapping --------------------------------------------------------


def _modern(method: str, meta: dict[str, Any] | None = None, **params: Any) -> dict[str, Any]:
    return {
        "jsonrpc": "2.0", "id": 1, "method": method,
        "params": {**params, "_meta": META if meta is None else meta},
    }


def _error(code: int) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": 1, "error": {"code": code, "message": "x"}}


@pytest.mark.parametrize(
    ("request_", "response", "status"),
    [
        # Era-validation failures in a modern request.
        (_modern("tools/list"), _error(-32022), 400),
        (_modern("tools/list"), _error(-32601), 404),
        (_modern("ping"), _error(-32601), 404),
        (
            _modern("tools/list", {"io.modelcontextprotocol/protocolVersion": MODERN}),
            _error(-32602),
            400,
        ),
        (
            _modern("tools/list", {"io.modelcontextprotocol/protocolVersion": 7}),
            _error(-32602),
            400,
        ),
        # A tool's own error stays 200, so a dual-era client probing with a
        # call does not read a 4xx as a legacy server.
        (_modern("tools/call", name="x", arguments={}), _error(-32602), 200),
        # Success, and anything without the modern marker, is 200.
        (_modern("tools/list"), {"jsonrpc": "2.0", "id": 1, "result": {}}, 200),
        ({"jsonrpc": "2.0", "id": 1, "method": "no/such"}, _error(-32601), 200),
        ({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}, _error(-32602), 200),
        # `initialize` is legacy whatever else the request carries.
        (_modern("initialize"), _error(-32601), 200),
    ],
)
def test_status_follows_the_era_rules(
    request_: dict[str, Any], response: dict[str, Any], status: int
) -> None:
    assert _status_for(request_, response) == status


def test_a_parse_error_from_the_engine_is_400_whatever_the_request_looked_like() -> None:
    # Valid JSON that is not a JSON-RPC message reaches the engine, which
    # refuses it; the status follows the refusal.
    parse_error = _error(-32700)
    for request in ([], "x", 42, None, {}, {"jsonrpc": "2.0", "id": 1}):
        assert _status_for(request, parse_error) == 400, request
    assert _status_for(_modern("tools/list"), {"jsonrpc": "2.0", "id": 1, "result": {}}) == 200


def test_the_status_reaches_the_client_through_handle_http() -> None:
    engine = CannedEngine(_error(-32022))
    server = McpServer(engine=engine)  # type: ignore[arg-type]
    headers = {"protocol_version": MODERN, "mcp_method": "tools/list"}
    status, body = server.handle_http(json.dumps(MODERN_LIST), **headers)
    assert status == 400
    assert body is not None and json.loads(body)["error"]["code"] == -32022


# -- Helpers ---------------------------------------------------------------


def test_the_version_lists_have_the_documented_order() -> None:
    assert SUPPORTED_VERSIONS == ("2026-07-28", "2025-11-25", "2025-06-18", "2024-11-05")
    assert MODERN_VERSIONS + LEGACY_VERSIONS == SUPPORTED_VERSIONS
    assert list(SUPPORTED_VERSIONS) == sorted(SUPPORTED_VERSIONS, reverse=True)


def test_header_values_in_the_sentinel_are_decoded() -> None:
    # The examples from the specification's Value Encoding table.
    assert decode_header_value("compute_dasha") == "compute_dasha"
    assert decode_header_value("") == ""
    assert decode_header_value("=?base64?abc") == "=?base64?abc"
    assert decode_header_value("=?base64?SGVsbG8sIOS4lueVjA==?=") == "Hello, 世界"
    assert decode_header_value("=?base64?IHBhZGRlZCA=?=") == " padded "
    assert decode_header_value("=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?=") == "=?base64?literal?="
    assert decode_header_value("=?base64?IHBhZGRlZCA?=") == " padded "
    assert decode_header_value("=?base64?***?=") is None
    assert decode_header_value("=?base64?/w==?=") is None


# The same table as `PAYLOADS` in crates/vedaksha-mcp/src/protocol.rs. The two must
# keep agreeing: a name one transport accepts and the other refuses is served by
# one and rejected by the other.
BASE64_PAYLOADS: list[tuple[str, str | None]] = [
    ("", ""),
    ("QQ", "A"),
    ("QQ=", "A"),
    ("QQ==", "A"),
    ("QUI", "AB"),
    ("QUI=", "AB"),
    ("QUJD", "ABC"),
    ("Zm9vYg", "foob"),
    ("Zm9vYg=", "foob"),
    ("Zm9vYg==", "foob"),
    ("Zm9vYmE", "fooba"),
    ("Zm9vYmE=", "fooba"),
    ("5LiW55WM", "世界"),
    ("SGVsbG8sIOS4lueVjA==", "Hello, 世界"),
    ("SGVsbG8sIOS4lueVjA", "Hello, 世界"),
    # Non-zero bits left over in the final group are dropped.
    ("QR==", "A"),
    # A final group of one character is no Base64 at all.
    ("A", None),
    ("AAAAA", None),
    ("AAAAAAAAA", None),
    # More padding than completes the final group.
    ("QUI==", None),
    ("QUJD=", None),
    ("QUJD====", None),
    ("Zm9vYg===", None),
    ("Zm9vYmE==", None),
    ("Zm9v=", None),
    ("QQ===", None),
    ("=", None),
    ("==", None),
    ("====", None),
    # Padding before the end.
    ("QQ==QQ==", None),
    ("QQ==QQ", None),
    ("=QQ", None),
    ("Zg=A", None),
    # Outside the alphabet.
    ("Zm 9v", None),
    ("Zm9v\n", None),
    ("Zm9v-_", None),
    ("QQ==\u00e9", None),
    ("\u00e9QQ=", None),
    # Valid Base64 of bytes that are not UTF-8.
    ("/w==", None),
    ("gA==", None),
]


@pytest.mark.parametrize(("payload", "expected"), BASE64_PAYLOADS)
def test_base64_payloads_decode_as_the_rust_transport_decodes_them(
    payload: str, expected: str | None
) -> None:
    assert decode_header_value(f"=?base64?{payload}?=") == expected


def test_the_base64_table_is_not_vacuous() -> None:
    assert sum(1 for _, e in BASE64_PAYLOADS if e is None) >= 20
    assert sum(1 for _, e in BASE64_PAYLOADS if e is not None) >= 14
    assert len(BASE64_PAYLOADS) == 40  # as many rows as the Rust table


def test_a_mcp_name_with_a_one_character_final_group_is_refused() -> None:
    request = {
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "", "arguments": {}, "_meta": META},
    }
    body = _header_rejection(request, MODERN, "tools/call", "=?base64?A?=")
    assert body is not None and json.loads(body)["error"]["code"] == -32020


def test_an_unsupported_modern_version_is_answered_before_its_headers() -> None:
    meta = {**META, "io.modelcontextprotocol/protocolVersion": "2099-01-01"}
    request = {"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": meta}}
    body = _header_rejection(request, "2099-01-01", None, None)
    assert body is not None
    error = json.loads(body)["error"]
    assert error["code"] == -32022
    assert error["data"]["requested"] == "2099-01-01"
