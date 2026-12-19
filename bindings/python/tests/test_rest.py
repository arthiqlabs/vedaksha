# SPDX-License-Identifier: BUSL-1.1
"""REST surface tests. Skipped if the optional `rest` extra isn't installed."""
from __future__ import annotations

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx2")  # required by starlette.testclient

from fastapi.testclient import TestClient

from vedaksha import Vedaksha
from vedaksha.rest import create_app


@pytest.fixture()
def client_noauth() -> TestClient:
    return TestClient(create_app(token=None))


def test_lists_tools(client_noauth: TestClient) -> None:
    # Set equality against the library catalog rather than a count: REST builds
    # one route per entry of `Vedaksha.list_tools()`, so this is the assertion
    # that the projection is complete, and it survives the engine gaining a tool.
    r = client_noauth.get("/v1/tools")
    assert r.status_code == 200
    names = {t["name"] for t in r.json()}
    assert names, "the engine returned an empty tool catalog"
    assert names == {t["name"] for t in Vedaksha().list_tools()}


def test_natal_chart_route(client_noauth: TestClient) -> None:
    r = client_noauth.post(
        "/v1/compute_natal_chart",
        json={"julian_day": 2451545.0, "latitude": 28.6, "longitude": 77.2},
    )
    assert r.status_code == 200
    assert "planets" in r.json()


def test_bad_args_is_422(client_noauth: TestClient) -> None:
    r = client_noauth.post("/v1/compute_natal_chart", json={})
    assert r.status_code == 422


def test_auth_enforced_when_token_set() -> None:
    client = TestClient(create_app(token="sek"))
    body = {"julian_day": 2451545.0, "latitude": 28.6, "longitude": 77.2}
    assert client.post("/v1/compute_natal_chart", json=body).status_code == 401
    ok = client.post(
        "/v1/compute_natal_chart", json=body, headers={"Authorization": "Bearer sek"}
    )
    assert ok.status_code == 200
    # A wrong token of the same length, a longer one sharing the prefix, and a
    # non-ASCII one are all refused, never a 500.
    # The last goes as raw UTF-8 bytes, since a client may refuse a non-ASCII str.
    for header in ("Bearer sel", "Bearer sekk", "Bearer s\u00e9k".encode()):
        r = client.post("/v1/compute_natal_chart", json=body, headers={"Authorization": header})
        assert r.status_code == 401, repr(header)


def test_a_body_key_called_name_or_self_is_a_tool_argument_not_a_500(
    client_noauth: TestClient,
) -> None:
    # `name` and `self` used to collide with call_tool's own parameters and
    # raised TypeError, which the route did not catch: a 500 instead of the
    # engine's refusal. They are ordinary arguments now, and the engine
    # refuses the call for the arguments it is missing.
    for body in ({"name": "x"}, {"self": 1}, {"name": "x", "self": 1, "arguments": 2}):
        r = client_noauth.post("/v1/compute_natal_chart", json=body)
        assert r.status_code == 422, body


@pytest.mark.parametrize("body", [[1], 5, "text", None])
def test_a_body_that_is_not_an_object_is_a_4xx(client_noauth: TestClient, body: object) -> None:
    r = client_noauth.post("/v1/compute_natal_chart", json=body)
    assert 400 <= r.status_code < 500
