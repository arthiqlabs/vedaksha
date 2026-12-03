# SPDX-License-Identifier: BUSL-1.1
"""`Vedaksha.call_tool` argument handling and the CLI `call` command's input checks.

These use a canned engine, not the wasm blob: what is under test is how
arguments reach the engine and how bad input is reported, and a test that needs
no blob runs everywhere.
"""
from __future__ import annotations

import json
from typing import Any

import pytest

from vedaksha import Vedaksha, cli


class CannedEngine:
    """Records every request and answers a tool result carrying ``{"ok": true}``."""

    def __init__(self) -> None:
        self.calls: list[dict[str, Any]] = []

    def call_json(self, request: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(request)
        return {
            "jsonrpc": "2.0",
            "id": request["id"],
            "result": {"content": [{"type": "text", "text": json.dumps({"ok": True})}]},
        }


def _sent(engine: CannedEngine) -> dict[str, Any]:
    (request,) = engine.calls
    assert request["method"] == "tools/call"
    return request["params"]


def test_a_tool_argument_named_name_reaches_the_engine() -> None:
    engine = CannedEngine()
    vk = Vedaksha(engine=engine)  # type: ignore[arg-type]
    assert vk.call_tool("compute_x", name="x") == {"ok": True}
    assert _sent(engine) == {"name": "compute_x", "arguments": {"name": "x"}}


def test_arguments_named_self_name_and_arguments_all_pass_as_arguments() -> None:
    engine = CannedEngine()
    vk = Vedaksha(engine=engine)  # type: ignore[arg-type]
    keys = {"self": 1, "name": 2, "arguments": 3}
    vk.call_tool("compute_x", keys)
    assert _sent(engine)["arguments"] == keys
    engine.calls.clear()
    vk.call_tool("compute_x", **keys)
    assert _sent(engine)["arguments"] == keys


def test_keywords_and_a_mapping_merge_but_a_repeated_key_is_refused() -> None:
    engine = CannedEngine()
    vk = Vedaksha(engine=engine)  # type: ignore[arg-type]
    vk.call_tool("compute_x", {"a": 1}, b=2)
    assert _sent(engine)["arguments"] == {"a": 1, "b": 2}
    engine.calls.clear()
    with pytest.raises(TypeError, match="given twice: a"):
        vk.call_tool("compute_x", {"a": 1}, a=2)
    assert engine.calls == []


@pytest.mark.parametrize("bad", [[1], 5, "text", ("a", 1)])
def test_a_non_mapping_is_a_type_error_before_the_engine_is_called(bad: Any) -> None:
    engine = CannedEngine()
    vk = Vedaksha(engine=engine)  # type: ignore[arg-type]
    with pytest.raises(TypeError, match="must be a mapping"):
        vk.call_tool("compute_x", bad)
    assert engine.calls == []


def test_no_arguments_sends_an_empty_object() -> None:
    engine = CannedEngine()
    Vedaksha(engine=engine).call_tool("compute_x")  # type: ignore[arg-type]
    assert _sent(engine)["arguments"] == {}


# -- the CLI `call` command ---------------------------------------------------


class _ForbiddenVedaksha:
    def __init__(self) -> None:
        raise AssertionError("bad --args must be refused before the engine loads")


@pytest.mark.parametrize(
    "raw, message",
    [
        ("{bad", "error: --args is not valid JSON"),
        ("", "error: --args is not valid JSON"),
        ("[1]", "error: --args must be a JSON object, not list"),
        ("5", "error: --args must be a JSON object, not int"),
        ("null", "error: --args must be a JSON object, not NoneType"),
    ],
)
def test_cli_call_reports_bad_args_as_an_error_line_not_a_traceback(
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    raw: str,
    message: str,
) -> None:
    monkeypatch.setattr(cli, "Vedaksha", _ForbiddenVedaksha)
    code = cli.main(["call", "compute_dasha", "--args", raw])
    captured = capsys.readouterr()
    assert code != 0
    assert captured.err.startswith(message)
    assert captured.out == ""


def test_cli_call_passes_a_name_key_through_to_the_tool(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    engine = CannedEngine()
    monkeypatch.setattr(cli, "Vedaksha", lambda: Vedaksha(engine=engine))  # type: ignore[arg-type]
    code = cli.main(["call", "compute_dasha", "--args", '{"name":"x","self":1}'])
    assert code == 0
    assert _sent(engine) == {"name": "compute_dasha", "arguments": {"name": "x", "self": 1}}
    assert json.loads(capsys.readouterr().out) == {"ok": True}
