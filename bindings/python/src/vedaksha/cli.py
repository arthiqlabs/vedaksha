# SPDX-License-Identifier: BUSL-1.1
"""``vedaksha`` command-line interface.

A thin wrapper over :class:`vedaksha.Vedaksha`, mostly useful for confirming an
install works and for quick one-off computations. All output is JSON on stdout.
"""
from __future__ import annotations

import argparse
import json
import sys
from typing import Any

from . import __version__
from .client import Vedaksha
from .errors import VedakshaError


def _emit(obj: Any) -> None:
    json.dump(obj, sys.stdout, indent=2, ensure_ascii=False)
    sys.stdout.write("\n")


def _add_location(p: argparse.ArgumentParser) -> None:
    p.add_argument(
        "--julian-day",
        type=float,
        required=True,
        help="Julian Day in UT1 (Universal Time), not TT/TDB — the engine "
        "converts to TT internally for the dynamical terms",
    )
    p.add_argument("--latitude", type=float, required=True)
    p.add_argument("--longitude", type=float, required=True)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="vedaksha", description=__doc__)
    parser.add_argument("--version", action="version", version=f"vedaksha {__version__}")
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("tools", help="list the engine's tool catalog")
    sub.add_parser("mcp", help="run the MCP server over stdio (for MCP clients and registries)")

    p_chart = sub.add_parser("chart", help="compute a natal chart")
    _add_location(p_chart)
    p_chart.add_argument("--house-system")
    p_chart.add_argument(
        "--ayanamsha",
        help="sidereal system: IndianOfficial (aka Lahiri), FaganBradley, "
        "Krishnamurti, Raman, SuryaSiddhanta, Yukteshwar, RevatiPaksha, "
        "PushyaPaksha, TrueChitra, ChandraHari, GalacticCenter0Sag, or "
        "Tropical. The engine validates the name and rejects unknown ones; "
        "names retired in v6 report what replaced them.",
    )

    p_call = sub.add_parser(
        "call",
        help="call any engine tool by name with JSON arguments "
        "(use `vedaksha tools` to see each tool's inputs)",
    )
    p_call.add_argument("name")
    p_call.add_argument("--args", default="{}", help="tool arguments as a JSON object")

    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "mcp":
        from .mcp.server import serve_stdio

        serve_stdio()
        return 0
    call_args: dict[str, Any] = {}
    if args.command == "call":
        # Checked before the engine loads: bad input is a usage error, not a
        # reason to start wasmtime, and it must read as `error: ...`, not as
        # a traceback (`{bad` raises JSONDecodeError, `[1]` is not a mapping).
        try:
            parsed = json.loads(args.args)
        except ValueError as exc:
            print(f"error: --args is not valid JSON: {exc}", file=sys.stderr)
            return 2
        if not isinstance(parsed, dict):
            print(
                f"error: --args must be a JSON object, not {type(parsed).__name__}",
                file=sys.stderr,
            )
            return 2
        call_args = parsed
    vk = Vedaksha()
    try:
        if args.command == "tools":
            _emit(vk.list_tools())
        elif args.command == "chart":
            _emit(
                vk.natal_chart(
                    args.julian_day,
                    args.latitude,
                    args.longitude,
                    house_system=args.house_system,
                    ayanamsha=args.ayanamsha,
                )
            )
        elif args.command == "call":
            _emit(vk.call_tool(args.name, call_args))
        else:  # pragma: no cover - argparse enforces
            return 2
    except VedakshaError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
