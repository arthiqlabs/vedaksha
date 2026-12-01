# SPDX-License-Identifier: BUSL-1.1
"""Self-hostable MCP server for the Vedaksha engine.

Two transports over the same engine:

* **stdio** — one JSON-RPC message per line on stdin/stdout, for Claude Desktop,
  Cursor, VS Code and other MCP clients.
* **HTTP** — MCP Streamable HTTP / JSON-RPC 2.0, with **bearer-token auth on by
  default**, as in the Rust binary. It binds ``127.0.0.1`` where the Rust binary
  binds ``0.0.0.0`` (its container needs that): this package exists to be
  self-hosted, so it listens locally unless told otherwise.

Run with ``python -m vedaksha.mcp`` (stdio) or ``python -m vedaksha.mcp --http``.
"""
from __future__ import annotations

from .server import McpServer, serve_http, serve_stdio

__all__ = ["McpServer", "serve_http", "serve_stdio"]
