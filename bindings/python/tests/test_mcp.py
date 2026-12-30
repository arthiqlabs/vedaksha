# SPDX-License-Identifier: BUSL-1.1
"""MCP transport tests: stdio dispatch, HTTP auth."""
from __future__ import annotations

import io
import json
import sys
import threading
import urllib.error
import urllib.request

import pytest

from vedaksha import Vedaksha
from vedaksha.mcp.server import McpServer, _build_http_server, serve_http, serve_stdio


@pytest.fixture(scope="module")
def server() -> McpServer:
    return McpServer()


def test_handle_raw_tools_list_matches_the_library_catalog(server: McpServer) -> None:
    # The invariant, not a count: the raw JSON-RPC surface must offer exactly
    # the set `Vedaksha.list_tools()` offers. A count cannot see a surface that
    # silently drops one tool while gaining another; a set equality can, and it
    # never needs editing when the engine gains a tool.
    resp = json.loads(server.handle_raw(
        '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
    ))
    names = {t["name"] for t in resp["result"]["tools"]}
    assert names, "the engine returned an empty tool catalog"
    assert names == {t["name"] for t in Vedaksha().list_tools()}


def test_handle_raw_bad_json_is_parse_error(server: McpServer) -> None:
    resp = json.loads(server.handle_raw("not json"))
    assert resp["error"]["code"] == -32700


def test_hostile_json_is_a_parse_error_not_an_exception(server: McpServer) -> None:
    # A 5000-digit integer raises plain ValueError (Python's int digit
    # limit) and deep nesting raises RecursionError; neither is a
    # JSONDecodeError, and either used to escape handle_raw and handle_http.
    for raw in ['{"a":' + "1" * 5000 + "}", "[" * 100000 + "]" * 100000]:
        assert json.loads(server.handle_raw(raw))["error"]["code"] == -32700
        status, body = server.handle_http(raw)
        assert status == 400
        assert json.loads(body)["error"]["code"] == -32700


def test_header_rejection_too_deep_to_encode_is_a_parse_error(server: McpServer) -> None:
    # A header rejection echoes the request's id and tool name, so nesting the
    # parser accepted can overflow while the rejection is built. Nested lists
    # built here skip the parser, so every platform reaches that code.
    deep: list[object] = []
    for _ in range(200_000):
        deep = [deep]
    request = {"jsonrpc": "2.0", "id": deep, "method": "tools/list"}
    with pytest.MonkeyPatch.context() as patch:
        real = json.loads
        patch.setattr("vedaksha.mcp.server.json.loads", lambda _raw: request)
        status, body = server.handle_http("{}", protocol_version="2026-07-28")
        patch.setattr("vedaksha.mcp.server.json.loads", real)
    assert status == 400 and body is not None
    assert json.loads(body)["error"]["code"] == -32700


def test_an_invalid_byte_does_not_end_the_stdio_loop(
    server: McpServer, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    lines = b'{"a":"\xff"}\n{"jsonrpc": "2.0", "id": 5, "method": "tools/list"}\n'
    stdin = io.TextIOWrapper(io.BytesIO(lines), encoding="utf-8", errors="strict")
    monkeypatch.setattr(sys, "stdin", stdin)
    serve_stdio(server)
    first, second = (json.loads(line) for line in capsys.readouterr().out.splitlines())
    assert first["error"]["code"] == -32700
    assert second["id"] == 5 and "result" in second


def test_nesting_too_deep_to_re_encode_is_a_parse_error(
    server: McpServer, monkeypatch: pytest.MonkeyPatch
) -> None:
    # On Linux, CPython 3.14+ parses 100000 levels of nesting, and the
    # RecursionError moved to re-encoding the request for the engine inside
    # handle() (CI on 2f1d156). macOS Python encodes it without overflowing,
    # so raise that error directly to run the path on every platform.
    def overflow(_request: object) -> object:
        raise RecursionError("Stack overflow while encoding a JSON object")

    monkeypatch.setattr(server, "handle", overflow)
    request = '{"jsonrpc": "2.0", "id": 1, "method": "tools/list"}'
    assert json.loads(server.handle_raw(request))["error"]["code"] == -32700
    status, body = server.handle_http(request)
    assert status == 400
    assert json.loads(body)["error"]["code"] == -32700


def test_handle_raw_initialized_notification_gets_no_reply(server: McpServer) -> None:
    # Every MCP client sends this after `initialize`; it has no `id`, and
    # JSON-RPC 2.0 forbids answering a notification.
    assert server.handle_raw(
        '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    ) is None


def test_handle_raw_null_id_is_still_a_request(server: McpServer) -> None:
    resp = server.handle_raw('{"jsonrpc":"2.0","id":null,"method":"tools/list"}')
    assert resp is not None
    assert json.loads(resp)["result"]["tools"]


@pytest.mark.parametrize("raw", [
    '{"jsonrpc":"2.0","method":1,"params":"bar"}',
    '{"method":"notifications/initialized"}',
])
def test_handle_raw_invalid_message_without_id_is_answered(server: McpServer, raw: str) -> None:
    resp = server.handle_raw(raw)
    assert resp is not None
    assert "error" in json.loads(resp)


def test_http_requires_token_by_default() -> None:
    with pytest.raises(ValueError):
        serve_http(require_auth=True, token=None)


def _wait_until_serving(port: int, deadline_s: float = 10.0) -> None:
    """Poll ``/health`` until the server answers, or fail at the deadline.

    ``/health`` is open, so this needs no token and does not touch the engine.
    """
    import time

    deadline = time.monotonic() + deadline_s
    last: Exception | None = None
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as r:
                if r.status == 200:
                    return
        except (urllib.error.URLError, OSError) as exc:
            last = exc
        time.sleep(0.02)
    pytest.fail(f"the HTTP server was not serving on port {port} within {deadline_s}s: {last!r}")


def test_http_auth_enforced(server: McpServer) -> None:
    # Port 0: the kernel picks a free port and the socket is bound (and
    # listening) when `_build_http_server` returns, so no other process can
    # take the port between choosing it and binding it.
    httpd = _build_http_server(
        server, host="127.0.0.1", port=0, token="sekret", require_auth=True, allowed_origin="*"
    )
    port = httpd.server_address[1]
    thread = threading.Thread(
        target=httpd.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True
    )
    thread.start()
    try:
        _wait_until_serving(port)
        body = b'{"jsonrpc":"2.0","id":1,"method":"tools/list"}'

        # No token -> 401.
        req = urllib.request.Request(f"http://127.0.0.1:{port}/", data=body, method="POST")
        with pytest.raises(urllib.error.HTTPError) as exc:
            urllib.request.urlopen(req, timeout=5)
        assert exc.value.code == 401

        # A wrong token -> 401.
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}/", data=body, method="POST",
            headers={"Authorization": "Bearer wrong"},
        )
        with pytest.raises(urllib.error.HTTPError) as exc:
            urllib.request.urlopen(req, timeout=5)
        assert exc.value.code == 401

        # Correct token -> 200 with the same tool set the library exposes.
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}/", data=body, method="POST",
            headers={"Authorization": "Bearer sekret"},
        )
        with urllib.request.urlopen(req, timeout=5) as r:
            payload = json.loads(r.read())
        names = {t["name"] for t in payload["result"]["tools"]}
        assert names == {t["name"] for t in Vedaksha().list_tools()}
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)
        assert not thread.is_alive(), "the server thread did not stop"


# -- Dual era: the real engine, through this transport ------------------------
#
# `test_mcp_http.py` tests the HTTP layer against a canned engine. These send
# real requests to the wasm engine, so they also prove that the version lists
# repeated in `server.py` are the engine's, and that the status derived from
# the engine's response is the one Rust's `McpServer::handle_http` returns.

MODERN = "2026-07-28"


def _modern(method: str, **params: object) -> dict:
    return {
        "jsonrpc": "2.0", "id": 1, "method": method,
        "params": {
            **params,
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        },
    }


def _http(server: McpServer, request: dict, **headers: str) -> tuple[int, dict | None]:
    status, body = server.handle_http(json.dumps(request), **headers)
    return status, None if body is None else json.loads(body)


def test_engine_discover_lists_the_versions_this_transport_checks_against(
    server: McpServer,
) -> None:
    from vedaksha.mcp.server import SUPPORTED_VERSIONS

    result = json.loads(server.handle_raw(json.dumps(_modern("server/discover"))))["result"]
    assert result["supportedVersions"] == list(SUPPORTED_VERSIONS)
    assert result["resultType"] == "complete"
    assert result["cacheScope"] == "public"
    assert result["ttlMs"] > 0
    assert result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "vedaksha-mcp"


def test_engine_initialize_negotiates_a_legacy_version(server: McpServer) -> None:
    def negotiated(requested: str) -> str:
        request = {"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": requested}}
        return json.loads(server.handle_raw(json.dumps(request)))["result"]["protocolVersion"]

    assert negotiated("2025-06-18") == "2025-06-18"
    assert negotiated("2024-11-05") == "2024-11-05"
    assert negotiated("1900-01-01") == "2025-11-25"
    assert negotiated(MODERN) == "2025-11-25"


def test_engine_ping_answers_an_empty_result(server: McpServer) -> None:
    resp = json.loads(server.handle_raw('{"jsonrpc":"2.0","id":9,"method":"ping"}'))
    assert resp["result"] == {}


def test_modern_tools_list_through_http_carries_the_modern_fields(server: McpServer) -> None:
    status, body = _http(
        server, _modern("tools/list"), protocol_version=MODERN, mcp_method="tools/list"
    )
    assert status == 200 and body is not None
    result = body["result"]
    assert result["resultType"] == "complete"
    assert result["cacheScope"] == "public"
    assert {t["name"] for t in result["tools"]} == {t["name"] for t in Vedaksha().list_tools()}


def test_legacy_tools_list_through_http_is_unchanged(server: McpServer) -> None:
    status, body = _http(server, {"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
    assert status == 200 and body is not None
    assert list(body["result"]) == ["tools"]


def test_modern_error_statuses_through_http_match_the_rust_binary(server: McpServer) -> None:
    # Unsupported version: 400, -32022, listing what is served.
    bad = _modern("tools/list")
    bad["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = "1900-01-01"
    status, body = _http(server, bad, protocol_version="1900-01-01", mcp_method="tools/list")
    assert body is not None
    assert (status, body["error"]["code"]) == (400, -32022)
    assert body["error"]["data"]["requested"] == "1900-01-01"
    # `ping` was removed in this revision: an unknown method, 404.
    status, body = _http(server, _modern("ping"), protocol_version=MODERN, mcp_method="ping")
    assert body is not None
    assert (status, body["error"]["code"]) == (404, -32601)
    # A missing required `_meta` field: -32602, 400.
    no_caps = _modern("tools/list")
    del no_caps["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]
    status, body = _http(server, no_caps, protocol_version=MODERN, mcp_method="tools/list")
    assert body is not None
    assert (status, body["error"]["code"]) == (400, -32602)
    # A tool's own error stays 200, and it is a result, not a JSON-RPC error.
    call = _modern("tools/call", name="compute_natal_chart", arguments={})
    status, body = _http(
        server, call, protocol_version=MODERN, mcp_method="tools/call",
        mcp_name="compute_natal_chart",
    )
    assert body is not None
    assert (status, body["result"]["isError"]) == (200, True)
    # An unknown tool is a protocol error, also 200.
    unknown = _modern("tools/call", name="no_such_tool", arguments={})
    status, body = _http(
        server, unknown, protocol_version=MODERN, mcp_method="tools/call",
        mcp_name="no_such_tool",
    )
    assert body is not None
    assert (status, body["error"]["code"]) == (200, -32602)


def test_every_version_the_unsupported_error_offers_is_then_served(server: McpServer) -> None:
    # The retry the spec tells a client to make: take a version from
    # `data.supported` and resend the same request. None may come back -32022
    # again, or the client loops. The same loop as the Rust test of this name.
    refused = _modern("tools/list")
    refused["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = "1900-01-01"
    status, body = _http(server, refused, protocol_version="1900-01-01", mcp_method="tools/list")
    assert body is not None and status == 400
    supported = body["error"]["data"]["supported"]
    assert len(supported) > 1, "the premise: the list names legacy revisions as well"
    for version in supported:
        for method, params, name in [
            ("tools/list", {}, None),
            ("tools/call", {"name": "compute_natal_chart", "arguments": {
                "julian_day": 2451545.0, "latitude": 28.6, "longitude": 77.2}},
             "compute_natal_chart"),
        ]:
            request = _modern(method, **params)
            request["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = version
            status, body = _http(
                server, request, protocol_version=version, mcp_method=method, mcp_name=name
            )
            assert status == 200, (version, method, body)
            assert body is not None and "error" not in body, (version, method, body)
            # Over stdio, with no headers at all.
            raw = json.loads(server.handle_raw(json.dumps(request)))
            assert "error" not in raw, (version, method, raw)


def test_a_legacy_version_in_meta_is_served_in_that_revisions_shape(server: McpServer) -> None:
    from vedaksha.mcp.server import LEGACY_VERSIONS

    for version in LEGACY_VERSIONS:
        request = {"jsonrpc": "2.0", "id": 1, "method": "tools/list",
                   "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": version}}}
        status, body = _http(server, request)
        assert status == 200 and body is not None
        assert list(body["result"]) == ["tools"], version
        # `ping` is a method of that revision, not of the modern one.
        ping = dict(request, method="ping")
        status, body = _http(server, ping)
        assert (status, body["result"]) == (200, {}), version  # type: ignore[index]


# The same bodies as `NOT_A_MESSAGE` in crates/vedaksha-mcp/src/server.rs. The two
# lists must keep agreeing: this layer forwards valid JSON to the engine, so
# what counts as a message is decided there.
NOT_A_MESSAGE = [
    "this is not json",
    "",
    "   ",
    "[",
    "[]",
    '"x"',
    "42",
    "null",
    "{}",
    '{"jsonrpc":"2.0","id":1}',
    '{"jsonrpc":"2.0","id":1,"method":7}',
    '{"jsonrpc":"2.0","method":7}',
]


def test_a_body_that_is_not_a_json_rpc_message_is_400_on_both_surfaces(
    server: McpServer,
) -> None:
    for raw in NOT_A_MESSAGE:
        status, body = server.handle_http(raw)
        assert status == 400, raw
        assert body is not None and json.loads(body)["error"]["code"] == -32700, raw
        assert json.loads(body)["id"] is None, raw
        # Over stdio there is no status to set; the reply is the same.
        reply = server.handle_raw(raw)
        assert reply is not None and json.loads(reply)["error"]["code"] == -32700, raw
    # Not vacuous: a message the engine accepts is not in the table.
    status, body = server.handle_http('{"jsonrpc":"2.0","id":1,"method":"tools/list"}')
    assert status == 200 and body is not None and "result" in json.loads(body)


GRAHA_LONGITUDES = {
    "sun": 10.0, "moon": 100.0, "mars": 200.0, "mercury": 25.0,
    "jupiter": 300.0, "venus": 40.0, "saturn": 250.0,
}


@pytest.mark.parametrize(
    ("tool", "key"), [("compute_karakas", "karakas"), ("compute_combustion", "states")]
)
def test_the_text_block_is_the_serialized_structured_content(
    server: McpServer, tool: str, key: str
) -> None:
    # "A tool that returns structured content SHOULD also return the serialized
    # JSON in a TextContent block." These tools answer with an array, which
    # `structuredContent` wraps under a key, and the text used to be the bare
    # array. Same assertion as `the_text_block_is_the_serialized_structured_content`
    # in crates/vedaksha-mcp/tests/output_schemas.rs, through the wasm engine.
    request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
               "params": {"name": tool, "arguments": GRAHA_LONGITUDES}}
    result = json.loads(server.handle_raw(json.dumps(request)))["result"]
    structured = result["structuredContent"]
    assert list(structured) == [key] and isinstance(structured[key], list) and structured[key]
    assert len(result["content"]) == 1
    assert json.loads(result["content"][0]["text"]) == structured


REFUSED_CALLS = [
    ("compute_natal_chart", {"julian_day": 1.0, "latitude": 28.6, "longitude": 77.2},
     "DATE_OUT_OF_RANGE"),
    ("compute_natal_chart", {"julian_day": 2451545.0, "latitude": 95.0, "longitude": 77.2},
     "INVALID_LATITUDE"),
    ("compute_natal_chart", {}, "INVALID_PARAMETER"),
    ("compute_dasha", {"system": "Bogus", "moon_longitude": 45.0, "birth_jd": 2451545.0},
     "INVALID_PARAMETER"),
]


@pytest.mark.parametrize("modern", [False, True])
@pytest.mark.parametrize(("tool", "arguments", "code"), REFUSED_CALLS)
def test_invalid_arguments_are_a_tool_execution_error(
    server: McpServer, tool: str, arguments: dict, code: str, modern: bool
) -> None:
    # "Input validation errors (e.g., date in wrong format, value out of range)"
    # are Tool Execution Errors, "reported in tool results with `isError: true`",
    # so a model can read them and retry; not JSON-RPC protocol errors.
    request = (
        _modern("tools/call", name=tool, arguments=arguments)
        if modern
        else {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
              "params": {"name": tool, "arguments": arguments}}
    )
    status, body = _http(
        server, request,
        **({"protocol_version": MODERN, "mcp_method": "tools/call", "mcp_name": tool}
           if modern else {}),
    )
    assert status == 200 and body is not None
    assert "error" not in body, body
    result = body["result"]
    assert result["isError"] is True
    assert "structuredContent" not in result
    (block,) = result["content"]
    error = json.loads(block["text"])
    assert error["error_code"] == code
    assert error["message"]
    assert "suggested_action" in error


def test_an_unknown_tool_and_a_malformed_call_are_still_protocol_errors(
    server: McpServer,
) -> None:
    for params in [
        {"name": "no_such_tool", "arguments": {}},
        {"arguments": {}},
        {"name": "compute_natal_chart", "arguments": "julian_day=1"},
        {"name": "compute_natal_chart", "arguments": [1, 2]},
        {"name": "compute_natal_chart", "arguments": None},
    ]:
        request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}
        status, body = _http(server, request)
        assert status == 200 and body is not None, params
        assert "result" not in body, params
        assert body["error"]["code"] == -32602, params
    request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
               "params": {"name": "no_such_tool", "arguments": {}}}
    assert _http(server, request)[1]["error"]["data"]["error_code"] == "INVALID_PARAMETER"  # type: ignore[index]


def test_modern_request_without_headers_is_refused_before_the_engine(server: McpServer) -> None:
    status, body = _http(server, _modern("tools/list"))
    assert body is not None
    assert (status, body["error"]["code"]) == (400, -32020)


def test_legacy_initialize_needs_no_header_through_http(server: McpServer) -> None:
    status, body = _http(
        server,
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": "2025-06-18"}},
    )
    assert status == 200 and body is not None
    assert body["result"]["protocolVersion"] == "2025-06-18"
