# SPDX-License-Identifier: BUSL-1.1
"""High-level Vedaksha client.

A thin, typed facade over the wasm engine's JSON-RPC surface. Every astrology
computation is an MCP tool call; this class handles the JSON-RPC envelope, the
double-encoded result payload, and error translation, and adds convenience
methods for the common tools.

    >>> from vedaksha import Vedaksha
    >>> vk = Vedaksha()
    >>> chart = vk.natal_chart(julian_day=2451545.0, latitude=28.6, longitude=77.2)
    >>> [t["name"] for t in vk.list_tools()][:3]
    ['compute_natal_chart', 'compute_dasha', 'compute_karakas']
"""
from __future__ import annotations

from collections.abc import Mapping
from typing import Any

from ._engine import Engine, default_engine
from .errors import ToolError

# NAIF ids for the bodies DE440s carries, for the SPK ephemeris tier.
NAIF_IDS: dict[str, int] = {
    "sun": 10, "moon": 301, "mercury": 1, "venus": 2, "mars": 4,
    "jupiter": 5, "saturn": 6, "uranus": 7, "neptune": 8, "pluto": 9,
    "earth_moon_barycenter": 3,
}


class Vedaksha:
    """The primary entry point for computing with the Vedaksha engine."""

    def __init__(self, engine: Engine | None = None) -> None:
        self._engine = engine or default_engine()
        self._next_id = 0

    def _rpc(self, method: str, params: dict[str, Any] | None = None) -> Any:
        self._next_id += 1
        req: dict[str, Any] = {"jsonrpc": "2.0", "id": self._next_id, "method": method}
        if params is not None:
            req["params"] = params
        resp = self._engine.call_json(req)
        if "error" in resp:
            err = resp["error"]
            raise ToolError(err.get("code", 0), err.get("message", "unknown"), err.get("data"))
        return resp.get("result")

    # -- introspection ------------------------------------------------------

    def list_tools(self) -> list[dict[str, Any]]:
        """Return the engine's tool catalog (name, description, input schema)."""
        return self._rpc("tools/list").get("tools", [])

    def call_tool(
        self,
        name: str,
        arguments: Mapping[str, Any] | None = None,
        /,
        **kwargs: Any,
    ) -> Any:
        """Call any tool by name, returning its decoded result object.

        Arguments go in as keywords (``call_tool("compute_dasha", birth_jd=...)``),
        as one mapping (``call_tool("compute_dasha", {"birth_jd": ...})``), or
        both, provided no key repeats. ``self``, the tool name and the mapping
        are positional-only, so a tool argument may itself be called ``name``,
        ``self`` or ``arguments``; pass untrusted keys (a request body, parsed
        JSON) as the mapping.

        The engine wraps a tool's result as a JSON string inside
        ``content[0].text``; this decodes that inner payload for you.
        """
        import json

        if arguments is None:
            arguments = {}
        elif not isinstance(arguments, Mapping):
            raise TypeError(
                f"tool arguments must be a mapping, not {type(arguments).__name__}"
            )
        repeated = sorted(set(arguments) & set(kwargs))
        if repeated:
            raise TypeError(f"tool argument given twice: {', '.join(map(str, repeated))}")
        merged = {**arguments, **kwargs}
        result = self._rpc("tools/call", {"name": name, "arguments": merged})
        content = result.get("content", [])
        text = content[0].get("text") if content and content[0].get("type") == "text" else None
        if result.get("isError"):
            # A tool that refuses answers with a result marked isError whose
            # text is the error as JSON (MCP tool execution error). Raise it
            # as the same ToolError a JSON-RPC -32602 refusal raised before
            # 11.1.0, so callers branching on code and data keep working.
            try:
                err = json.loads(text) if text is not None else {}
            except ValueError:
                err = {"message": text}
            if not isinstance(err, dict):
                err = {"message": str(err)}
            raise ToolError(
                -32602,
                str(err.get("message") or "tool refused the call"),
                {
                    "error_code": err.get("error_code"),
                    "suggested_action": err.get("suggested_action"),
                },
            )
        if text is not None:
            return json.loads(text)
        return result

    # -- convenience wrappers for the common tools --------------------------

    def natal_chart(
        self,
        julian_day: float,
        latitude: float,
        longitude: float,
        *,
        house_system: str | None = None,
        ayanamsha: str | None = None,
    ) -> dict[str, Any]:
        """Compute a natal chart (analytical ephemeris tier).

        ``ayanamsha`` selects the sidereal system; omit it for tropical. The
        engine owns the name list and validates it, so this binding forwards the
        string rather than keeping a copy that could drift. Run
        ``vedaksha tools`` to see the current enum. The chart's
        ``true_ayanamsha_value`` field reports the **true** ayanamsha (mean plus
        nutation in longitude) already applied — nutation is included, do not
        add it yourself.
        """
        args: dict[str, Any] = {
            "julian_day": julian_day,
            "latitude": latitude,
            "longitude": longitude,
        }
        if house_system is not None:
            args["house_system"] = house_system
        if ayanamsha is not None:
            args["ayanamsha"] = ayanamsha
        return self.call_tool("compute_natal_chart", args)

    # ``compute_natal_chart`` is the one tool that takes time + location and
    # computes everything. The remaining tools have heterogeneous inputs — many
    # take precomputed planetary longitudes rather than a time — so rather than
    # ship fragile typed wrappers that would drift from the engine's schemas,
    # call them by name with ``call_tool`` and discover their inputs with
    # ``list_tools``. Example:
    #
    #     vk.call_tool("compute_dasha", birth_jd=2451545.0, moon_longitude=120.4)
    #     vk.call_tool("compute_panchanga", jd=2451545.0, sun=280.0, moon=120.4,
    #                  latitude=28.6139, longitude=77.2090,
    #                  elevation_m=216.0, tz_offset_minutes=330)
    #
    #     vk.call_tool("compute_shadbala", julian_day=2461338.0, latitude=13.08,
    #                  longitude=80.27, ayanamsha="IndianOfficial",
    #                  tz_offset_minutes=330)
    #
    # ``compute_shadbala`` takes a moment and a place, casts the chart itself
    # and returns every part of each graha's strength; the ayanamsha is
    # required, and the Sun must both rise and set at the place. The rashi
    # dashas Sthira, NiryanaShoola and Maheshwara take ``lagna_sign`` and
    # ``graha_longitudes`` (the eight sidereal longitudes, Sun to Rahu);
    # Yogini takes ``rounds`` or ``until``, Chara ``antardashas=True``.
    #
    # ``compute_panchanga`` requires an observer: its vara (weekday) runs
    # local-sunrise to local-sunrise, so ``latitude``/``longitude`` are
    # mandatory and a call without them is rejected. ``elevation_m``
    # (default 0) moves sunrise via the horizon dip and ``tz_offset_minutes``
    # (default 0) names the resulting weekday.

    # -- sub-arcsecond ephemeris (SPK tier) ---------------------------------

    def load_ephemeris(self, kernel: bytes) -> None:
        """Load a DE440s SPK kernel for sub-arcsecond positions.

        Pass the raw bytes of ``de440s.bsp`` (~32 MB). Without this, the SPK
        methods raise; the MCP tools above always work on the analytical tier.
        """
        self._engine.load_spk(kernel)

    @property
    def ephemeris_loaded(self) -> bool:
        return self._engine.spk_loaded

    def ephemeris_range(self) -> tuple[float, float]:
        """Return the loaded kernel's ``(jd_min, jd_max)`` coverage."""
        return self._engine.spk_range()

    def state_vector(self, body: str | int, julian_day: float) -> dict[str, float]:
        """Return the ICRS state of ``body`` at ``julian_day`` (sub-arcsecond).

        ``body`` is a NAIF id or a name in :data:`NAIF_IDS`. Requires a kernel
        loaded via :meth:`load_ephemeris`.

        .. warning::

           **The returned position is NOT relative to a single fixed origin.**
           This is a raw segment read, so the origin is whatever the kernel
           stores that segment against, and it differs by body:

           * planets and the Sun are returned relative to the **solar-system
             barycentre** (segment center 0);
           * the **Moon** is returned relative to the **Earth-Moon
             barycentre** (segment center 3) -- neither heliocentric, nor
             relative to Earth's own body centre.

           A caller who assumes one origin for every body will be wrong for
           the Moon by roughly the Earth-EMB separation, thousands of
           kilometres, with no error raised. To obtain a geocentric Moon,
           combine this with the EMB state rather than using it directly.
           Planet targets are **barycentres** (Mercury=1, Jupiter=5, ...),
           matching the segments DE440s actually stores; querying planet
           body centres (199, 599, ...) is a different quantity.

        .. note::

           ``julian_day`` here is **TDB**, unlike the MCP tools above (which
           take UT1). The kernel's Chebyshev coefficients are indexed by TDB
           seconds past J2000 and nothing on this path applies a Delta T
           conversion, so the argument is passed through to the kernel
           unchanged. :meth:`ephemeris_range` bounds are on the same TDB
           scale. Because no time-scale conversion happens here, this entry
           point is the one to use when comparing against another ephemeris
           implementation: addressing both sides in TDB removes Delta T from
           the comparison entirely.
        """
        naif = body if isinstance(body, int) else NAIF_IDS[body.lower()]
        x, y, z, vx, vy, vz = self._engine.spk_state(naif, julian_day)
        return {"x": x, "y": y, "z": z, "vx": vx, "vy": vy, "vz": vz}

    # -- analytical ephemeris, TT-addressed ---------------------------------

    def analytical_position(self, body: str | int, julian_day_tt: float) -> dict[str, float]:
        """Return the apparent ecliptic position of ``body`` at ``julian_day_tt``.

        Uses the built-in analytical ephemeris (ELP/MPP02 lunar theory,
        VSOP87 planetary theory) -- no kernel needed, always available.
        ``body`` is a NAIF id or a name in :data:`NAIF_IDS`; the analytical
        tier does not model Pluto (which :data:`NAIF_IDS` does list for the
        SPK tier above), so passing it here raises.

        Returns ``{"longitude": deg, "latitude": deg, "distance": au}``,
        ecliptic-of-date coordinates.

        .. warning::

           This is body positions **only**. There is deliberately no
           TT-addressed chart, houses, or ascendant method: those depend on
           Earth's instantaneous rotation (sidereal time), which is a
           function of UT1, not TT or TDB -- "which point of the ecliptic is
           on the eastern horizon right now, addressed in TT" is not a
           well-defined question. Use :meth:`natal_chart` (UT1-addressed) for
           anything involving houses or the ascendant.

        .. note::

           ``julian_day_tt`` here is **TT, not UT1**, unlike the MCP tools
           above (:meth:`natal_chart` and friends), which take UT1 and
           convert to TT internally via a Delta T table. This method applies
           **no Delta T conversion at all** -- the argument reaches the
           ephemeris pipeline unchanged, the same way :meth:`state_vector`
           applies no conversion for the SPK tier.

           This is the entry point to use for cross-implementation
           comparison outside the era where Delta T is a *measured* quantity
           (roughly 1900-2100): outside that era, Delta T is itself an
           extrapolation, and two independent implementations generally use
           two different tables, so comparing UT1-addressed output against
           UT1-addressed output measures the sum of two entangled error
           sources -- the ephemeris theories' own truncation error, and the
           disagreement between the two Delta T extrapolations -- with no way
           to apportion the residual between them. Addressing both sides in
           TT removes Delta T from the comparison entirely: neither side
           performs a UT1->TT conversion, so the only remaining limit is each
           reference ephemeris's own coverage span.

           The analytical theories are formally referenced to TDB, not TT,
           but the difference is not corrected here: the periodic TT-TDB
           term peaks at roughly 1.7 ms (Fairhead & Bretagnon, 1990), and
           even for the Moon -- the fastest-moving body this method computes,
           at a mean rate of about 13.176 deg/day -- that bounds the
           resulting position error at roughly
           47,435 arcsec/day x (1.7e-3 s / 86,400 s/day) ~= 9.3e-4 arcsec,
           under one milliarcsecond. Every other body moves slower, so its
           TT/TDB error is smaller still.
        """
        naif = body if isinstance(body, int) else NAIF_IDS[body.lower()]
        lon, lat, dist = self._engine.analytical_position_tt(naif, julian_day_tt)
        return {"longitude": lon, "latitude": lat, "distance": dist}
