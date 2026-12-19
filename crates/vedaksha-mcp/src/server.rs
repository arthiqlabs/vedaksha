// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! JSON-RPC 2.0 MCP server dispatcher.
//!
//! This module provides the core dispatch logic for the Model Context Protocol
//! server. It handles `initialize`, `ping`, `server/discover`, `tools/list`
//! and `tools/call`, delegating computation to the individual tool handlers in
//! [`crate::tools`].
//!
//! The server is dual-era (see [`crate::protocol`]): a request carrying
//! per-request `_meta` is served statelessly under revision 2026-07-28, and
//! one without is served as the initialize-based revisions expect. Legacy
//! responses are unchanged byte for byte; only modern ones carry
//! `resultType`, `ttlMs`, `cacheScope` and the server's identity.
//!
//! Transport (stdio, HTTP) is outside this module's scope. Callers feed raw
//! JSON-RPC strings in and receive JSON-RPC strings back, and an HTTP caller
//! uses [`McpServer::handle_http`] so the header rules of the Streamable HTTP
//! transport sit next to the era detection they depend on.

use serde::{Deserialize, Serialize};

use crate::protocol;
use crate::validation::McpError;

/// The transiting bodies `search_transits` can serve, by name. Its length is
/// the `bodies` cap in the tool's validation, so a longer list can only repeat
/// a body, and the type ties the two together at compile time.
const SEARCH_TRANSIT_BODIES: [(&str, vedaksha_ephem_core::bodies::Body);
    crate::tools::search_transits::MAX_TRANSIT_BODIES] = {
    use vedaksha_ephem_core::bodies::Body;
    [
        ("Sun", Body::Sun),
        ("Moon", Body::Moon),
        ("Mercury", Body::Mercury),
        ("Venus", Body::Venus),
        ("Mars", Body::Mars),
        ("Jupiter", Body::Jupiter),
        ("Saturn", Body::Saturn),
        ("MeanNode", Body::MeanNode),
        ("TrueNode", Body::TrueNode),
        ("TrueNodeOsculating", Body::TrueNodeOsculating),
    ]
};

// ── JSON-RPC 2.0 types ───────────────────────────────────────────────────────

/// JSON-RPC 2.0 request.
#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: serde_json::Value,
    pub method: String,
    pub params: Option<serde_json::Value>,
}

/// JSON-RPC 2.0 response (success or error).
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

/// True when `message_json` is a valid JSON-RPC 2.0 notification: an object
/// with `"jsonrpc": "2.0"`, a string `method`, and no `id` member at all. An
/// explicit `"id": null` is a request with a null id, so it is still answered,
/// and so is an invalid message without an `id`, which gets an error reply
/// rather than silence.
fn is_notification(message_json: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(message_json) {
        Ok(serde_json::Value::Object(obj)) => {
            obj.get("jsonrpc").and_then(serde_json::Value::as_str) == Some("2.0")
                && obj.get("method").is_some_and(serde_json::Value::is_string)
                && !obj.contains_key("id")
        }
        _ => false,
    }
}

// ── Standard JSON-RPC error codes ────────────────────────────────────────────

pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;
/// MCP `HeaderMismatch`: the HTTP headers disagree with the request body, or a
/// header the transport requires is missing.
pub const HEADER_MISMATCH: i32 = -32020;
/// MCP `UnsupportedProtocolVersion`: the request names a revision this server
/// does not serve. Carries `data.supported` and `data.requested`.
pub const UNSUPPORTED_PROTOCOL_VERSION: i32 = -32022;

// ── MCP server metadata ───────────────────────────────────────────────────────

/// MCP server metadata (returned in the `initialize` response).
#[derive(Debug, Clone, Serialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub tools: Vec<serde_json::Value>,
}

// ── McpServer ─────────────────────────────────────────────────────────────────

/// The three request headers the Streamable HTTP transport mirrors from the
/// JSON-RPC body, so an intermediary can route without parsing it.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpHeaders<'a> {
    /// `MCP-Protocol-Version`.
    pub protocol_version: Option<&'a str>,
    /// `Mcp-Method`.
    pub mcp_method: Option<&'a str>,
    /// `Mcp-Name`, possibly in the `=?base64?...?=` sentinel format.
    pub mcp_name: Option<&'a str>,
}

/// What an HTTP binding sends back for one POST body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpReply {
    /// HTTP status code.
    pub status: u16,
    /// The JSON-RPC response, or `None` for a notification, which is answered
    /// with `202 Accepted` and no body.
    pub body: Option<String>,
}

/// The MCP server dispatcher.
///
/// Handles `initialize`, `ping`, `server/discover`, `tools/list` and
/// `tools/call` per the MCP specification. All computation is stateless: no
/// fields are required, and no method needs an earlier one.
pub struct McpServer {
    // No state needed — all computation is stateless.
}

impl McpServer {
    /// Create a new server instance.
    #[must_use]
    pub fn new() -> Self {
        Self {}
    }

    /// Handle one raw JSON-RPC 2.0 message from a transport.
    ///
    /// Returns `None` for a notification (a message with a `method` and no
    /// `id`, such as the `notifications/initialized` every MCP client sends
    /// after `initialize`): JSON-RPC 2.0 forbids answering one, so the
    /// transport writes nothing. Every other message is answered by
    /// [`Self::handle_request`].
    #[must_use]
    pub fn handle_message(&self, message_json: &str) -> Option<String> {
        if is_notification(message_json) {
            return None;
        }
        Some(self.handle_request(message_json))
    }

    /// Handle a raw JSON-RPC 2.0 request string and return a JSON-RPC response
    /// string.
    ///
    /// All errors (parse failures, unknown methods, validation failures) are
    /// encoded as JSON-RPC error responses rather than propagated as Rust
    /// errors, matching the protocol requirement that the transport always
    /// receives a well-formed response.
    ///
    /// A transport should call [`Self::handle_message`] instead, which also
    /// handles notifications. Called directly with a notification, this
    /// returns a parse error, because a notification has no `id` to answer.
    #[must_use]
    pub fn handle_request(&self, request_json: &str) -> String {
        let response = match parse_request(request_json) {
            Ok(request) => self.dispatch(&request).0,
            Err(error) => parse_error_response(&error),
        };
        serde_json::to_string(&response).unwrap_or_default()
    }

    /// Handle one POST body of the Streamable HTTP transport, applying the
    /// transport's header rules.
    ///
    /// * A notification is accepted with `202` and no body, with no header
    ///   requirement: the 2026-07-28 revision defines none for notifications.
    /// * A **modern** request (one carrying the `_meta` protocol version) must
    ///   carry `MCP-Protocol-Version` and `Mcp-Method`, and `Mcp-Name` for
    ///   `tools/call`, each equal to its value in the body; otherwise it is
    ///   refused with `400` and `HeaderMismatch` (`-32020`).
    /// * A **legacy** request needs no header, because earlier revisions never
    ///   sent `Mcp-Method`; but an `MCP-Protocol-Version` it does send must
    ///   name a legacy revision this server serves, or the answer is `400`.
    ///   So does a modern-form request naming a legacy revision in `_meta`
    ///   (see [`protocol::names_legacy_version`]), except that its header, when
    ///   sent, must equal the `_meta` value.
    /// * A body that is not a JSON-RPC message (not JSON, or JSON that is not an
    ///   object with `jsonrpc`, `id` and a string `method`) is refused with
    ///   `400` and a parse error (`-32700`, `id: null`). The transport says of
    ///   input the server "cannot accept" that it "MUST return an HTTP error
    ///   status code (e.g., `400 Bad Request`)".
    /// * The status of the response follows the era rules: `400` for an
    ///   unsupported version or a malformed modern `_meta`, `404` for a modern
    ///   request naming an unknown method, `200` for everything else. A tool's
    ///   own error stays `200`, because a client probing for the modern era
    ///   takes any `4xx` without a recognised modern error as proof of a
    ///   legacy server.
    ///
    /// Authentication, `Origin` and routing are the binding's job.
    #[must_use]
    pub fn handle_http(&self, body: &str, headers: &HttpHeaders<'_>) -> HttpReply {
        if is_notification(body) {
            return HttpReply {
                status: 202,
                body: None,
            };
        }
        let (response, status) = match parse_request(body) {
            Ok(request) => match check_http_headers(&request, headers) {
                Some(error) => (Self::error_with(&request.id, error), 400),
                None => self.dispatch(&request),
            },
            // Input the server cannot accept is an HTTP error, not a 200 that
            // carries one. See the doc comment above.
            Err(error) => (parse_error_response(&error), 400),
        };
        HttpReply {
            status,
            body: Some(serde_json::to_string(&response).unwrap_or_default()),
        }
    }

    // ── Era detection and dispatch ───────────────────────────────────────────

    /// Route one parsed request, returning the response and the HTTP status a
    /// binding should send with it.
    fn dispatch(&self, request: &JsonRpcRequest) -> (JsonRpcResponse, u16) {
        // `initialize` opens the legacy era whatever else the request carries.
        if request.method == "initialize" {
            return (self.handle_initialize(request), 200);
        }
        match request.params.as_ref().and_then(protocol::modern_marker) {
            None => (self.dispatch_legacy(request), 200),
            // The error for an unsupported version offers every revision
            // served, the legacy ones included, so a client may retry with one
            // of them. Refusing that retry with the same error would loop, so
            // a legacy revision named in `_meta` is served as that revision
            // serves it. See `protocol::names_legacy_version`.
            Some(version) if protocol::names_legacy_version(version) => {
                (self.dispatch_legacy(request), 200)
            }
            Some(version) => self.dispatch_modern(request, version),
        }
    }

    /// A request without per-request `_meta`: served as the initialize-based
    /// revisions expect, with no session required and no field added.
    fn dispatch_legacy(&self, request: &JsonRpcRequest) -> JsonRpcResponse {
        match request.method.as_str() {
            "ping" => Self::result_response(&request.id, serde_json::json!({})),
            // Defined only for the modern era, but harmless without `_meta`
            // and the one place a client can read `supportedVersions`.
            "server/discover" => Self::into_modern(self.handle_discover(request), true),
            "tools/list" => self.handle_tools_list(request),
            "tools/call" => self.handle_tools_call(request),
            _ => Self::method_not_found(request),
        }
    }

    /// A request carrying per-request `_meta`: served statelessly under
    /// revision 2026-07-28. `version` is the `_meta` protocol-version value.
    ///
    /// Check order: the version first, because what a request must carry
    /// depends on the revision it names; then the required capabilities.
    fn dispatch_modern(
        &self,
        request: &JsonRpcRequest,
        version: &serde_json::Value,
    ) -> (JsonRpcResponse, u16) {
        let id = &request.id;
        let Some(requested) = version.as_str() else {
            let message = format!(
                "Invalid params: _meta {} must be a string",
                protocol::META_PROTOCOL_VERSION
            );
            return (Self::error_response(id, INVALID_PARAMS, &message), 400);
        };
        if !protocol::MODERN_VERSIONS.contains(&requested) {
            let error = unsupported_version_error(requested);
            return (Self::error_with(id, error), 400);
        }
        let has_capabilities = request
            .params
            .as_ref()
            .and_then(|p| p.get("_meta"))
            .and_then(|m| m.get(protocol::META_CLIENT_CAPABILITIES))
            .is_some_and(serde_json::Value::is_object);
        if !has_capabilities {
            let message = format!(
                "Invalid params: _meta {} is required and must be an object",
                protocol::META_CLIENT_CAPABILITIES
            );
            return (Self::error_response(id, INVALID_PARAMS, &message), 400);
        }
        let response = match request.method.as_str() {
            "server/discover" => Self::into_modern(self.handle_discover(request), true),
            "tools/list" => Self::into_modern(self.handle_tools_list(request), true),
            "tools/call" => Self::into_modern(self.handle_tools_call(request), false),
            // `ping`, `logging/setLevel` and the rest were removed in this
            // revision, so they are unknown methods here, not legacy ones.
            _ => return (Self::method_not_found(request), 404),
        };
        (response, 200)
    }

    /// Add what every modern result carries: `resultType` and the server's
    /// identity in `_meta`, and for a cacheable result `ttlMs` and
    /// `cacheScope`. An error response passes through unchanged.
    fn into_modern(mut response: JsonRpcResponse, cacheable: bool) -> JsonRpcResponse {
        if let Some(serde_json::Value::Object(result)) = response.result.as_mut() {
            result.insert("resultType".into(), "complete".into());
            let meta = result
                .entry("_meta")
                .or_insert_with(|| serde_json::json!({}));
            if let Some(meta) = meta.as_object_mut() {
                meta.insert(protocol::META_SERVER_INFO.into(), server_info());
            }
            if cacheable {
                result.insert("ttlMs".into(), protocol::CACHE_TTL_MS.into());
                // The tool list is the same for every caller, so any cache
                // may keep it.
                result.insert("cacheScope".into(), "public".into());
            }
        }
        response
    }

    // ── Method handlers ───────────────────────────────────────────────────────

    /// Open the legacy era. The reply names a legacy revision per
    /// [`protocol::negotiate_legacy`]: the one requested when it is served,
    /// never a modern one.
    #[allow(clippy::unused_self)]
    fn handle_initialize(&self, request: &JsonRpcRequest) -> JsonRpcResponse {
        let requested = request
            .params
            .as_ref()
            .and_then(|p| p.get("protocolVersion"))
            .and_then(serde_json::Value::as_str);
        Self::result_response(
            &request.id,
            serde_json::json!({
                "protocolVersion": protocol::negotiate_legacy(requested),
                "serverInfo": server_info(),
                "capabilities": {
                    "tools": {}
                }
            }),
        )
    }

    /// The `server/discover` result, before [`Self::into_modern`] adds the
    /// fields every modern result carries.
    #[allow(clippy::unused_self)]
    fn handle_discover(&self, request: &JsonRpcRequest) -> JsonRpcResponse {
        Self::result_response(
            &request.id,
            serde_json::json!({
                "supportedVersions": protocol::supported_versions(),
                "capabilities": {
                    "tools": {}
                },
            }),
        )
    }

    #[allow(clippy::unused_self)]
    fn handle_tools_list(&self, request: &JsonRpcRequest) -> JsonRpcResponse {
        let tools: Vec<serde_json::Value> = crate::tools::tool_definitions()
            .iter()
            .map(crate::tools::ToolDefinition::to_wire)
            .collect();

        Self::result_response(&request.id, serde_json::json!({ "tools": tools }))
    }

    /// `tools/call`, with the two error mechanisms the tools page defines.
    ///
    /// *Protocol errors*, JSON-RPC errors with `-32602`: a call with no
    /// `params`, an unknown tool, and `arguments` that is not an object.
    /// *Tool execution errors*, a result with `isError: true` whose text is the
    /// [`McpError`] as JSON: every refusal by a tool that exists, whether its
    /// input failed validation or its computation could not be done. The text
    /// of a success is its structured content, see below.
    #[allow(clippy::unused_self)]
    fn handle_tools_call(&self, request: &JsonRpcRequest) -> JsonRpcResponse {
        let Some(params) = &request.params else {
            return Self::error_response(&request.id, INVALID_PARAMS, "Missing params");
        };

        let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");

        // `arguments`, when present, is an object: a request that says
        // otherwise fails the CallToolRequest schema, which the tools page
        // lists among the protocol errors ("Malformed requests"). What the
        // arguments must contain is the tool's own validation, below.
        let arguments = match params.get("arguments") {
            None => serde_json::Value::Object(serde_json::Map::new()),
            Some(object @ serde_json::Value::Object(_)) => object.clone(),
            Some(_) => {
                return Self::error_response(
                    &request.id,
                    INVALID_PARAMS,
                    "Invalid params: arguments must be an object",
                );
            }
        };

        // Dispatch to the tool handler.
        let result = match tool_name {
            "compute_natal_chart" => Self::call_compute_natal(&arguments),
            "compute_dasha" => Self::call_compute_dasha(&arguments),
            "compute_karakas" => Self::call_compute_karakas(&arguments),
            "compute_combustion" => Self::call_compute_combustion(&arguments),
            "compute_shadbala" => Self::call_compute_shadbala(&arguments),
            "compute_ashtakavarga" => Self::call_compute_ashtakavarga(&arguments),
            "compute_gochara" => Self::call_compute_gochara(&arguments),
            "compute_vargas" => Self::call_compute_vargas(&arguments),
            "emit_graph" => Self::call_emit_graph(&arguments),
            "compute_transit" => Self::call_compute_transit(&arguments),
            "search_transits" => Self::call_search_transits(&arguments),
            "search_muhurta" => Self::call_search_muhurta(&arguments),
            "compute_panchanga" => Self::call_compute_panchanga(&arguments),
            "compute_drishti" => Self::call_compute_drishti(&arguments),
            "compute_bhavas" => Self::call_compute_bhavas(&arguments),
            "compute_synastry" => Self::call_compute_synastry(&arguments),
            "compute_composite" => Self::call_compute_composite(&arguments),
            // An unknown tool is a protocol error: "Unknown tools" are the
            // first of the cases the tools page lists, with -32602 as its
            // example.
            _ => {
                return Self::protocol_error(
                    &request.id,
                    McpError::invalid_parameter("name", &format!("Unknown tool: {tool_name}")),
                );
            }
        };

        match result {
            Ok(value) => {
                // MCP requires content[].text to be a plain string. A tool
                // that returns structured content carries the same JSON in
                // both places: "a tool that returns structured content SHOULD
                // also return the serialized JSON in a TextContent block". So
                // the text is the serialized `structuredContent`, wrapped array
                // included, and a client that parses the text and one that
                // reads `structuredContent` see one value. A tool with no
                // structured content (no output schema, or a plain string) is
                // answered with its value serialised, or used directly when it
                // is already a string.
                let structured = crate::tools::tool_definitions()
                    .iter()
                    .find(|t| t.name == tool_name)
                    .and_then(|t| t.structured_content(&value));

                let text = match (&structured, value) {
                    (Some(structured), _) => serde_json::to_string(structured).unwrap_or_default(),
                    (None, serde_json::Value::String(s)) => s,
                    (None, other) => serde_json::to_string(&other).unwrap_or_default(),
                };
                let mut result = serde_json::json!({
                    "content": [{
                        "type": "text",
                        "text": text
                    }]
                });
                if let Some(structured) = structured {
                    result["structuredContent"] = structured;
                }
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    id: request.id.clone(),
                    result: Some(result),
                    error: None,
                }
            }
            // A tool that ran and refused is a tool execution error, reported
            // in the result with `isError: true`. The tools page lists "Input
            // validation errors (e.g., date in wrong format, value out of
            // range)" there, and says such errors "contain actionable feedback
            // that language models can use to self-correct and retry with
            // adjusted parameters". The text is the error as JSON, so the
            // machine-readable code and the suggested action reach the caller.
            // No `structuredContent`: it would have to conform to the tool's
            // `outputSchema`, and an error does not.
            Err(mcp_err) => Self::result_response(
                &request.id,
                serde_json::json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string(&mcp_err).unwrap_or_default()
                    }],
                    "isError": true
                }),
            ),
        }
    }

    /// A protocol error for a tool call that names no tool: JSON-RPC
    /// `-32602`, carrying the tool-level error in `data`.
    fn protocol_error(id: &serde_json::Value, error: McpError) -> JsonRpcResponse {
        Self::error_with(
            id,
            JsonRpcError {
                code: INVALID_PARAMS,
                message: error.message,
                data: Some(serde_json::json!({
                    "error_code": error.error_code,
                    "suggested_action": error.suggested_action
                })),
            },
        )
    }

    // ── Tool implementations ──────────────────────────────────────────────────
    //
    // Each function validates inputs via the tool's own `validate()` function
    // and dispatches to the underlying computation crates.

    /// Positions, ascendant and dignities for one moment and place.
    ///
    /// Extracted so `compute_vargas` divides the very chart
    /// `compute_natal_chart` returns. A varga computed by a second
    /// implementation could disagree with the D-1 it is derived from, and
    /// nothing would catch it — the two surfaces have no oracle in common.
    ///
    /// Returns the chart and the ayanamsha actually applied, in degrees.
    fn compute_sidereal_chart(
        julian_day: f64,
        latitude: f64,
        geo_longitude: f64,
        ayanamsha_name: Option<&str>,
        house_system: vedaksha_astro::houses::HouseSystem,
    ) -> Result<(vedaksha_astro::chart::ComputedChart, f64), McpError> {
        use vedaksha_ephem_core::analytical::AnalyticalProvider;
        use vedaksha_ephem_core::bodies::Body;
        use vedaksha_ephem_core::coordinates;
        use vedaksha_ephem_core::nutation;
        use vedaksha_ephem_core::obliquity;
        use vedaksha_ephem_core::sidereal_time;

        let provider = AnalyticalProvider;
        let jd = julian_day;

        // Compute positions for the 9 standard Jyotish bodies
        let bodies = [
            ("Sun", Body::Sun),
            ("Moon", Body::Moon),
            ("Mercury", Body::Mercury),
            ("Venus", Body::Venus),
            ("Mars", Body::Mars),
            ("Jupiter", Body::Jupiter),
            ("Saturn", Body::Saturn),
            ("MeanNode", Body::MeanNode),
            ("TrueNode", Body::TrueNode),
            ("TrueNodeOsculating", Body::TrueNodeOsculating),
        ];

        // Every body is wanted at the same instant, so use the batch entry
        // point: it builds the three central-difference frames once instead of
        // once per body, and shares one memoizing provider so the ELP/MPP02
        // lunar series pulled in by each light-time correction is evaluated per
        // timestamp rather than per body. Bit-identical to `apparent_position`
        // per body — asserted by `batch_matches_per_body_bit_for_bit`.
        let body_list: Vec<Body> = bodies.iter().map(|(_, body)| *body).collect();
        let computed = coordinates::apparent_positions(&provider, &body_list, jd);

        let mut planet_data: Vec<(String, f64, f64, f64, f64)> = Vec::new();
        for ((name, _), (_, result)) in bodies.iter().zip(computed) {
            let pos = result.map_err(|e| {
                McpError::computation_failed(&format!("Failed to compute {name}: {e}"))
            })?;
            planet_data.push((
                name.to_string(),
                pos.ecliptic.longitude.to_degrees(),
                pos.ecliptic.latitude.to_degrees(),
                pos.ecliptic.distance,
                pos.longitude_speed,
            ));
        }

        // Sidereal time → RAMC.
        //
        // Two time scales, deliberately: nutation and obliquity are dynamical
        // and take TT, while sidereal time is the Earth's *rotation* and takes
        // UT1 (`jd`). Passing `jd_tt` as the rotational argument — which this
        // did until the UT-vs-TT fix — adds ΔT worth of rotation instead of
        // removing it: 0.289° (17.3′) at today's ΔT ≈ 69 s, straight onto the
        // ascendant, the MC and all twelve cusps.
        let jd_tt = vedaksha_ephem_core::delta_t::ut1_to_tt(jd);
        let (dpsi, deps) = nutation::nutation(jd_tt);
        let eps_true = obliquity::true_obliquity(jd_tt, deps);
        let geo_lon_rad = geo_longitude * core::f64::consts::PI / 180.0;
        let last = sidereal_time::local_sidereal_time(jd, geo_lon_rad, dpsi, eps_true);
        let ramc_deg = last * 180.0 / core::f64::consts::PI;

        // Obliquity in degrees: the TRUE obliquity, the one the RAMC above was
        // built with. `compute_houses` takes the obliquity of the apparent equinox
        // of date; the mean one would leave the nutation in obliquity (up to about
        // 9 arcsec) in every cusp.
        let obliquity_deg = eps_true * 180.0 / core::f64::consts::PI;

        // Delegates to the engine's own parser so this surface cannot drift from
        // the systems the engine actually has. A name that Vedaksha 5 accepted
        // but that no longer names a system is refused with the engine's
        // disposition message, never silently remapped.
        let ayanamsha = match ayanamsha_name {
            Some(s) => {
                use std::str::FromStr as _;
                match vedaksha_astro::sidereal::Ayanamsha::from_str(s) {
                    Ok(vedaksha_astro::sidereal::Ayanamsha::Tropical) => None,
                    Ok(a) => Some(a),
                    Err(e) => {
                        return Err(McpError::invalid_parameter("ayanamsha", &e.to_string()));
                    }
                }
            }
            None => None, // Tropical default
        };

        let config = vedaksha_astro::chart::ChartConfig {
            house_system,
            ayanamsha,
            rulership_scheme: vedaksha_astro::dignity::RulershipScheme::Traditional,
            aspect_types: vedaksha_astro::aspects::AspectType::MAJOR.to_vec(),
            orb_factor: 1.0,
        };

        let chart = vedaksha_astro::chart::compute_chart(
            &planet_data,
            ramc_deg,
            latitude,
            obliquity_deg,
            jd,
            &config,
        );

        // Report the offset that was applied, not just the name that was asked
        // for. Every longitude, the ascendant, the MC and all twelve cusps below
        // have been rotated by this value; without it a sidereal caller cannot
        // check the rotation or convert back to tropical. `None` is tropical,
        // which is a zero rotation — the same number `true_ayanamsha_value`
        // returns for `Ayanamsha::Tropical`, which is what the wasm surface
        // passes. Uses the TRUE ayanamsha so this field always equals the
        // rotation `compute_chart` actually performed (see
        // `sidereal::true_ayanamsha_value`) — must stay identical to the wasm
        // path (`vedaksha-wasm/src/lib.rs`); `mcp_surface_parity` enforces it.
        let ayanamsha_value = ayanamsha.map_or(0.0, |a| {
            vedaksha_astro::sidereal::true_ayanamsha_value(a, jd)
        });

        Ok((chart, ayanamsha_value))
    }

    /// The house system a tool's `house_system` argument names; Placidus when
    /// it is absent. Shared by every tool that casts a chart from one.
    fn parse_house_system(
        name: Option<&str>,
    ) -> Result<vedaksha_astro::houses::HouseSystem, McpError> {
        use vedaksha_astro::houses::HouseSystem;
        match name {
            Some(s) => match s.to_lowercase().as_str() {
                "placidus" => Ok(HouseSystem::Placidus),
                "koch" => Ok(HouseSystem::Koch),
                "equal" => Ok(HouseSystem::Equal),
                "wholesign" | "whole_sign" => Ok(HouseSystem::WholeSign),
                "campanus" => Ok(HouseSystem::Campanus),
                "regiomontanus" => Ok(HouseSystem::Regiomontanus),
                "porphyry" => Ok(HouseSystem::Porphyry),
                "morinus" => Ok(HouseSystem::Morinus),
                "alcabitius" => Ok(HouseSystem::Alcabitius),
                "sripathi" => Ok(HouseSystem::Sripathi),
                _ => Err(McpError::invalid_parameter(
                    "house_system",
                    &format!("Unknown: {s}"),
                )),
            },
            None => Ok(HouseSystem::Placidus),
        }
    }

    fn call_compute_natal(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        let input: crate::tools::compute_natal::ComputeNatalInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_natal::validate(&input)?;

        let house_system = Self::parse_house_system(input.house_system.as_deref())?;

        let jd = input.julian_day;
        let (chart, ayanamsha_value) = Self::compute_sidereal_chart(
            jd,
            input.latitude,
            input.longitude,
            input.ayanamsha.as_deref(),
            house_system,
        )?;

        // Build output JSON
        let output = serde_json::json!({
            "planets": chart.planets,
            "houses": {
                "cusps": chart.houses.cusps,
                "asc": chart.houses.asc,
                "mc": chart.houses.mc,
                "system": format!("{:?}", chart.houses.system),
                "polar_fallback": chart.houses.polar_fallback,
            },
            "aspects": chart.aspects.iter().map(|a| serde_json::json!({
                "body1": a.body1_index,
                "body2": a.body2_index,
                "type": format!("{:?}", a.aspect_type),
                "orb": a.orb,
                "applying": a.motion == vedaksha_astro::aspects::AspectMotion::Applying,
                "strength": a.strength,
            })).collect::<Vec<_>>(),
            "true_ayanamsha_value": ayanamsha_value,
            "julian_day": jd,
            "config_summary": chart.config_summary,
        });

        Ok(output)
    }

    fn call_compute_dasha(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use crate::tools::compute_dasha::{ComputeDashaInput, DashaSystem};
        use vedaksha_vedic::dasha;

        let input: ComputeDashaInput = serde_json::from_value(args.clone())
            .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        let system = crate::tools::compute_dasha::validate(&input)?;

        // This tool performs no ephemeris computation of its own — every
        // graha position it uses (moon_longitude, or graha_signs for
        // Chara/Narayana) is caller-supplied, not derived here. That is NOT
        // the same as chart-independence: Chara/Narayana durations vary
        // with the supplied graha_signs (see dasha::chara's module doc).
        let levels = input.levels.unwrap_or(3).clamp(1, 5);
        let result = match system {
            DashaSystem::Vimshottari => {
                serde_json::to_value(dasha::vimshottari::compute_vimshottari(
                    input.moon_longitude.expect("validated above"),
                    input.birth_jd,
                    levels,
                ))
            }
            DashaSystem::Ashtottari => serde_json::to_value(dasha::ashtottari::compute_ashtottari(
                input.moon_longitude.expect("validated above"),
                input.birth_jd,
                levels,
            )),
            DashaSystem::Yogini => {
                let moon = input.moon_longitude.expect("validated above");
                // `rounds` and `until` are exclusive (validated above); with
                // neither, the first round only, as it always was.
                let tree = match (input.rounds, input.until) {
                    (Some(rounds), _) => {
                        dasha::yogini::compute_yogini_rounds(moon, input.birth_jd, levels, rounds)
                    }
                    (None, Some(until)) => {
                        dasha::yogini::compute_yogini_until(moon, input.birth_jd, levels, until)
                    }
                    (None, None) => dasha::yogini::compute_yogini(moon, input.birth_jd, levels),
                };
                serde_json::to_value(tree)
            }
            // `dasha::chara::compute_chara` and `dasha::narayana::compute_narayana`
            // take a 0-indexed lagna_sign, but this tool's schema documents
            // `lagna_sign` as 1-indexed (1 = Aries), matching `compute_natal_chart`'s
            // house-based convention. The `- 1` below is that conversion.
            // Shipping without it silently starts every Chara/Narayana sequence
            // one sign off from the true lagna -- exactly the defect that went
            // unnoticed from v2.4.0 through v8.0.0.
            DashaSystem::Chara => {
                // No conversion: `lagna_sign` is 0-indexed on this surface as of
                // v9, matching every other tool's `sign_index`. Through v8.1.0
                // it was 1-indexed here alone and converted at this point,
                // which is where the v2.4.0-to-v8.0.0 off-by-one lived. Removing
                // the conversion removes the defect class, not just the defect.
                let lagna = input.lagna_sign.expect("validated above");
                let positions = input
                    .graha_signs
                    .expect("validated above")
                    .into_graha_signs();
                // With `antardashas` each period carries its twelve (BPHS
                // 51.5 to 51.9, the library's defaults); without, exactly the
                // periods this tool has always served. The twelve mahadashas
                // are bit for bit the same either way.
                let periods: serde_json::Value = if input.antardashas == Some(true) {
                    serde_json::to_value(dasha::chara::compute_chara_with_antars(
                        lagna,
                        input.birth_jd,
                        positions,
                    ))
                } else {
                    serde_json::to_value(dasha::chara::compute_chara(
                        lagna,
                        input.birth_jd,
                        positions,
                    ))
                }
                .map_err(|e| McpError::computation_failed(&e.to_string()))?;
                // Wrapped in the same `{lagna_sign, periods}` envelope
                // Narayana returns. Through v8.1.0 Chara served a bare array
                // while Narayana served this object, for two systems that now
                // compute identically -- an asymmetry with no reason behind
                // it beyond the order the two were written. Unified here
                // because v9 is a breaking release and this is the only cheap
                // moment to do it.
                //
                // `lagna_sign` echoes the 0-indexed value, matching Narayana's
                // long-standing output and the `sign_index` convention every
                // other tool on this surface serves. Note it therefore differs
                // from the 1-indexed `lagna_sign` this tool ACCEPTS -- a
                // pre-existing cross-tool wart disclosed in
                // CHANGELOG-v8.0.0.md and deliberately not resolved here.
                Ok(serde_json::json!({
                    "lagna_sign": lagna,
                    "periods": periods,
                }))
            }
            DashaSystem::Narayana => {
                // No conversion: `lagna_sign` is 0-indexed on this surface as of
                // v9, matching every other tool's `sign_index`. Through v8.1.0
                // it was 1-indexed here alone and converted at this point,
                // which is where the v2.4.0-to-v8.0.0 off-by-one lived. Removing
                // the conversion removes the defect class, not just the defect.
                let lagna = input.lagna_sign.expect("validated above");
                let positions = input
                    .graha_signs
                    .expect("validated above")
                    .into_graha_signs();
                serde_json::to_value(dasha::narayana::compute_narayana(
                    lagna,
                    input.birth_jd,
                    positions,
                ))
            }
            DashaSystem::Sthira | DashaSystem::NiryanaShoola | DashaSystem::Maheshwara => {
                Self::jaimini_rashi_dasha(&input, system)
            }
        };

        result.map_err(|e| McpError::computation_failed(&e.to_string()))
    }

    /// Sthira, Niryana Shoola and Maheshwara, with the defaults of the vedic
    /// crate's dasha functions (their module docs grade every rule and name
    /// the options that exist). The three read the lagna and the grahas'
    /// longitudes: the atmakaraka, the Brahma graha and the strength tests'
    /// tie-breaks all need degrees within the sign.
    fn jaimini_rashi_dasha(
        input: &crate::tools::compute_dasha::ComputeDashaInput,
        system: crate::tools::compute_dasha::DashaSystem,
    ) -> Result<serde_json::Value, serde_json::Error> {
        use crate::tools::compute_dasha::DashaSystem;
        use vedaksha_vedic::dasha::maheshwara::{
            MaheshwaraOptions, compute_maheshwara, maheshwara_graha,
        };
        use vedaksha_vedic::dasha::rashi_strength::{JaiminiStrength, NatalPlacements};
        use vedaksha_vedic::dasha::shoola::{ShoolaOptions, compute_niryana_shoola};
        use vedaksha_vedic::dasha::sthira::{SthiraOptions, compute_sthira};
        use vedaksha_vedic::karaka::{KarakaInput, KarakaScheme, compute_karakas};

        /// Why there is no dasha, in words an agent can act on.
        const NO_BRAHMA: &str = "No Brahma graha in this chart. Jaimini 2.1.52 to 2.1.57 \
            (BPHS 46.170 to 173) name Brahma as the strong lord of the sixth, eighth or twelfth \
            rashi, in an odd rashi, behind the stronger of the lagna and its seventh, and the \
            sthira dasha starts from his rashi (2.3.4); in this chart the marks leave no graha. \
            The text names no other start. This is a property of the chart, not an error: it \
            is common, and a chart without a Brahma has no sthira dasha by the text.";

        let longitudes = input
            .graha_longitudes
            .expect("validated above")
            .into_array();
        // Only the lagna's sign is read; the middle of the sign stands in for
        // a longitude the tool is not given.
        let lagna_sign = input.lagna_sign.expect("validated above");
        let placements =
            NatalPlacements::from_longitudes(f64::from(lagna_sign) * 30.0 + 15.0, longitudes);
        let strength = JaiminiStrength::new(&placements);

        let scheme = match input.karaka_scheme.as_deref() {
            Some("8") => KarakaScheme::Eight,
            _ => KarakaScheme::Seven,
        };
        let atmakaraka = compute_karakas(&KarakaInput {
            sun: longitudes[0],
            moon: longitudes[1],
            mars: longitudes[2],
            mercury: longitudes[3],
            jupiter: longitudes[4],
            venus: longitudes[5],
            saturn: longitudes[6],
            rahu: Some(longitudes[7]),
            scheme,
        })[0]
            .planet;

        match system {
            DashaSystem::NiryanaShoola => serde_json::to_value(compute_niryana_shoola(
                &placements,
                input.birth_jd,
                &ShoolaOptions::default(),
                &strength,
            )),
            DashaSystem::Sthira => {
                match compute_sthira(
                    &placements,
                    atmakaraka,
                    input.birth_jd,
                    &SthiraOptions::default(),
                    &strength,
                ) {
                    Some(dasha) => {
                        let mut v = serde_json::to_value(dasha)?;
                        v["no_brahma"] = serde_json::Value::Bool(false);
                        Ok(v)
                    }
                    None => Ok(serde_json::json!({
                        "no_brahma": true,
                        "message": NO_BRAHMA,
                        "anchor_sign": null,
                        "brahma": null,
                        "direction": null,
                        "periods": [],
                    })),
                }
            }
            DashaSystem::Maheshwara => {
                let options = MaheshwaraOptions::default();
                if let Some(dasha) =
                    compute_maheshwara(&placements, atmakaraka, input.birth_jd, &options, &strength)
                {
                    let mut v = serde_json::to_value(dasha)?;
                    v["no_brahma"] = serde_json::Value::Bool(false);
                    Ok(v)
                } else {
                    // The Maheshwara graha does not depend on Brahma; only the
                    // sthira dasha its life span is read from does.
                    let graha = maheshwara_graha(&placements, atmakaraka, &strength, options.rules);
                    Ok(serde_json::json!({
                        "no_brahma": true,
                        "message": NO_BRAHMA,
                        "maheshwara": graha,
                        "rashi": placements.sign_of(graha),
                    }))
                }
            }
            DashaSystem::Vimshottari
            | DashaSystem::Ashtottari
            | DashaSystem::Yogini
            | DashaSystem::Chara
            | DashaSystem::Narayana => {
                unreachable!("call_compute_dasha sends only the Jaimini rashi dashas here")
            }
        }
    }

    fn call_compute_karakas(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::karaka::{KarakaInput, KarakaScheme};

        let input: crate::tools::compute_karakas::ComputeKarakasInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_karakas::validate(&input)?;

        let scheme = match input.scheme.as_deref().unwrap_or("7") {
            "8" => KarakaScheme::Eight,
            _ => KarakaScheme::Seven,
        };

        let karaka_input = KarakaInput {
            sun: input.sun,
            moon: input.moon,
            mars: input.mars,
            mercury: input.mercury,
            jupiter: input.jupiter,
            venus: input.venus,
            saturn: input.saturn,
            rahu: input.rahu,
            scheme,
        };

        let assignments = vedaksha_vedic::karaka::compute_karakas(&karaka_input);
        serde_json::to_value(&assignments).map_err(|e| McpError::computation_failed(&e.to_string()))
    }

    fn call_compute_combustion(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::combustion::{CombustionState, combustion_state};
        use vedaksha_vedic::graha::Graha;

        let input: crate::tools::compute_combustion::ComputeCombustionInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_combustion::validate(&input)?;

        let sun = input.sun;
        let sep = |lon: f64| -> f64 {
            let diff = (lon - sun).abs() % 360.0;
            if diff > 180.0 { 360.0 - diff } else { diff }
        };

        let results: Vec<serde_json::Value> = vec![
            (Graha::Moon, input.moon, false, "Moon"),
            (Graha::Mars, input.mars, input.mars_retrograde, "Mars"),
            (
                Graha::Mercury,
                input.mercury,
                input.mercury_retrograde,
                "Mercury",
            ),
            (
                Graha::Jupiter,
                input.jupiter,
                input.jupiter_retrograde,
                "Jupiter",
            ),
            (Graha::Venus, input.venus, input.venus_retrograde, "Venus"),
            (
                Graha::Saturn,
                input.saturn,
                input.saturn_retrograde,
                "Saturn",
            ),
        ]
        .into_iter()
        .map(|(planet, lon, retro, name)| {
            let state = combustion_state(planet, lon, sun, retro);
            let state_str = match state {
                CombustionState::None => "None",
                CombustionState::Combust => "Combust",
                CombustionState::DeeplyCombust => "DeeplyCombust",
            };
            serde_json::json!({
                "planet": name,
                "state": state_str,
                "degrees_from_sun": sep(lon),
            })
        })
        .collect();

        Ok(serde_json::json!(results))
    }

    fn call_compute_panchanga(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_astro::riseset::sun_equatorial_deg;
        use vedaksha_ephem_core::analytical::AnalyticalProvider;
        use vedaksha_vedic::muhurta::{Paksha, Weekday, compute_tithi};
        use vedaksha_vedic::nakshatra::Nakshatra;
        use vedaksha_vedic::panchanga::{compute_karana, compute_panchanga_yoga};

        let input: crate::tools::compute_panchanga::ComputePanchangaInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_panchanga::validate(&input)?;

        let tithi = compute_tithi(input.moon, input.sun);
        // `AnalyticalProvider` as a plain local — the pattern used at
        // server.rs:292, :868, :971 and :1092. There is no `Self::provider()`
        // accessor in this file; do not invent one.
        let provider = AnalyticalProvider;
        let sun_eq = |jd: f64| sun_equatorial_deg(&provider, jd);
        // ONE sunrise search for both the vara and the kalam windows:
        // `kalam_windows` returns the vara it derived internally, so there is
        // no second, separate `vara_at` call here repeating the same horizon
        // search. That mattered more when the search was a 5-minute scan and
        // still matters now that it is analytic (Meeus eq. 15.1, see
        // `vedaksha_astro::riseset`), because the ephemeris evaluation behind
        // it is the expensive part either way.
        let reckoning = vedaksha_vedic::muhurta::kalam_windows(
            input.jd,
            input.latitude,
            input.longitude,
            input.elevation_m,
            input.tz_offset_minutes,
            &sun_eq,
        );
        let (weekday, kalams) = (reckoning.vara, reckoning.windows);
        let nakshatra = Nakshatra::from_longitude(input.moon);
        let pada = Nakshatra::pada_from_longitude(input.moon);
        let yoga = compute_panchanga_yoga(input.sun, input.moon);
        let karana = compute_karana(input.moon, input.sun);

        let weekday_name = match weekday {
            Weekday::Sunday => "Sunday",
            Weekday::Monday => "Monday",
            Weekday::Tuesday => "Tuesday",
            Weekday::Wednesday => "Wednesday",
            Weekday::Thursday => "Thursday",
            Weekday::Friday => "Friday",
            Weekday::Saturday => "Saturday",
        };
        let paksha = match tithi.paksha() {
            Paksha::Shukla => "Shukla",
            Paksha::Krishna => "Krishna",
        };

        Ok(serde_json::json!({
            "tithi": {
                "number": tithi.number,
                "name": tithi.name,
                "paksha": paksha,
                "lord": tithi.lord(),
            },
            "vara": {
                "weekday": weekday_name,
                // How `weekday` was reckoned. `true` = from an actual local
                // sunrise (a vara). `false` = the civil-weekday fallback,
                // which is what the polar day/night produces and is a
                // DIFFERENT quantity — emitting it unflagged would be the
                // original UT-weekday defect surviving at high latitude.
                // Deliberately not inferable from `rahu_kalam`: those are
                // null in a third case (sunrise found, sunset not) where this
                // is still true. Key and semantics are mirrored exactly in
                // `vedaksha-wasm`'s `compute_panchanga`.
                "from_sunrise": reckoning.from_sunrise,
                "lord": weekday.lord(),
                "rahu_kalam_slot": weekday.rahu_kalam_slot(),
                "gulika_kalam_slot": weekday.gulika_kalam_slot(),
                "rahu_kalam": kalams.map(|(r, _)| serde_json::json!({
                    "start_jd": r.start_jd, "end_jd": r.end_jd
                })),
                "gulika_kalam": kalams.map(|(_, g)| serde_json::json!({
                    "start_jd": g.start_jd, "end_jd": g.end_jd
                })),
            },
            "nakshatra": {
                "index": nakshatra.index(),
                "name": nakshatra.name(),
                "pada": pada,
            },
            "yoga": {
                "index": yoga.index,
                "name": yoga.name,
                "remaining_degrees": yoga.remaining_degrees,
            },
            "karana": {
                "index": karana.index,
                "name": karana.name,
                "is_fixed": karana.is_fixed,
            },
        }))
    }

    fn call_compute_drishti(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::drishti::{AspectStrength, VedicPlanet, find_vedic_aspects};

        let input: crate::tools::compute_drishti::ComputeDrishtiInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_drishti::validate(&input)?;

        // Drishti is cast sign-to-sign, so the longitude only matters via its sign.
        // `validate` above pins every longitude to [0, 360), so the quotient is in
        // [0, 12) — the cast can neither truncate meaningfully nor lose a sign.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let sign = vedaksha_astro::dignity::sign_index;

        let placements = [
            (VedicPlanet::Sun, sign(input.sun)),
            (VedicPlanet::Moon, sign(input.moon)),
            (VedicPlanet::Mars, sign(input.mars)),
            (VedicPlanet::Mercury, sign(input.mercury)),
            (VedicPlanet::Jupiter, sign(input.jupiter)),
            (VedicPlanet::Venus, sign(input.venus)),
            (VedicPlanet::Saturn, sign(input.saturn)),
            (VedicPlanet::Rahu, sign(input.rahu)),
            (VedicPlanet::Ketu, sign(input.ketu)),
        ];

        let planet_name = |p: VedicPlanet| match p {
            VedicPlanet::Sun => "Sun",
            VedicPlanet::Moon => "Moon",
            VedicPlanet::Mars => "Mars",
            VedicPlanet::Mercury => "Mercury",
            VedicPlanet::Jupiter => "Jupiter",
            VedicPlanet::Venus => "Venus",
            VedicPlanet::Saturn => "Saturn",
            VedicPlanet::Rahu => "Rahu",
            VedicPlanet::Ketu => "Ketu",
        };

        let aspects: Vec<serde_json::Value> = find_vedic_aspects(&placements)
            .into_iter()
            .map(|a| {
                let strength = match a.strength {
                    AspectStrength::Full => "Full",
                    AspectStrength::ThreeQuarter => "ThreeQuarter",
                    AspectStrength::Half => "Half",
                    AspectStrength::Quarter => "Quarter",
                    AspectStrength::None => "None",
                };
                serde_json::json!({
                    "aspecting_planet": planet_name(a.aspecting_planet),
                    "aspecting_sign": a.aspecting_sign,
                    "aspected_sign": a.aspected_sign,
                    "strength": strength,
                    "houses_away": a.houses_away,
                })
            })
            .collect();

        Ok(serde_json::json!(aspects))
    }

    fn call_compute_bhavas(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::bhava::{
            compute_bhavas, is_dusthana, is_kendra, is_trikona, is_upachaya, planet_bhava,
        };

        let input: crate::tools::compute_bhavas::ComputeBhavasInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_bhavas::validate(&input)?;

        let chart = compute_bhavas(input.ascendant);

        let houses: Vec<serde_json::Value> = (1u8..=12)
            .map(|bhava| {
                serde_json::json!({
                    "bhava": bhava,
                    "sign": chart.house_signs[(bhava - 1) as usize],
                    "is_kendra": is_kendra(bhava),
                    "is_trikona": is_trikona(bhava),
                    "is_dusthana": is_dusthana(bhava),
                    "is_upachaya": is_upachaya(bhava),
                })
            })
            .collect();

        let placements: Vec<serde_json::Value> = input
            .planets
            .iter()
            .map(|(name, lon)| {
                // `validate` pins every supplied longitude to [0, 360), so the
                // quotient is in [0, 12) and the cast is exact.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let planet_sign = vedaksha_astro::dignity::sign_index(*lon);
                serde_json::json!({
                    "planet": name,
                    "sign": planet_sign,
                    "bhava": planet_bhava(planet_sign, &chart),
                })
            })
            .collect();

        Ok(serde_json::json!({
            "lagna_sign": chart.lagna_sign,
            "houses": houses,
            "planets": placements,
        }))
    }

    fn call_compute_synastry(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_astro::aspects::BodyPosition;
        use vedaksha_astro::synastry::find_synastry_aspects;

        let input: crate::tools::compute_synastry::ComputeSynastryInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        let (aspect_set, orb_factor) = crate::tools::compute_synastry::validate(&input)?;

        // `find_synastry_aspects` reads only `longitude`; the speed field is
        // never touched (no applying/separating determination is made for a
        // cross-chart aspect), so 0.0 is the absence of a value here, not an
        // assumed one. BTreeMap iteration is sorted, so the emitted order is
        // deterministic for a given input.
        let names_a: Vec<&str> = input.chart_a.keys().map(String::as_str).collect();
        let names_b: Vec<&str> = input.chart_b.keys().map(String::as_str).collect();
        let chart_a: Vec<BodyPosition> = input
            .chart_a
            .values()
            .map(|&longitude| BodyPosition {
                longitude,
                speed: 0.0,
            })
            .collect();
        let chart_b: Vec<BodyPosition> = input
            .chart_b
            .values()
            .map(|&longitude| BodyPosition {
                longitude,
                speed: 0.0,
            })
            .collect();

        let aspects: Vec<serde_json::Value> =
            find_synastry_aspects(&chart_a, &chart_b, aspect_set.types(), orb_factor)
                .into_iter()
                .map(|a| {
                    serde_json::json!({
                        "chart_a_planet": names_a[a.chart_a_body],
                        "chart_b_planet": names_b[a.chart_b_body],
                        "aspect_type": format!("{:?}", a.aspect_type),
                        "orb": a.orb,
                        "strength": a.strength,
                    })
                })
                .collect();

        Ok(serde_json::json!(aspects))
    }

    fn call_compute_composite(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_astro::composite::compute_composite;

        let input: crate::tools::compute_composite::ComputeCompositeInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_composite::validate(&input)?;

        // `validate` has established that the two maps carry exactly the same
        // keys, and BTreeMap iterates in sorted key order, so index i names the
        // same graha on both sides and all four slices are the same length —
        // which is what the engine's `assert_eq!` on the lengths demands.
        let names: Vec<&str> = input.chart_a.keys().map(String::as_str).collect();
        let lons_a: Vec<f64> = input.chart_a.values().map(|b| b.longitude).collect();
        let lons_b: Vec<f64> = input.chart_b.values().map(|b| b.longitude).collect();
        let speeds_a: Vec<f64> = input.chart_a.values().map(|b| b.speed).collect();
        let speeds_b: Vec<f64> = input.chart_b.values().map(|b| b.speed).collect();

        let positions: Vec<serde_json::Value> =
            compute_composite(&lons_a, &lons_b, &speeds_a, &speeds_b)
                .into_iter()
                .zip(names)
                .map(|(position, name)| {
                    serde_json::json!({
                        "planet": name,
                        "longitude": position.longitude,
                        "speed": position.speed,
                    })
                })
                .collect();

        Ok(serde_json::json!(positions))
    }

    fn call_compute_shadbala(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::shadbala::ShadbalaOptions;
        use vedaksha_vedic::shadbala_chart::{ChartShadbalaRequest, shadbala_for_chart};

        let input: crate::tools::compute_shadbala::ComputeShadbalaInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_shadbala::validate(&input)?;
        let house_system = Self::parse_house_system(input.house_system.as_deref())?;

        // The chart is the one compute_natal_chart casts for the same
        // arguments, so a strength can never disagree with the positions,
        // houses and cusps the caller sees there.
        let (chart, ayanamsha_value) = Self::compute_sidereal_chart(
            input.julian_day,
            input.latitude,
            input.longitude,
            Some(input.ayanamsha.as_str()),
            house_system,
        )?;

        // Defaults throughout: the verses' own readings. See
        // `vedaksha_vedic::shadbala` for each rule and the options that exist.
        let result = shadbala_for_chart(
            &ChartShadbalaRequest {
                chart: &chart,
                jd_ut: input.julian_day,
                latitude_deg: input.latitude,
                longitude_deg: input.longitude,
                elevation_m: input.elevation_m,
                tz_offset_minutes: input.tz_offset_minutes,
                ayanamsha_deg: ayanamsha_value,
            },
            &ShadbalaOptions::default(),
        )
        .map_err(|e| McpError::computation_failed(&e.to_string()))?;

        Ok(serde_json::json!({
            "julian_day": input.julian_day,
            "true_ayanamsha_value": ayanamsha_value,
            "house_system": format!("{:?}", chart.houses.system),
            "polar_fallback": chart.houses.polar_fallback,
            "moment": result.moment,
            "cusps": result.cusps,
            "planets": result.planets,
        }))
    }

    fn call_compute_ashtakavarga(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::ashtakavarga::{
            BhinnaAshtakavargaInput, bhinna_ashtakavarga, sarvashtakavarga,
        };

        let input: crate::tools::compute_ashtakavarga::ComputeAshtakavargaInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_ashtakavarga::validate(&input)?;

        let av_input = BhinnaAshtakavargaInput {
            sun: input.sun,
            moon: input.moon,
            mars: input.mars,
            mercury: input.mercury,
            jupiter: input.jupiter,
            venus: input.venus,
            saturn: input.saturn,
            lagna: input.lagna,
        };

        let tables = bhinna_ashtakavarga(&av_input);
        let sarva = sarvashtakavarga(&tables);

        serde_json::to_value(serde_json::json!({
            "tables": tables,
            "sarvashtakavarga": sarva,
        }))
        .map_err(|e| McpError::computation_failed(&e.to_string()))
    }

    fn call_compute_gochara(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_vedic::gochara::{
            SchoolProfile, TransitPositions, VedhaTable, apply_vedha_exemptions, compute_gochara,
        };

        let input: crate::tools::compute_gochara::ComputeGocharaInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_gochara::validate(&input)?;

        let table = match input.vedha_table.as_deref().unwrap_or("Phaladeepika26") {
            "Phaladeepika26" => VedhaTable::Phaladeepika26,
            other => {
                return Err(McpError::invalid_parameter(
                    "vedha_table",
                    &format!("unknown table '{other}'"),
                ));
            }
        };
        let school = match input.school.as_deref().unwrap_or("Geometry") {
            "Geometry" => SchoolProfile::Geometry,
            "Parashari" => SchoolProfile::Parashari,
            other => {
                return Err(McpError::invalid_parameter(
                    "school",
                    &format!("unknown school '{other}'"),
                ));
            }
        };

        let transits = TransitPositions {
            sun: input.sun,
            moon: input.moon,
            mars: input.mars,
            mercury: input.mercury,
            jupiter: input.jupiter,
            venus: input.venus,
            saturn: input.saturn,
        };

        let mut entries = compute_gochara(&transits, input.natal_reference_sign, table);
        for entry in &mut entries {
            apply_vedha_exemptions(entry, school);
        }

        serde_json::to_value(serde_json::json!({ "entries": entries }))
            .map_err(|e| McpError::computation_failed(&e.to_string()))
    }

    fn call_compute_vargas(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        let input: crate::tools::compute_vargas::ComputeVargasInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_vargas::validate(&input)?;

        use vedaksha_vedic::varga::{VargaTradition, varga_sign_with_tradition};

        let tradition = match input.tradition.as_deref() {
            Some("element") => VargaTradition::Element,
            _ => VargaTradition::Modality,
        };
        let tradition_name = match tradition {
            VargaTradition::Element => "element",
            VargaTradition::Modality => "modality",
        };

        // Resolve the division codes once, before any ephemeris work: an
        // unknown code should cost the caller an error, not a chart.
        //
        // A division named twice, by code or by alias, is answered once, at its
        // first position and under the spelling it first had. `validate` has
        // already refused any string that names no varga, so the list holds
        // at most one entry per varga.
        let divisions = crate::tools::compute_vargas::resolve_divisions(&input.divisions)?;

        // A bare longitude names no graha, so it has no dignity, and there is
        // no lagna to count a bhava from. It gets the same envelope with those
        // three absent rather than a different shape.
        if let Some(planet_lon) = input.planet_longitude {
            let vargas: Vec<serde_json::Value> = divisions
                .iter()
                .map(|(name, varga)| {
                    serde_json::json!({
                        "division": name,
                        "placements": [{
                            "rashi_longitude": planet_lon,
                            "varga_sign": varga_sign_with_tradition(planet_lon, *varga, tradition),
                        }],
                    })
                })
                .collect();
            return Ok(serde_json::json!({
                "julian_day": input.julian_day,
                "true_ayanamsha_value": 0.0,
                "tradition": tradition_name,
                "vargas": vargas,
            }));
        }

        // The documented path, which returned a stub through v7.3.1.
        //
        // Positions and the ascendant come from the same chart routine
        // compute_natal_chart uses, not a second implementation of it, so a
        // varga can never disagree with the D-1 it is derived from.
        // Whole-sign: a varga needs the ascendant's longitude, and nothing
        // about the D-1 cusps. Whole-sign is also the system the bhava counting
        // below assumes.
        let (chart, ayanamsha_value) = Self::compute_sidereal_chart(
            input.julian_day,
            input.latitude,
            input.longitude,
            input.ayanamsha.as_deref(),
            vedaksha_astro::houses::HouseSystem::WholeSign,
        )?;

        let vargas: Vec<serde_json::Value> = divisions
            .iter()
            .map(|(name, varga)| {
                let lagna_sign = varga_sign_with_tradition(chart.houses.asc, *varga, tradition);
                let placements: Vec<serde_json::Value> = chart
                    .planets
                    .iter()
                    .map(|planet| {
                        let varga_sign =
                            varga_sign_with_tradition(planet.longitude, *varga, tradition);
                        // Whole-sign bhavas counted from the varga lagna: the
                        // sign holding the lagna is the 1st, the next the 2nd.
                        let bhava = (varga_sign + 12 - lagna_sign) % 12 + 1;
                        let dignity = vedaksha_astro::chart::name_to_dignity_planet(&planet.name)
                            .map(|p| {
                                format!(
                                    "{:?}",
                                    vedaksha_astro::dignity::dignity_of(
                                        p,
                                        vedaksha_astro::dignity::Sign::from_index(varga_sign),
                                        vedaksha_astro::dignity::RulershipScheme::Traditional,
                                    )
                                )
                            });
                        let mut out = serde_json::json!({
                            "planet": planet.name,
                            "rashi_longitude": planet.longitude,
                            "varga_sign": varga_sign,
                            "bhava": bhava,
                        });
                        // Absent, not null: Rahu and Ketu have no essential
                        // dignity, and saying "none" would read as a value.
                        if let Some(dignity) = dignity {
                            out["dignity"] = serde_json::Value::String(dignity);
                        }
                        out
                    })
                    .collect();
                serde_json::json!({
                    "division": name,
                    "lagna_sign": lagna_sign,
                    "placements": placements,
                })
            })
            .collect();

        Ok(serde_json::json!({
            "julian_day": input.julian_day,
            "true_ayanamsha_value": ayanamsha_value,
            "tradition": tradition_name,
            "vargas": vargas,
        }))
    }

    fn call_compute_transit(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_ephem_core::analytical::AnalyticalProvider;
        use vedaksha_ephem_core::bodies::Body;
        use vedaksha_ephem_core::coordinates;

        let input: crate::tools::compute_transit::ComputeTransitInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::compute_transit::validate(&input)?;

        let provider = AnalyticalProvider;

        // 9 standard Jyotish bodies
        let bodies = [
            ("Sun", Body::Sun),
            ("Moon", Body::Moon),
            ("Mercury", Body::Mercury),
            ("Venus", Body::Venus),
            ("Mars", Body::Mars),
            ("Jupiter", Body::Jupiter),
            ("Saturn", Body::Saturn),
            ("MeanNode", Body::MeanNode),
            ("TrueNode", Body::TrueNode),
            ("TrueNodeOsculating", Body::TrueNodeOsculating),
        ];

        // Both sweeps below want every body at one shared instant, so each goes
        // through the batch entry point: frames built once per instant instead
        // of once per body, and a memoizing provider shared across the set.
        // Bit-identical to per-body `apparent_position` — asserted by
        // `batch_matches_per_body_bit_for_bit`.
        let body_list: Vec<Body> = bodies.iter().map(|(_, body)| *body).collect();

        // Compute natal positions
        let natal_computed = coordinates::apparent_positions(&provider, &body_list, input.natal_jd);
        let mut natal_positions: Vec<serde_json::Value> = Vec::new();
        for ((name, _), (_, result)) in bodies.iter().zip(natal_computed) {
            let pos =
                result.map_err(|e| McpError::computation_failed(&format!("Natal {name}: {e}")))?;
            natal_positions.push(serde_json::json!({
                "name": name,
                "longitude": pos.ecliptic.longitude.to_degrees(),
                "latitude": pos.ecliptic.latitude.to_degrees(),
                "distance": pos.ecliptic.distance,
                "speed": pos.longitude_speed,
            }));
        }

        // Compute transit positions
        let transit_computed =
            coordinates::apparent_positions(&provider, &body_list, input.transit_jd);
        let mut transit_positions: Vec<serde_json::Value> = Vec::new();
        for ((name, _), (_, result)) in bodies.iter().zip(transit_computed) {
            let pos = result
                .map_err(|e| McpError::computation_failed(&format!("Transit {name}: {e}")))?;
            transit_positions.push(serde_json::json!({
                "name": name,
                "longitude": pos.ecliptic.longitude.to_degrees(),
                "latitude": pos.ecliptic.latitude.to_degrees(),
                "distance": pos.ecliptic.distance,
                "speed": pos.longitude_speed,
            }));
        }

        // Compute transit-to-natal aspects using major aspect angles
        let major_aspects: &[(&str, f64)] = &[
            ("Conjunction", 0.0),
            ("Sextile", 60.0),
            ("Square", 90.0),
            ("Trine", 120.0),
            ("Opposition", 180.0),
        ];
        let max_orb = 1.0_f64;

        let mut aspects: Vec<serde_json::Value> = Vec::new();
        for (ti, t_pos) in transit_positions.iter().enumerate() {
            let t_lon = t_pos["longitude"].as_f64().unwrap_or(0.0);
            for (ni, n_pos) in natal_positions.iter().enumerate() {
                let n_lon = n_pos["longitude"].as_f64().unwrap_or(0.0);
                let raw_diff = ((t_lon - n_lon) % 360.0 + 360.0) % 360.0;
                let sep = if raw_diff > 180.0 {
                    360.0 - raw_diff
                } else {
                    raw_diff
                };
                for (aspect_name, aspect_angle) in major_aspects {
                    let orb = (sep - aspect_angle).abs();
                    if orb <= max_orb {
                        let t_speed = t_pos["speed"].as_f64().unwrap_or(0.0);
                        let applying = crate::tools::compute_transit::aspect_is_applying(
                            t_lon,
                            n_lon,
                            *aspect_angle,
                            t_speed,
                        );
                        aspects.push(serde_json::json!({
                            "transit_body": t_pos["name"],
                            "transit_body_index": ti,
                            "natal_body": n_pos["name"],
                            "natal_body_index": ni,
                            "aspect_type": aspect_name,
                            "aspect_angle": aspect_angle,
                            "orb": orb,
                            "applying": applying,
                        }));
                    }
                }
            }
        }

        Ok(serde_json::json!({
            "natal_jd": input.natal_jd,
            "transit_jd": input.transit_jd,
            "natal_positions": natal_positions,
            "transit_positions": transit_positions,
            "transit_natal_aspects": aspects,
        }))
    }

    fn call_search_transits(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_ephem_core::analytical::AnalyticalProvider;
        use vedaksha_ephem_core::bodies::Body;
        use vedaksha_ephem_core::coordinates;

        let input: crate::tools::search_transits::SearchTransitsInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::search_transits::validate(&input)?;

        let provider = AnalyticalProvider;

        // Map body name strings to (name, Body) pairs for use with AnalyticalProvider.
        let all_bodies: &[(&str, Body)] = &SEARCH_TRANSIT_BODIES;

        // Determine which bodies to track.
        //
        // A body named twice is scanned once, at its first position: each entry
        // costs a full scan of the window and a second one finds the same
        // events again.
        let transiting_bodies: Vec<(String, usize)> = if let Some(ref requested) = input.bodies {
            let mut seen = [false; SEARCH_TRANSIT_BODIES.len()];
            requested
                .iter()
                .filter_map(|req_name| {
                    all_bodies
                        .iter()
                        .position(|(n, _)| n.eq_ignore_ascii_case(req_name))
                })
                .filter(|&idx| !std::mem::replace(&mut seen[idx], true))
                .map(|idx| (all_bodies[idx].0.to_owned(), idx))
                .collect()
        } else {
            all_bodies
                .iter()
                .enumerate()
                .map(|(idx, (name, _))| ((*name).to_owned(), idx))
                .collect()
        };

        // Map aspect name strings to (name, angle) pairs.
        let all_aspects: &[(&str, f64)] = &[
            ("Conjunction", 0.0),
            ("Sextile", 60.0),
            ("Square", 90.0),
            ("Trine", 120.0),
            ("Opposition", 180.0),
        ];

        let aspect_types: Vec<(String, f64)> = if let Some(ref requested) = input.aspects {
            // Deduplicated like the bodies above: a repeated aspect name would
            // multiply the scan and report every event again.
            let mut seen = vec![false; all_aspects.len()];
            requested
                .iter()
                .filter_map(|req_name| {
                    all_aspects
                        .iter()
                        .position(|(n, _)| n.eq_ignore_ascii_case(req_name))
                })
                .filter(|&idx| !std::mem::replace(&mut seen[idx], true))
                .map(|idx| (all_aspects[idx].0.to_owned(), all_aspects[idx].1))
                .collect()
        } else {
            all_aspects
                .iter()
                .map(|(n, a)| ((*n).to_owned(), *a))
                .collect()
        };

        let max_orb = input.max_orb.unwrap_or(1.0);

        // Build the search config for vedaksha_astro::transits.
        let config = vedaksha_astro::transits::TransitSearchConfig {
            natal_positions: input
                .natal_positions
                .iter()
                .map(|p| (p.name.clone(), p.longitude))
                .collect(),
            start_jd: input.start_jd,
            end_jd: input.end_jd,
            transiting_bodies,
            aspect_types,
            max_orb,
            step_size: 1.0, // 1-day coarse step; bisection refines to sub-minute precision
        };

        // Closure: look up body longitude from AnalyticalProvider by index.
        //
        // Position only. `search_transits` takes longitude and nothing else —
        // its `applying` flag is read from successive orbs, not from a speed,
        // and is true for every event it returns — so skip the two extra
        // half-day evaluations that `apparent_position`'s central-difference
        // `longitude_speed` needs and use `ecliptic_position` (≈3× cheaper per
        // step). Same reasoning, and the same call, as `call_search_muhurta`
        // below; the returned `.longitude` is the identical value
        // `apparent_position` would have put in `.ecliptic.longitude`.
        //
        // The Moon and the Sun come from interpolated walks over the span, a
        // day either side for the coarse step's first and last brackets. The
        // bisection below stops at 1e-8 day, and the walk moves a Moon
        // crossing by under 0.1 ms, so an event moves by under a millisecond.
        // The planets are not walked; see `vedaksha_vedic::walked`.
        // Validation bounds the span's length, not its order; a reversed span
        // must reach the scan, which finds nothing in it, and not the walk's
        // assert.
        let (lo, hi) = (
            input.start_jd.min(input.end_jd),
            input.start_jd.max(input.end_jd),
        );
        let sky = vedaksha_vedic::walked::WalkedSky::new(&provider, lo - 1.0, hi + 1.0);
        let get_longitude = |body_idx: usize, jd: f64| -> Option<f64> {
            match all_bodies.get(body_idx)? {
                (_, Body::Moon) => sky.moon_longitude(jd),
                (_, Body::Sun) => sky.sun_longitude(jd),
                (_, body) => coordinates::ecliptic_position(&provider, *body, jd)
                    .ok()
                    .map(|pos| pos.longitude.to_degrees()),
            }
        };

        let events = vedaksha_astro::transits::search_transits(&config, &get_longitude);

        let events_json: Vec<serde_json::Value> = events
            .iter()
            .map(|e| {
                serde_json::json!({
                    "transiting_body": e.transiting_body,
                    "natal_body": e.natal_body,
                    "aspect_type": e.aspect_type,
                    "exact_jd": e.exact_jd,
                    "applying": e.applying,
                    "exact_orb": e.exact_orb,
                })
            })
            .collect();

        Ok(serde_json::json!({
            "start_jd": input.start_jd,
            "end_jd": input.end_jd,
            "max_orb": max_orb,
            "event_count": events_json.len(),
            "events": events_json,
        }))
    }

    fn call_search_muhurta(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_astro::sidereal::Ayanamsha;
        use vedaksha_ephem_core::analytical::AnalyticalProvider;
        use vedaksha_vedic::walked::WalkedSky;

        let input: crate::tools::search_muhurta::SearchMuhurtaInput =
            serde_json::from_value(args.clone())
                .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::search_muhurta::validate(&input)?;

        let min_quality = input.min_quality.unwrap_or(0.5);

        // The Moon and the Sun over the window, from interpolated walks: the
        // scan, the sunrises that bound each vara, and the tithi and
        // nakshatra ends of the reported windows all read the same few days.
        // The span runs a day before the window, for the sunrise that begins
        // the first vara, and two after it, for an end that falls past the
        // window; a read outside it falls back to the direct pipeline.
        // Validation bounds the span's length, not its order; a reversed span
        // must reach the scan, which finds nothing in it, and not the walk's
        // assert.
        let (lo, hi) = (
            input.start_jd.min(input.end_jd),
            input.start_jd.max(input.end_jd),
        );
        let sky = WalkedSky::new(&AnalyticalProvider, lo - 1.0, hi + 2.0);

        // Muhurta needs sidereal Sun and Moon longitudes (Lahiri ayanamsha),
        // using the TRUE ayanamsha (mean + nutation-in-longitude) so the
        // quality scoring and nakshatra-boundary refinement below are rotated
        // consistently with the nutation already present in the tropical
        // positions.
        let ayanamsha = Ayanamsha::IndianOfficial;
        let get_moon_sidereal = |jd: f64| sky.moon_sidereal_longitude(ayanamsha, jd);
        let get_sun_sidereal = |jd: f64| sky.sun_sidereal_longitude(ayanamsha, jd);

        // `tz_offset_minutes` (default 0/UT) names the vara's weekday only —
        // the sunrise instant that bounds the vara depends only on
        // latitude/longitude and is unaffected by this offset.
        let tz_offset_minutes = input.tz_offset_minutes.unwrap_or(0);
        // `elevation_m` (default 0/sea level) DOES change which sunrise bounds
        // each candidate's vara, unlike `tz_offset_minutes` above: the horizon
        // dip moves sunrise, and a candidate whose vara flips also has its
        // `quality_score` shift by the weekday term. It is threaded through
        // for the same reason `compute_panchanga` takes it — so that the two
        // tools, given the same observer, cannot report different weekdays for
        // the same instant.
        let elevation_m = input.elevation_m.unwrap_or(0.0);
        let sun_eq = |jd: f64| sky.sun_equatorial(jd);
        let mut assessments = vedaksha_vedic::muhurta::search_muhurta(
            input.start_jd,
            input.end_jd,
            input.latitude,
            input.longitude,
            elevation_m,
            tz_offset_minutes,
            &get_moon_sidereal,
            &get_sun_sidereal,
            &sun_eq,
            min_quality,
        );

        // Enrich the reported windows with exact tithi and nakshatra ending
        // times, which need the rates as well. The walk's rate is the
        // derivative of its interpolant; the refinement uses it only to steer
        // and runs to Julian Day resolution, so the ends agree with the direct
        // pipeline's to 0.1 ms (see `vedaksha_vedic::walked`).
        let moon_and_sun = |jd: f64| sky.moon_and_sun(jd);
        let moon_sid_speed = |jd: f64| sky.moon_sidereal_longitude_rate(ayanamsha, jd);
        for a in &mut assessments {
            a.tithi_end_jd = vedaksha_vedic::muhurta::compute_tithi_end(a.jd, &moon_and_sun);
            a.nakshatra_end_jd =
                vedaksha_vedic::muhurta::compute_nakshatra_end(a.jd, &moon_sid_speed);
        }

        let results_json: Vec<serde_json::Value> = assessments
            .iter()
            .map(|a| {
                serde_json::json!({
                    "jd": a.jd,
                    "nakshatra": a.nakshatra.name(),
                    "tithi_number": a.tithi.number,
                    "tithi_name": a.tithi.name,
                    "tithi_end_jd": a.tithi_end_jd,
                    "nakshatra_end_jd": a.nakshatra_end_jd,
                    "weekday": format!("{:?}", a.weekday),
                    "quality_score": a.quality_score,
                    "factors": a.factors,
                })
            })
            .collect();

        Ok(serde_json::json!({
            "start_jd": input.start_jd,
            "end_jd": input.end_jd,
            "latitude": input.latitude,
            "longitude": input.longitude,
            // Echoed alongside the other two observer coordinates it now sits
            // with. A caller comparing this tool's `weekday` against
            // `compute_panchanga`'s can otherwise not see which horizon this
            // answer was computed on, which is the whole reason the two could
            // disagree. `search_muhurta` has no `vedaksha-wasm` twin, so this
            // key has no mirror to keep in sync.
            "elevation_m": elevation_m,
            "min_quality": min_quality,
            "result_count": results_json.len(),
            "results": results_json,
        }))
    }

    fn call_emit_graph(args: &serde_json::Value) -> Result<serde_json::Value, McpError> {
        use vedaksha_graph::emitters::GraphEmitter;

        let input: crate::tools::emit_graph::EmitGraphInput = serde_json::from_value(args.clone())
            .map_err(|e| McpError::invalid_parameter("arguments", &e.to_string()))?;
        crate::tools::emit_graph::validate(&input)?;

        // Two accepted shapes. A ChartGraph passes straight through; the output
        // of `compute_natal_chart` is converted here. Before v5.0.1 only the
        // first worked while the schema documented the second, so the
        // documented call failed with `missing field 'nodes'`.
        let graph: vedaksha_graph::ChartGraph = if input.chart_json.get("nodes").is_some() {
            serde_json::from_value(input.chart_json)
                .map_err(|e| McpError::invalid_parameter("chart_json", &e.to_string()))?
        } else {
            let chart =
                crate::tools::emit_graph::computed_chart_from_tool_output(&input.chart_json)
                    .map_err(|e| {
                        McpError::invalid_parameter(
                            "chart_json",
                            &format!("not a ChartGraph (no `nodes`) and not a computed chart: {e}"),
                        )
                    })?;
            // A chart result records neither the observer nor, reliably, the
            // instant. Rather than default them to zero — which would put a
            // fabricated observer into the emitted graph — require them.
            let (Some(latitude), Some(longitude)) = (input.latitude, input.longitude) else {
                return Err(McpError::invalid_parameter(
                    "latitude",
                    "building a graph from a computed chart needs `latitude` and \
                     `longitude`: the chart does not record where it was cast, and the \
                     graph's Chart node does. Pass the same values used to compute it.",
                ));
            };
            // `unwrap_or(f64::NAN)` here through v7.1.1. serde_json renders a
            // non-finite float as `null`, so a chart_json without a
            // `julian_day` produced a Chart node with `"julian_day": null` and
            // no error — the same fabricated-observer problem the latitude and
            // longitude requirement just above exists to prevent.
            let julian_day = input
                .chart_json
                .get("julian_day")
                .and_then(serde_json::Value::as_f64)
                .filter(|jd| jd.is_finite())
                .ok_or_else(|| {
                    McpError::invalid_parameter(
                        "chart_json",
                        "building a graph from a computed chart needs a finite \
                         `julian_day` in that chart: the graph's Chart node records \
                         the instant, and it cannot be invented.",
                    )
                })?;
            let classification = match input.classification.as_deref() {
                Some("identified") => vedaksha_graph::DataClassification::Identified,
                Some("pseudonymized") => vedaksha_graph::DataClassification::Pseudonymized,
                _ => vedaksha_graph::DataClassification::Anonymous,
            };
            // A planet whose sign_index is not a sign has no PlacedIn edge to
            // draw. The plain converter leaves it out and the graph looks
            // complete, so the refusing variant is used here.
            vedaksha_graph::from_chart::try_chart_to_graph(
                &chart,
                julian_day,
                latitude,
                longitude,
                vedaksha_astro::dignity::RulershipScheme::Traditional,
                classification,
            )
            .map_err(|e| McpError::invalid_parameter("chart_json", &e))?
        };

        // Emit using the requested format (validate() already normalises case,
        // but validate() doesn't mutate, so normalise here as well).
        let fmt = input.format.trim().to_lowercase();
        let output = match fmt.as_str() {
            "cypher" => vedaksha_graph::emitters::cypher::CypherEmitter.emit(&graph),
            "surreal" => vedaksha_graph::emitters::surreal::SurrealEmitter.emit(&graph),
            "jsonld" => vedaksha_graph::emitters::jsonld::JsonLdEmitter.emit(&graph),
            "json" => vedaksha_graph::emitters::json_graph::JsonGraphEmitter.emit(&graph),
            "embedding" => {
                vedaksha_graph::emitters::embedding_text::EmbeddingTextEmitter.emit(&graph)
            }
            _ => Err(format!("Unknown format: {fmt}")),
        };

        match output {
            Ok(text) => Ok(serde_json::Value::String(text)),
            Err(e) => Err(McpError::computation_failed(&e)),
        }
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    fn error_response(id: &serde_json::Value, code: i32, message: &str) -> JsonRpcResponse {
        Self::error_with(
            id,
            JsonRpcError {
                code,
                message: message.into(),
                data: None,
            },
        )
    }

    fn error_with(id: &serde_json::Value, error: JsonRpcError) -> JsonRpcResponse {
        JsonRpcResponse {
            jsonrpc: "2.0".into(),
            id: id.clone(),
            result: None,
            error: Some(error),
        }
    }

    fn result_response(id: &serde_json::Value, result: serde_json::Value) -> JsonRpcResponse {
        JsonRpcResponse {
            jsonrpc: "2.0".into(),
            id: id.clone(),
            result: Some(result),
            error: None,
        }
    }

    fn method_not_found(request: &JsonRpcRequest) -> JsonRpcResponse {
        Self::error_response(
            &request.id,
            METHOD_NOT_FOUND,
            &format!("Method not found: {}", request.method),
        )
    }
}

/// The server's identity, as `initialize` and every modern result report it.
fn server_info() -> serde_json::Value {
    serde_json::json!({
        "name": "vedaksha-mcp",
        "version": env!("CARGO_PKG_VERSION"),
    })
}

/// Parse a raw message as a JSON-RPC request. A notification has no `id`, so
/// it fails here too.
fn parse_request(request_json: &str) -> Result<JsonRpcRequest, serde_json::Error> {
    serde_json::from_str(request_json)
}

/// The response to a message that did not parse. There is no `id` to echo.
fn parse_error_response(error: &serde_json::Error) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".into(),
        id: serde_json::Value::Null,
        result: None,
        error: Some(JsonRpcError {
            code: PARSE_ERROR,
            message: format!("Parse error: {error}"),
            data: None,
        }),
    }
}

/// The `UnsupportedProtocolVersionError` for a request naming `requested`,
/// listing every revision served.
fn unsupported_version_error(requested: &str) -> JsonRpcError {
    JsonRpcError {
        code: UNSUPPORTED_PROTOCOL_VERSION,
        message: "Unsupported protocol version".into(),
        data: Some(serde_json::json!({
            "supported": protocol::supported_versions(),
            "requested": requested,
        })),
    }
}

/// `HeaderMismatch` carrying `why`.
fn header_mismatch(why: &str) -> JsonRpcError {
    JsonRpcError {
        code: HEADER_MISMATCH,
        message: format!("Header mismatch: {why}"),
        data: None,
    }
}

/// Apply the header rules of the Streamable HTTP transport to a parsed
/// request; `Some(error)` means refuse it with `400`. See
/// [`McpServer::handle_http`] for the rules.
fn check_http_headers(request: &JsonRpcRequest, headers: &HttpHeaders<'_>) -> Option<JsonRpcError> {
    // `initialize` opens the legacy era whatever its `_meta` says, as it does
    // in `dispatch`, so the header rules must not treat it as modern.
    let marker = request
        .params
        .as_ref()
        .and_then(protocol::modern_marker)
        .filter(|_| request.method != "initialize");
    let Some(version) = marker else {
        // A legacy request. `initialize` lands here and never carries the
        // header; a later request carries the revision it negotiated.
        let sent = headers.protocol_version?;
        return if protocol::LEGACY_VERSIONS.contains(&sent) {
            None
        } else if protocol::MODERN_VERSIONS.contains(&sent) {
            Some(header_mismatch(&format!(
                "MCP-Protocol-Version '{sent}' names a revision whose requests carry \
                 _meta {}, and this request does not",
                protocol::META_PROTOCOL_VERSION
            )))
        } else {
            Some(unsupported_version_error(sent))
        };
    };

    // A legacy revision named in `_meta` is served as that revision serves
    // it (see `dispatch`), so it needs none of the modern-only headers. A
    // header it does send must still agree with the body, which is the rule
    // the transport states for a version declared in `_meta`.
    if protocol::names_legacy_version(version) {
        return match (headers.protocol_version, version.as_str()) {
            (Some(sent), Some(named)) if sent != named => Some(header_mismatch(&format!(
                "MCP-Protocol-Version '{sent}' does not match _meta {} in the body",
                protocol::META_PROTOCOL_VERSION
            ))),
            _ => None,
        };
    }
    // An unsupported revision is answered -32022 before its headers are
    // judged: the header rules are this revision's, a later one may differ,
    // and -32022 is the answer the spec tells a client to recover from.
    if let Some(v) = version.as_str()
        && !protocol::MODERN_VERSIONS.contains(&v)
    {
        return Some(unsupported_version_error(v));
    }
    let Some(sent) = headers.protocol_version else {
        return Some(header_mismatch("MCP-Protocol-Version header is required"));
    };
    if version.as_str() != Some(sent) {
        return Some(header_mismatch(&format!(
            "MCP-Protocol-Version '{sent}' does not match _meta {} in the body",
            protocol::META_PROTOCOL_VERSION
        )));
    }
    match headers.mcp_method {
        None => return Some(header_mismatch("Mcp-Method header is required")),
        Some(sent) if sent != request.method => {
            return Some(header_mismatch(&format!(
                "Mcp-Method '{sent}' does not match body method '{}'",
                request.method
            )));
        }
        Some(_) => {}
    }
    if request.method == "tools/call" {
        let body_name = request
            .params
            .as_ref()
            .and_then(|p| p.get("name"))
            .and_then(serde_json::Value::as_str);
        let Some(sent) = headers.mcp_name else {
            return Some(header_mismatch(
                "Mcp-Name header is required for tools/call",
            ));
        };
        // The sentinel is decoded before the comparison, as the transport
        // requires; a payload that does not decode cannot match anything.
        let decoded = protocol::decode_header_value(sent);
        if decoded.as_deref() != body_name {
            return Some(header_mismatch(&format!(
                "Mcp-Name '{sent}' does not match body name '{}'",
                body_name.unwrap_or("")
            )));
        }
    }
    None
}

impl Default for McpServer {
    fn default() -> Self {
        Self::new()
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use vedaksha_graph::{ChartGraph, classification::DataClassification, ids::NodeId};

    fn server() -> McpServer {
        McpServer::new()
    }

    /// The tool-level error a `tools/call` answer reports. Asserts the answer
    /// is a result with `isError: true` and no JSON-RPC error and no
    /// `structuredContent`, then returns the error the text carries
    /// (`error_code`, `message`, `suggested_action`).
    fn tool_error(response: &serde_json::Value) -> serde_json::Value {
        assert!(
            response.get("error").is_none(),
            "a protocol error, not a tool error: {response}"
        );
        assert_eq!(response["result"]["isError"], true, "{response}");
        assert!(response["result"].get("structuredContent").is_none());
        let content = response["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 1, "{response}");
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
    }

    // ── initialize ────────────────────────────────────────────────────────────

    #[test]
    fn initialize_without_a_requested_version_answers_the_latest_legacy_one() {
        // Not "2024-11-05", which this used to hard-code, and not the modern
        // revision, which has no `initialize`. Negotiation proper is covered
        // in `dual_era_tests`.
        let s = server();
        let resp =
            s.handle_request(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["result"]["protocolVersion"].as_str().unwrap(),
            "2025-11-25"
        );
    }

    #[test]
    fn initialize_response_contains_server_info() {
        let s = server();
        let resp =
            s.handle_request(r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":null}"#);
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["result"]["serverInfo"]["name"].as_str().unwrap(),
            "vedaksha-mcp"
        );
    }

    // ── tools/list ────────────────────────────────────────────────────────────

    #[test]
    fn tools_list_returns_every_registered_tool() {
        let s = server();
        let resp =
            s.handle_request(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":null}"#);
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        let tools = val["result"]["tools"].as_array().unwrap();
        assert_eq!(
            tools.len(),
            crate::tools::tool_definitions().len(),
            "tools/list must expose the whole registry"
        );
    }

    #[test]
    fn tools_list_includes_all_expected_tool_names() {
        let s = server();
        let resp =
            s.handle_request(r#"{"jsonrpc":"2.0","id":4,"method":"tools/list","params":null}"#);
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        let names: Vec<&str> = val["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"compute_natal_chart"));
        assert!(names.contains(&"compute_dasha"));
        assert!(names.contains(&"compute_karakas"));
        assert!(names.contains(&"compute_vargas"));
        assert!(names.contains(&"emit_graph"));
        assert!(names.contains(&"compute_transit"));
        assert!(names.contains(&"search_transits"));
        assert!(names.contains(&"search_muhurta"));
        assert!(names.contains(&"compute_combustion"));
        assert!(names.contains(&"compute_shadbala"));
        assert!(names.contains(&"compute_ashtakavarga"));
        assert!(names.contains(&"compute_gochara"));
    }

    // ── tools/call — unknown tool ─────────────────────────────────────────────

    #[test]
    fn tools_call_unknown_tool_returns_error() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"no_such_tool","arguments":{}}}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["error"].is_object(), "expected an error response");
        assert_eq!(
            val["error"]["code"].as_i64().unwrap(),
            INVALID_PARAMS as i64
        );
    }

    // ── tools/call — invalid JSON ─────────────────────────────────────────────

    #[test]
    fn invalid_json_returns_parse_error() {
        let s = server();
        let resp = s.handle_request("this is not json");
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(val["error"]["code"].as_i64().unwrap(), PARSE_ERROR as i64);
        assert_eq!(val["id"], serde_json::Value::Null);
    }

    // ── notifications ─────────────────────────────────────────────────────────

    #[test]
    fn initialized_notification_gets_no_reply() {
        // Every MCP client sends this right after `initialize`. It has no
        // `id`, and answering it with a parse error is what Glama's client
        // logged against 10.0.1.
        let s = server();
        assert_eq!(
            s.handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            None
        );
    }

    #[test]
    fn request_with_null_id_is_still_answered() {
        // `"id": null` is present, so this is a request, not a notification.
        let s = server();
        let resp = s
            .handle_message(r#"{"jsonrpc":"2.0","id":null,"method":"tools/list"}"#)
            .expect("a request with an explicit null id must be answered");
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"]["tools"].is_array());
    }

    #[test]
    fn invalid_message_without_id_is_answered_not_silenced() {
        // A non-string method or a missing `jsonrpc` makes the message invalid,
        // not a notification, so the sender must hear about it.
        let s = server();
        for msg in [
            r#"{"jsonrpc":"2.0","method":1,"params":"bar"}"#,
            r#"{"method":"notifications/initialized"}"#,
        ] {
            let resp = s
                .handle_message(msg)
                .unwrap_or_else(|| panic!("invalid message {msg} must get a reply"));
            let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
            assert!(val["error"].is_object(), "expected an error for {msg}");
        }
    }

    #[test]
    fn handle_message_still_answers_malformed_json() {
        let s = server();
        let resp = s
            .handle_message("this is not json")
            .expect("malformed JSON must still get a parse-error reply");
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(val["error"]["code"].as_i64().unwrap(), PARSE_ERROR as i64);
    }

    // ── unknown method ────────────────────────────────────────────────────────

    #[test]
    fn unknown_method_returns_method_not_found() {
        let s = server();
        let resp =
            s.handle_request(r#"{"jsonrpc":"2.0","id":6,"method":"unknown/method","params":null}"#);
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["error"]["code"].as_i64().unwrap(),
            METHOD_NOT_FOUND as i64
        );
    }

    // ── missing params ────────────────────────────────────────────────────────

    #[test]
    fn tools_call_missing_params_returns_invalid_params() {
        let s = server();
        let resp = s.handle_request(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call"}"#);
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["error"]["code"].as_i64().unwrap(),
            INVALID_PARAMS as i64
        );
    }

    // ── compute_natal_chart ───────────────────────────────────────────────────

    #[test]
    fn compute_natal_with_valid_params_returns_chart() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{
                "name":"compute_natal_chart",
                "arguments":{"julian_day":2451545.0,"latitude":28.6,"longitude":77.2}
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected a result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        let chart: serde_json::Value = serde_json::from_str(text).unwrap();
        assert!(chart["planets"].is_array(), "expected planets array");
        assert!(chart["houses"].is_object(), "expected houses object");
        assert!(chart["aspects"].is_array(), "expected aspects array");
        let planets = chart["planets"].as_array().unwrap();
        assert_eq!(planets.len(), 10, "expected 10 planets");
        let asc = chart["houses"]["asc"].as_f64().unwrap();
        assert!(asc > 0.0 && asc < 360.0, "ASC out of range: {asc}");
    }

    /// The chart reports the rotation it applied, not merely the name it was
    /// asked for.
    ///
    /// Every longitude, the ascendant, the MC and all twelve cusps in a sidereal
    /// response have been rotated by this offset; a caller that cannot read it
    /// cannot check the rotation or convert back to tropical. The wasm surface
    /// emitted `ayanamsha_value` and this one did not — a real divergence, found
    /// by `mcp_surface_parity` in `vedaksha-wasm`, which covers only the sidereal
    /// request. The tropical case is asserted here because that is the default,
    /// and 0.0 is a claim ("no rotation was applied"), not an absent answer.
    #[test]
    fn compute_natal_reports_the_ayanamsha_offset_it_applied() {
        let s = server();
        let chart = |args: &str| -> serde_json::Value {
            let resp = s.handle_request(&format!(
                r#"{{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{{
                    "name":"compute_natal_chart","arguments":{args}}}}}"#
            ));
            let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
            let text = val["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("expected a result, got: {val}"));
            serde_json::from_str(text).unwrap()
        };

        let tropical = chart(r#"{"julian_day":2451545.0,"latitude":28.6,"longitude":77.2}"#);
        assert_eq!(
            tropical["true_ayanamsha_value"].as_f64(),
            Some(0.0),
            "the tropical default is a zero rotation, stated explicitly"
        );

        let sidereal = chart(
            r#"{"julian_day":2451545.0,"latitude":28.6,"longitude":77.2,"ayanamsha":"Lahiri"}"#,
        );
        let offset = sidereal["true_ayanamsha_value"].as_f64().expect("a number");
        assert!(
            (23.8..23.9).contains(&offset),
            "the Indian official ayanamsha at J2000 is 23°51′25″.53 ≈ 23.86°, got {offset}"
        );
        assert!(
            (offset
                - vedaksha_astro::sidereal::true_ayanamsha_value(
                    vedaksha_astro::sidereal::Ayanamsha::IndianOfficial,
                    2451545.0
                ))
            .abs()
                < 1e-9,
            "the reported offset must be the true (mean + nutation-in-longitude) \
             ayanamsha the library computed"
        );

        // And it must describe the payload it arrived with: the ascendant is
        // rotated by exactly this much relative to the tropical request.
        let (trop_asc, sid_asc) = (
            tropical["houses"]["asc"].as_f64().unwrap(),
            sidereal["houses"]["asc"].as_f64().unwrap(),
        );
        let applied = (trop_asc - sid_asc).rem_euclid(360.0);
        assert!(
            (applied - offset).abs() < 1e-9,
            "asc moved {applied}° but the report claims {offset}°"
        );
    }

    #[test]
    fn compute_natal_with_invalid_jd_returns_date_out_of_range() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{
                "name":"compute_natal_chart",
                "arguments":{"julian_day":1.0,"latitude":28.6,"longitude":77.2}
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(val["result"]["isError"], true);
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "DATE_OUT_OF_RANGE"
        );
    }

    // ── compute_dasha ─────────────────────────────────────────────────────────

    #[test]
    fn compute_dasha_with_valid_params_returns_dasha_tree() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{
                "name":"compute_dasha",
                "arguments":{"moon_longitude":45.0,"birth_jd":2451545.0,"levels":2}
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected a result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        // The text is JSON-serialised VimshottariDasha — check for key fields.
        let dasha: serde_json::Value = serde_json::from_str(text).unwrap();
        assert!(
            dasha["maha_dashas"].is_array(),
            "expected maha_dashas array"
        );
    }

    fn dasha_text(s: &McpServer, args: &str) -> serde_json::Value {
        let resp = s.handle_request(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{
                "name":"compute_dasha","arguments":{args}
            }}}}"#
        ));
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn compute_dasha_dispatches_ashtottari() {
        let s = server();
        let dasha = dasha_text(
            &s,
            r#"{"system":"Ashtottari","moon_longitude":45.0,"birth_jd":2451545.0}"#,
        );
        // AshtottariDasha has `starting_lord` (8-planet sequence) and `periods` —
        // distinct from VimshottariDasha which has `lord` and `maha_dashas`.
        assert!(dasha["starting_lord"].is_string());
        assert!(dasha["periods"].is_array());
    }

    #[test]
    fn compute_dasha_dispatches_yogini() {
        let s = server();
        let dasha = dasha_text(
            &s,
            r#"{"system":"Yogini","moon_longitude":45.0,"birth_jd":2451545.0}"#,
        );
        // YoginiDasha has `starting_yogini_index` and `maha_periods`.
        assert!(dasha["starting_yogini_index"].is_number());
        assert!(dasha["maha_periods"].is_array());
    }

    /// An Aquarius-lagna chart as a `graha_signs` JSON fragment for
    /// MCP-level requests: the Sun in Capricorn, the Moon and Rahu in Gemini,
    /// Mars in Taurus, Mercury, Jupiter and Venus in Aquarius, Saturn in Leo
    /// (so Ketu in Sagittarius).
    const AQUARIUS_LAGNA_GRAHA_SIGNS_JSON: &str = r#""graha_signs":{
        "sun":9,"moon":2,"mars":1,"mercury":10,"jupiter":10,"venus":10,"saturn":4,"rahu":2
    }"#;

    /// The 1-indexed to 0-indexed `lagna_sign` conversion, at both ends of
    /// the range, for both Chara and Narayana.
    ///
    /// As of v9 `lagna_sign` is 0-indexed on this surface, matching the
    /// `sign_index` every other tool serves, and the dispatch passes it to
    /// `compute_chara`/`compute_narayana` unchanged. Through v8.1.0 it was
    /// 1-indexed here alone and converted in the dispatch — and a dispatch
    /// that forgot to convert is exactly the off-by-one that went unnoticed
    /// from v2.4.0 through v8.0.0. There is now no conversion to forget.
    ///
    /// This still checks both ends of the range rather than trusting that:
    /// a stray conversion reintroduced anywhere (or an inverted `11 - n`)
    /// would break one end while an Aries-only check passed by coincidence.
    #[test]
    fn compute_dasha_chara_and_narayana_lagna_sign_is_0indexed() {
        let s = server();
        for system in ["Chara", "Narayana"] {
            let aries = dasha_text(
                &s,
                &format!(
                    r#"{{"system":"{system}","lagna_sign":0,"birth_jd":2451545.0,{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}}}"#
                ),
            );
            let periods = periods_array(system, &aries);
            assert_eq!(
                periods[0]["sign_name"].as_str().unwrap(),
                "Aries",
                "{system} lagna_sign 0 must start on Aries, got: {periods:?}"
            );

            let pisces = dasha_text(
                &s,
                &format!(
                    r#"{{"system":"{system}","lagna_sign":11,"birth_jd":2451545.0,{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}}}"#
                ),
            );
            let periods = periods_array(system, &pisces);
            assert_eq!(
                periods[0]["sign_name"].as_str().unwrap(),
                "Pisces",
                "{system} lagna_sign 11 must start on Pisces, got: {periods:?}"
            );
        }
    }

    /// Extract the sign-period array from a Chara or Narayana response.
    ///
    /// Both systems serve the same `{lagna_sign, periods}` envelope, so this
    /// reads one shape. It deliberately does NOT fall back to a bare array:
    /// through v8.1.0 Chara served one and Narayana served the object, and an
    /// accommodating helper is what let that asymmetry sit unnoticed. If the
    /// shapes ever diverge again this panics, which is the point.
    fn periods_array<'a>(system: &str, dasha: &'a serde_json::Value) -> &'a Vec<serde_json::Value> {
        dasha["periods"].as_array().unwrap_or_else(|| {
            panic!("expected {system} response to contain a `periods` array, got: {dasha}")
        })
    }

    /// Chara and Narayana must serve the **same envelope**, not merely the
    /// same numbers.
    ///
    /// `compute_narayana` is a pure alias of `compute_chara`, so any shape
    /// difference between them is accidental. One existed until v9: Chara
    /// returned a bare array, Narayana an object. Pinned here so the two
    /// cannot drift apart again silently.
    #[test]
    fn chara_and_narayana_serve_an_identical_envelope() {
        let s = server();
        let args = |system: &str| {
            format!(
                r#"{{"system":"{system}","lagna_sign":10,"birth_jd":2451545.0,
                    "graha_signs":{{"sun":9,"moon":2,"mars":1,"mercury":10,
                    "jupiter":10,"venus":10,"saturn":4,"rahu":2}}}}"#
            )
        };
        let chara = dasha_text(&s, &args("Chara"));
        let narayana = dasha_text(&s, &args("Narayana"));

        assert!(
            chara.get("lagna_sign").is_some() && chara.get("periods").is_some(),
            "Chara must serve the {{lagna_sign, periods}} envelope, got: {chara}"
        );
        assert_eq!(
            chara["lagna_sign"], narayana["lagna_sign"],
            "the two systems must echo the same lagna_sign"
        );
        assert_eq!(
            periods_array("Chara", &chara).len(),
            periods_array("Narayana", &narayana).len(),
            "the two systems must return the same number of periods"
        );
        // Narayana is an alias, so the durations must match sign for sign.
        for (c, n) in periods_array("Chara", &chara)
            .iter()
            .zip(periods_array("Narayana", &narayana))
        {
            assert_eq!(c["sign_name"], n["sign_name"]);
            assert_eq!(c["duration_years"], n["duration_years"]);
        }
    }

    /// Duration VALUES, not just response shape, each counted by hand from
    /// the rule in `vedaksha_vedic::dasha::chara`. Previously this tool's
    /// tests asserted only `is_number()`/`is_array()`/`sign_name`, never a
    /// `duration_years`, which is exactly why a fully green gate covered
    /// chart-independent durations for this tool's entire life.
    ///
    /// The two dual-lord signs: Scorpio's co-lords Mars (Taurus) and Ketu
    /// (Sagittarius) both stand alone, so the rashi's nature decides, dual
    /// over fixed, and the count runs forward to Sagittarius, 1. Aquarius's
    /// Rahu has the Moon with it in Gemini and Saturn stands alone in Leo, so
    /// Rahu is the stronger and the count runs in reverse to Gemini, 8.
    #[test]
    fn compute_dasha_chara_duration_values_follow_the_rule() {
        let s = server();
        let dasha = dasha_text(
            &s,
            &format!(
                r#"{{"system":"Chara","lagna_sign":10,"birth_jd":2451545.0,{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}}}"#
            ),
        );
        let periods = periods_array("Chara", &dasha);
        // The chart has an Aquarius lagna, so assert the sequence actually
        // starts there. Durations depend only on the graha
        // positions and never on the lagna, so without this the lagna value
        // is inert and a wrong ascendant would pass every assertion below --
        // which is exactly what happened when this parameter switched from
        // 1-indexed to 0-indexed and these fixtures kept their old value.
        assert_eq!(
            periods[0]["sign_name"].as_str().unwrap(),
            "Aquarius",
            "the chart has an Aquarius lagna; lagna_sign is 0-indexed, so \
             Aquarius is 10"
        );
        let mut by_sign = std::collections::HashMap::new();
        for p in periods {
            by_sign.insert(
                p["sign_name"].as_str().unwrap().to_string(),
                p["duration_years"].as_f64().unwrap(),
            );
        }
        // A representative sample, including both dual-lord signs.
        assert_eq!(by_sign["Aries"], 1.0);
        assert_eq!(by_sign["Taurus"], 9.0);
        assert_eq!(
            by_sign["Scorpio"], 1.0,
            "Scorpio is a dual-lord sign (Mars/Ketu); Ketu's dual rashi is the stronger"
        );
        assert_eq!(
            by_sign["Aquarius"], 8.0,
            "Aquarius is a dual-lord sign (Saturn/Rahu); Rahu has the Moon with it"
        );
        assert_eq!(by_sign["Pisces"], 1.0);
    }

    #[test]
    fn compute_dasha_narayana_duration_values_follow_the_rule() {
        let s = server();
        let dasha = dasha_text(
            &s,
            &format!(
                r#"{{"system":"Narayana","lagna_sign":10,"birth_jd":2451545.0,{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}}}"#
            ),
        );
        let periods = periods_array("Narayana", &dasha);
        let mut by_sign = std::collections::HashMap::new();
        for p in periods {
            by_sign.insert(
                p["sign_name"].as_str().unwrap().to_string(),
                p["duration_years"].as_f64().unwrap(),
            );
        }
        assert_eq!(by_sign["Aries"], 1.0);
        assert_eq!(
            by_sign["Scorpio"], 1.0,
            "Scorpio is a dual-lord sign (Mars/Ketu); Ketu's dual rashi is the stronger"
        );
        assert_eq!(
            by_sign["Aquarius"], 8.0,
            "Aquarius is a dual-lord sign (Saturn/Rahu); Rahu has the Moon with it"
        );
    }

    /// The single most direct regression guard against the original defect:
    /// the same lagna with different graha positions must yield different
    /// durations. Before this fix, durations were read from a hardcoded
    /// table and this was impossible for ANY two charts.
    #[test]
    fn compute_dasha_chara_duration_depends_on_graha_signs() {
        let s = server();
        let aquarius_chart = dasha_text(
            &s,
            &format!(
                r#"{{"system":"Chara","lagna_sign":1,"birth_jd":2451545.0,{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}}}"#
            ),
        );
        let all_aries_chart = dasha_text(
            &s,
            r#"{"system":"Chara","lagna_sign":1,"birth_jd":2451545.0,
                "graha_signs":{"sun":0,"moon":0,"mars":0,"mercury":0,"jupiter":0,"venus":0,"saturn":0,"rahu":0}}"#,
        );
        let aquarius_periods = periods_array("Chara", &aquarius_chart);
        let aries_periods = periods_array("Chara", &all_aries_chart);
        assert_ne!(
            aquarius_periods[0]["duration_years"], aries_periods[0]["duration_years"],
            "different graha_signs on the same lagna must not produce the same \
             durations -- that was exactly the original defect"
        );
    }

    #[test]
    fn compute_dasha_chara_without_graha_signs_returns_invalid_parameter() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{
                "name":"compute_dasha",
                "arguments":{"system":"Chara","lagna_sign":1,"birth_jd":2451545.0}
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["result"]["isError"], true,
            "expected a tool error, got: {val}"
        );
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "INVALID_PARAMETER"
        );
    }

    #[test]
    fn compute_dasha_rejects_unknown_system() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{
                "name":"compute_dasha",
                "arguments":{"system":"BogusSystem","moon_longitude":45.0,"birth_jd":2451545.0}
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["result"]["isError"], true,
            "expected a tool error, got: {val}"
        );
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "INVALID_PARAMETER"
        );
    }

    #[test]
    fn compute_dasha_chara_without_lagna_returns_invalid_parameter() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{
                "name":"compute_dasha",
                "arguments":{"system":"Chara","moon_longitude":45.0,"birth_jd":2451545.0}
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(val["result"]["isError"], true);
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "INVALID_PARAMETER"
        );
    }

    // ── emit_graph ────────────────────────────────────────────────────────────

    #[test]
    fn emit_graph_with_json_format_works_end_to_end() {
        let s = server();

        // Build a minimal valid ChartGraph JSON.
        let chart_id = NodeId::chart_scoped("test", "chart", "root");
        let graph = ChartGraph::new(chart_id, DataClassification::Anonymous);
        let chart_json = serde_json::to_value(&graph).unwrap();

        let req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "emit_graph",
                "arguments": {
                    "chart_json": chart_json,
                    "format": "json"
                }
            }
        });

        let resp = s.handle_request(&serde_json::to_string(&req).unwrap());
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected a result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        // The emitted output should itself be valid JSON containing nodes/edges.
        let emitted: serde_json::Value = serde_json::from_str(text).unwrap();
        assert!(emitted["nodes"].is_array());
        assert!(emitted["edges"].is_array());
    }

    /// The documented workflow: compute a chart, hand it straight to
    /// `emit_graph`. Before v5.0.1 this returned `missing field 'nodes'` — the
    /// tool's own schema described a call that could not work, because nothing
    /// in the engine converted a computed chart into a graph.
    ///
    /// Note what the test above does NOT catch: it emits an *empty*
    /// `ChartGraph`, so it passes with zero nodes and zero edges. That is how a
    /// green suite coexisted with an unreachable feature. This one asserts the
    /// graph has real content drawn from the chart.
    #[test]
    fn emit_graph_consumes_compute_natal_chart_output() {
        let s = server();
        let call = |args: serde_json::Value| -> serde_json::Value {
            let req = serde_json::json!({
                "jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": args
            });
            let resp = s.handle_request(&serde_json::to_string(&req).unwrap());
            serde_json::from_str(&resp).unwrap()
        };

        let natal = call(serde_json::json!({
            "name": "compute_natal_chart",
            "arguments": {"julian_day": 2451545.0, "latitude": 28.6, "longitude": 77.2}
        }));
        let chart: serde_json::Value = serde_json::from_str(
            natal["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("natal chart failed: {natal}")),
        )
        .unwrap();
        assert!(
            chart.get("nodes").is_none(),
            "premise: this is a chart, not a graph"
        );

        let emitted = call(serde_json::json!({
            "name": "emit_graph",
            "arguments": {
                "chart_json": chart, "format": "json",
                "latitude": 28.6, "longitude": 77.2
            }
        }));
        let text = emitted["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("emit_graph rejected a computed chart: {emitted}"));
        let graph: serde_json::Value = serde_json::from_str(text).unwrap();

        let nodes = graph["nodes"].as_array().expect("nodes array");
        let edges = graph["edges"].as_array().expect("edges array");
        // 1 chart + 12 signs + 12 houses + 10 planets.
        assert_eq!(
            nodes.len(),
            35,
            "expected a fully populated graph, got {}",
            nodes.len()
        );
        assert!(
            edges.len() > 30,
            "expected placement edges, got {}",
            edges.len()
        );
        assert!(
            text.contains("Sun") && text.contains("Aries"),
            "the graph must carry the chart's own planets and signs"
        );
    }

    /// Building from a computed chart without an observer must fail loudly
    /// rather than record latitude 0, longitude 0 in the graph's Chart node. A
    /// fabricated observer would be indistinguishable from a real one downstream.
    #[test]
    fn emit_graph_refuses_a_chart_without_an_observer() {
        let s = server();
        let req = serde_json::json!({
            "jsonrpc": "2.0", "id": 13, "method": "tools/call",
            "params": {"name": "emit_graph", "arguments": {
                "chart_json": {"planets": [], "houses": {
                    "cusps": [0.0, 30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0, 270.0, 300.0, 330.0],
                    "asc": 0.0, "mc": 270.0,
                    "system": "WholeSign", "polar_fallback": false
                }, "aspects": [], "config_summary": "x"},
                "format": "json"
            }}
        });
        let val: serde_json::Value =
            serde_json::from_str(&s.handle_request(&serde_json::to_string(&req).unwrap())).unwrap();
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "INVALID_PARAMETER"
        );
        assert!(
            tool_error(&val)["message"]
                .as_str()
                .unwrap()
                .contains("latitude"),
            "the error must name what is missing: {val}"
        );
    }

    /// A planet whose `sign_index` is not a sign (0 to 11) used to be dropped
    /// from the graph without a word: its `PlacedIn` edge was skipped and the
    /// emitted graph looked complete. It is refused now, naming the planet.
    #[test]
    fn emit_graph_refuses_a_planet_in_a_sign_that_does_not_exist() {
        let mut chart = call_ok(
            "compute_natal_chart",
            serde_json::json!({"julian_day": 2_451_545.0, "latitude": 28.6, "longitude": 77.2}),
        );
        let args = |chart: &serde_json::Value| {
            serde_json::json!({
                "chart_json": chart, "format": "json",
                "latitude": 28.6, "longitude": 77.2
            })
        };
        // Premise: the untouched chart emits, so the refusal below is about
        // sign_index and nothing else.
        call_ok("emit_graph", args(&chart));

        chart["planets"][0]["sign_index"] = serde_json::json!(13);
        let (code, message) = call_refused("emit_graph", args(&chart));
        assert_eq!(code, "INVALID_PARAMETER");
        assert!(message.contains("sign_index 13"), "{message}");
        assert!(
            message.contains(chart["planets"][0]["name"].as_str().unwrap()),
            "the error names the planet: {message}"
        );
    }

    // ── compute_vargas — real varga computation ───────────────────────────────

    #[test]
    fn compute_vargas_navamsha_returns_sign_index() {
        let s = server();
        // 0° Aries (movable sign) → first navamsha starts from Aries itself → sign 0
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{
                "name":"compute_vargas",
                "arguments":{
                    "julian_day":2451545.0,
                    "latitude":28.6,
                    "longitude":77.2,
                    "planet_longitude":0.0,
                    "divisions":["D9"]
                }
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected a result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        let result: serde_json::Value = serde_json::from_str(text).unwrap();
        // One envelope for both input shapes as of v7.4.0; the
        // single-longitude path yields exactly one placement.
        assert_eq!(
            result["vargas"][0]["placements"][0]["varga_sign"]
                .as_u64()
                .unwrap(),
            0,
            "0° Aries navamsha should be sign 0 (Aries)"
        );
    }

    #[test]
    fn compute_vargas_rashi_and_navamsha_together() {
        let s = server();
        // 45° = 15° Taurus (D1 sign = 1), navamsha of Taurus (fixed) starts from Capricorn (9)
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{
                "name":"compute_vargas",
                "arguments":{
                    "julian_day":2451545.0,
                    "latitude":28.6,
                    "longitude":77.2,
                    "planet_longitude":45.0,
                    "divisions":["D1","D9"]
                }
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected a result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        let result: serde_json::Value = serde_json::from_str(text).unwrap();
        let by_division = |code: &str| {
            result["vargas"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["division"] == code)
                .unwrap_or_else(|| panic!("no {code} in {result}"))
                .clone()
        };
        assert_eq!(
            by_division("D1")["placements"][0]["varga_sign"]
                .as_u64()
                .unwrap(),
            1,
            "45° should be Taurus (D1 sign 1)"
        );
        assert!(
            by_division("D9")["placements"][0]["varga_sign"].is_number(),
            "D9 result should be a number"
        );
    }

    // ── search_transits validation ────────────────────────────────────────────

    #[test]
    fn search_transits_validates_jd_range() {
        let s = server();
        // Span > 100 years should be rejected.
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{
                "name":"search_transits",
                "arguments":{
                    "natal_positions":[{"name":"Mars","longitude":45.0}],
                    "start_jd":2451545.0,
                    "end_jd":2525000.0
                }
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["result"]["isError"], true,
            "expected a tool error for oversized range"
        );
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "SEARCH_RANGE_TOO_LARGE"
        );
    }

    /// Validation bounds a search span's length and not its order, so a
    /// reversed span reaches the handler. It must answer, not abort the
    /// process (the release profile aborts on panic, and the walk asserts an
    /// ordered span).
    #[test]
    fn a_reversed_search_span_is_answered_not_aborted() {
        let s = server();
        for args in [
            r#"{"name":"search_transits","arguments":{"start_jd":2451560.0,"end_jd":2451545.0,
                "natal_positions":[{"name":"Mars","longitude":45.0}],"bodies":["Moon"]}}"#,
            r#"{"name":"search_muhurta","arguments":{"start_jd":2451560.0,"end_jd":2451545.0,
                "latitude":13.08,"longitude":80.27}}"#,
        ] {
            let resp = s.handle_request(&format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{args}}}"#
            ));
            let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
            assert!(val["result"].is_object(), "{args}: {val}");
        }
    }

    // 365-day transit search in debug mode runs unbounded — search iterates
    // each JD and re-evaluates the full ELP/MPP02 series per step. Release
    // mode runs in ~30s. Keep as a release-only smoke test via the full
    // validation workflow (cargo test --workspace --release runs without
    // --include-ignored).
    #[test]
    #[ignore = "release-only: 365-day search hangs in debug; runs in full-validation.yml"]
    fn search_transits_returns_actual_results() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{
                "name":"search_transits",
                "arguments":{
                    "natal_positions":[{"name":"Mars","longitude":45.0}],
                    "start_jd":2451545.0,
                    "end_jd":2451910.0
                }
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(val["result"].is_object(), "expected a result, got: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        let data: serde_json::Value = serde_json::from_str(text).unwrap();
        assert!(
            data["event_count"].as_u64().is_some(),
            "expected event_count in response"
        );
        assert!(
            data["events"].is_array(),
            "expected events array in response"
        );
    }

    // ── internal audit: bounded inputs, applying, planet_longitude ────────────

    /// Call a tool and return its parsed text payload, asserting success.
    fn call_ok(tool: &str, arguments: serde_json::Value) -> serde_json::Value {
        let req = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}
        });
        let val: serde_json::Value =
            serde_json::from_str(&server().handle_request(&req.to_string())).unwrap();
        assert!(val["result"]["isError"] != true, "{tool} refused: {val}");
        let text = val["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    /// Call a tool and return the tool error's `error_code` and `message`.
    fn call_refused(tool: &str, arguments: serde_json::Value) -> (String, String) {
        let req = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}
        });
        let val: serde_json::Value =
            serde_json::from_str(&server().handle_request(&req.to_string())).unwrap();
        let err = tool_error(&val);
        (
            err["error_code"].as_str().unwrap().to_owned(),
            err["message"].as_str().unwrap().to_owned(),
        )
    }

    #[test]
    fn search_transits_scans_a_repeated_body_once() {
        // The Moon crosses about 40 degrees in three days, so five natal points
        // 72 degrees apart guarantee events to compare.
        let natal: Vec<_> = (0..5)
            .map(|i| serde_json::json!({"name": format!("P{i}"), "longitude": f64::from(i) * 72.0}))
            .collect();
        let run = |bodies: serde_json::Value| {
            call_ok(
                "search_transits",
                serde_json::json!({
                    "natal_positions": natal, "start_jd": 2_451_545.0, "end_jd": 2_451_548.0,
                    "bodies": bodies, "max_orb": 5.0,
                }),
            )
        };
        let once = run(serde_json::json!(["Moon"]));
        let repeated = run(serde_json::json!(["Moon", "moon", "MOON"]));
        assert!(
            once["event_count"].as_u64().unwrap() > 0,
            "no events to compare: {once}"
        );
        assert_eq!(once["events"], repeated["events"]);
    }

    #[test]
    fn search_transits_rejects_oversized_lists() {
        let natal = serde_json::json!([{"name": "Mars", "longitude": 45.0}]);
        let (code, message) = call_refused(
            "search_transits",
            serde_json::json!({
                "natal_positions": natal, "start_jd": 2_451_545.0, "end_jd": 2_451_546.0,
                "bodies": vec!["Saturn"; 11],
            }),
        );
        assert_eq!(code, "INVALID_PARAMETER");
        assert!(message.contains("bodies"), "{message}");

        let many = vec![serde_json::json!({"name": "Mars", "longitude": 45.0}); 65];
        let (code, message) = call_refused(
            "search_transits",
            serde_json::json!({
                "natal_positions": many, "start_jd": 2_451_545.0, "end_jd": 2_451_546.0,
            }),
        );
        assert_eq!(code, "INVALID_PARAMETER");
        assert!(message.contains("natal_positions"), "{message}");
    }

    #[test]
    fn search_transits_body_table_names_each_body_once() {
        // The table's length is the `bodies` cap by its type, so only
        // distinctness can fail here: a repeated name would let a capped list
        // miss a body. Bodies are compared too, so two names for one body fail.
        let mut bodies: Vec<_> = SEARCH_TRANSIT_BODIES
            .iter()
            .map(|(_, b)| format!("{b:?}"))
            .collect();
        bodies.sort_unstable();
        bodies.dedup();
        assert_eq!(
            bodies.len(),
            SEARCH_TRANSIT_BODIES.len(),
            "the table names a body twice"
        );
        let mut names: Vec<_> = SEARCH_TRANSIT_BODIES.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            names.len(),
            SEARCH_TRANSIT_BODIES.len(),
            "the table names a body twice"
        );
    }

    #[test]
    fn compute_synastry_rejects_an_oversized_chart() {
        let chart: serde_json::Map<String, serde_json::Value> = (0..65)
            .map(|i| (format!("P{i}"), serde_json::json!(10.0)))
            .collect();
        let (code, message) = call_refused(
            "compute_synastry",
            serde_json::json!({"chart_a": chart, "chart_b": {"Moon": 130.0}}),
        );
        assert_eq!(code, "INVALID_PARAMETER");
        assert!(message.contains("chart_a"), "{message}");
    }

    fn vargas_args(divisions: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "julian_day": 2_451_545.0, "latitude": 28.6, "longitude": 77.2,
            "planet_longitude": 45.0, "divisions": divisions,
        })
    }

    #[test]
    fn compute_vargas_answers_a_repeated_division_once_in_first_order() {
        // "d9", "D9" and "navamsha" are one division; the first spelling is kept.
        let out = call_ok(
            "compute_vargas",
            vargas_args(serde_json::json!([
                "D9", "D1", "d9", "navamsha", "D9", "rashi"
            ])),
        );
        let codes: Vec<&str> = out["vargas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["division"].as_str().unwrap())
            .collect();
        assert_eq!(codes, ["D9", "D1"]);
    }

    #[test]
    fn compute_vargas_counts_the_cap_after_alias_resolution() {
        use vedaksha_vedic::varga::VargaType;
        // Seventeen different strings, all naming one of the sixteen vargas:
        // each by its dN code, then "navamsha" for a second time.
        let spellings: Vec<String> = VargaType::ALL
            .iter()
            .map(|v| format!("D{}", v.division()))
            .chain(["navamsha".to_string()])
            .collect();
        assert_eq!(spellings.len(), 17);
        let out = call_ok("compute_vargas", vargas_args(spellings.into()));
        let codes: Vec<&str> = out["vargas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["division"].as_str().unwrap())
            .collect();
        assert_eq!(codes.len(), 16, "{codes:?}");
        assert_eq!(codes[5], "D9", "navamsha is D9, answered once");
    }

    #[test]
    fn compute_vargas_refuses_an_unknown_division_in_the_parsers_words() {
        let seventeen: Vec<String> = (1..=17).map(|n| format!("D{n}")).collect();
        let (code, message) = call_refused("compute_vargas", vargas_args(seventeen.into()));
        assert_eq!(code, "INVALID_PARAMETER");
        assert!(message.contains("divisions"), "{message}");
        assert!(message.contains("Unknown varga type: D5"), "{message}");
    }

    #[test]
    fn compute_vargas_rejects_planet_longitude_outside_zero_to_360() {
        for bad in [-10.0, 360.0, 400.0] {
            let mut args = vargas_args(serde_json::json!(["D9"]));
            args["planet_longitude"] = serde_json::json!(bad);
            let (code, message) = call_refused("compute_vargas", args);
            assert_eq!(code, "INVALID_PARAMETER", "planet_longitude {bad}");
            assert!(message.contains("planet_longitude"), "{message}");
        }
    }

    /// `applying` must mean what the schema says: the aspect is closing. The
    /// reference here is the tool's own output a moment later, so the check
    /// does not restate the implementation: a row is applying exactly when the
    /// same row's orb is smaller one `STEP` on.
    #[test]
    fn compute_transit_applying_matches_the_orb_a_moment_later() {
        const STEP: f64 = 0.001;
        let at = |transit_jd: f64| {
            call_ok(
                "compute_transit",
                serde_json::json!({
                    "natal_jd": 2_451_545.0, "natal_lat": 28.6, "natal_lon": 77.2,
                    "transit_jd": transit_jd,
                }),
            )
        };
        let key = |r: &serde_json::Value| {
            format!(
                "{}|{}|{}",
                r["transit_body"], r["natal_body"], r["aspect_type"]
            )
        };
        let (mut closing, mut opening, mut direct_past_exact) = (0, 0, 0);
        for k in 0..60 {
            let jd = 2_452_000.0 + f64::from(k) * 5.3;
            let (now, later) = (at(jd), at(jd + STEP));
            for row in now["transit_natal_aspects"].as_array().unwrap() {
                let Some(next) = later["transit_natal_aspects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| key(r) == key(row))
                else {
                    continue;
                };
                let speed = now["transit_positions"]
                    [row["transit_body_index"].as_u64().unwrap() as usize]["speed"]
                    .as_f64()
                    .unwrap();
                let orb = row["orb"].as_f64().unwrap();
                // Skip rows that could pass through exact inside the step.
                if orb < 5.0 * speed.abs() * STEP {
                    continue;
                }
                let shrinking = next["orb"].as_f64().unwrap() < orb;
                assert_eq!(
                    row["applying"].as_bool().unwrap(),
                    shrinking,
                    "jd {jd}: {row} (speed {speed}); orb a moment later {}",
                    next["orb"]
                );
                if shrinking {
                    closing += 1;
                } else {
                    opening += 1;
                    if speed > 0.0 {
                        direct_past_exact += 1;
                    }
                }
            }
        }
        // Could this check have gone red? It needs rows of both kinds, and a
        // direct body that has passed exact, which the old `speed > 0` rule
        // reported as applying.
        assert!(
            closing > 5 && opening > 5,
            "closing {closing}, opening {opening}"
        );
        assert!(
            direct_past_exact > 0,
            "no direct body past exact was sampled"
        );
    }

    // ── search_muhurta validation ─────────────────────────────────────────────

    #[test]
    fn search_muhurta_validates_latitude() {
        let s = server();
        let resp = s.handle_request(
            r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{
                "name":"search_muhurta",
                "arguments":{
                    "start_jd":2451545.0,
                    "end_jd":2451575.0,
                    "latitude":95.0,
                    "longitude":77.2
                }
            }}"#,
        );
        let val: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(
            val["result"]["isError"], true,
            "expected a tool error for invalid latitude"
        );
        assert_eq!(
            tool_error(&val)["error_code"].as_str().unwrap(),
            "INVALID_LATITUDE"
        );
    }

    /// FINDING 2 fix. `call_search_muhurta` reads `tz_offset_minutes` from
    /// the request and is supposed to pass it through to
    /// `vedaksha_vedic::muhurta::search_muhurta` — but nothing exercised
    /// that wiring: a reviewer mutated the handler to pass a hardcoded `0`
    /// instead of `input.tz_offset_minutes.unwrap_or(0)` and all 162
    /// existing `vedaksha-mcp` tests stayed green.
    ///
    /// Same instant/observer as `compute_panchanga_vara_uses_the_supplied_tz_offset`
    /// above and `far_east_and_far_west_cannot_share_a_vara_at_one_instant`
    /// in `vedaksha_vedic::muhurta` (jd 2459015.75, lat 0°, lon 165°E — the
    /// far-east case from a downstream consumer's report): both handlers
    /// derive the vara through the same
    /// `sun_equatorial_deg(&AnalyticalProvider, jd)` closure (see
    /// `call_compute_panchanga` and `call_search_muhurta` above), so the same
    /// jd/lat/lon must flip the same way here. The search window is collapsed
    /// to the single instant (`start_jd == end_jd == 2459015.75`) so exactly
    /// one candidate is evaluated, and `min_quality: 0.0` keeps it regardless
    /// of score.
    ///
    /// Confirmed empirically (not hand-derived): `search_muhurta` at
    /// tz_offset_minutes = +660 reports "Monday" for that one candidate; the
    /// same jd/lat/lon at tz_offset_minutes = 0 reports "Sunday" — the two
    /// must disagree, or the tz offset supplied by the caller is not
    /// reaching `vara_at` inside `search_muhurta`.
    #[test]
    fn search_muhurta_vara_uses_the_supplied_tz_offset() {
        let with_tz = serde_json::json!({
            "start_jd": 2_459_015.75, "end_jd": 2_459_015.75,
            "latitude": 0.0, "longitude": 165.0, "tz_offset_minutes": 660,
            "min_quality": 0.0
        });
        let without_tz = serde_json::json!({
            "start_jd": 2_459_015.75, "end_jd": 2_459_015.75,
            "latitude": 0.0, "longitude": 165.0, "tz_offset_minutes": 0,
            "min_quality": 0.0
        });
        let v1 = McpServer::call_search_muhurta(&with_tz).expect("valid input");
        let v2 = McpServer::call_search_muhurta(&without_tz).expect("valid input");

        assert_eq!(
            v1["result_count"].as_u64(),
            Some(1),
            "expected exactly one candidate at tz+660"
        );
        assert_eq!(
            v2["result_count"].as_u64(),
            Some(1),
            "expected exactly one candidate at tz 0"
        );

        let w1 = v1["results"][0]["weekday"]
            .as_str()
            .expect("weekday string");
        let w2 = v2["results"][0]["weekday"]
            .as_str()
            .expect("weekday string");
        assert_eq!(w1, "Monday");
        assert_eq!(w2, "Sunday");
        assert_ne!(
            w1, w2,
            "tz_offset_minutes must reach vara_at inside search_muhurta — \
             dropping it (e.g. hardcoding 0) must change this result"
        );
    }

    // ── compute_panchanga vara/kalam ──────────────────────────────────────────

    /// The panchanga's vara must follow the observer, not UT. Same instant,
    /// two observers either side of the UT day boundary.
    #[test]
    fn compute_panchanga_vara_follows_the_observer() {
        // 2020-06-14 20:00 Honolulu == 2020-06-15 06:00Z.
        let honolulu = serde_json::json!({
            "jd": 2_459_015.75, "sun": 84.0, "moon": 200.0,
            "latitude": 21.3069, "longitude": -157.8583, "tz_offset_minutes": -600
        });
        let v = McpServer::call_compute_panchanga(&honolulu).expect("valid input");
        assert_eq!(
            v["vara"]["weekday"], "Sunday",
            "20:00 Sunday evening in Honolulu is Ravivara, not Monday"
        );

        // `.is_number()` alone (what this test used to assert) passes for a
        // wrong anchor, a wrong slot, or a window running backwards. Pin the
        // three properties that actually define a Kalam window instead,
        // against values DERIVED from the sunrise/sunset primitives rather
        // than restated: with the Sun's own ephemeris at this observer,
        //
        //   sunrise = previous_rise(jd)          = JD 2459015.159156623
        //   sunset  = first set after sunrise    = JD 2459015.718493310
        //   daytime = sunset - sunrise           = 0.559336687 d (13.4241 h)
        //   eighth  = daytime / 8                = 0.069917086 d (100.68 min)
        //
        // Sunday's slots are rahu 8 and gulika 7 (Kalaprakashika; Muhurtha
        // Chintamani), so rahu spans [sunrise + 7·eighth, sunset] and gulika
        // [sunrise + 6·eighth, sunrise + 7·eighth) — adjacent, gulika first.
        // The derivation is re-run here from the primitives rather than
        // hardcoded, so this cannot drift from the engine while still
        // constraining it: a wrong anchor or a wrong slot inside
        // `kalam_windows` changes the engine's answer without changing the
        // reference.
        let sunrise =
            vedaksha_astro::riseset::previous_rise(2_459_015.75, 21.3069, -157.8583, 0.0, &|jd| {
                vedaksha_astro::riseset::sun_equatorial_deg(
                    &vedaksha_ephem_core::analytical::AnalyticalProvider,
                    jd,
                )
            })
            .expect("the Sun rises in Honolulu");
        let sunset =
            vedaksha_astro::riseset::sun_rise_set(sunrise, 21.3069, -157.8583, 0.0, &|jd| {
                vedaksha_astro::riseset::sun_equatorial_deg(
                    &vedaksha_ephem_core::analytical::AnalyticalProvider,
                    jd,
                )
            })
            .set
            .expect("and sets again");
        let eighth = (sunset - sunrise) / 8.0;

        let f = |path: [&str; 2]| {
            v["vara"][path[0]][path[1]]
                .as_f64()
                .unwrap_or_else(|| panic!("{path:?} must be a number"))
        };
        let (rahu_start, rahu_end) = (f(["rahu_kalam", "start_jd"]), f(["rahu_kalam", "end_jd"]));
        let (gulika_start, gulika_end) = (
            f(["gulika_kalam", "start_jd"]),
            f(["gulika_kalam", "end_jd"]),
        );

        // (1) Ordering — each window runs forwards.
        assert!(
            rahu_end > rahu_start,
            "rahu ran backwards: {rahu_start} .. {rahu_end}"
        );
        assert!(
            gulika_end > gulika_start,
            "gulika ran backwards: {gulika_start} .. {gulika_end}"
        );

        // (2) Width — each window is exactly one eighth of the daytime.
        // 1e-9 d ≈ 86 µs, far below the ~100 min a whole eighth spans.
        assert!(
            (rahu_end - rahu_start - eighth).abs() < 1e-9,
            "rahu width {} d != one eighth of the daytime {eighth} d",
            rahu_end - rahu_start
        );
        assert!(
            (gulika_end - gulika_start - eighth).abs() < 1e-9,
            "gulika width {} d != one eighth of the daytime {eighth} d",
            gulika_end - gulika_start
        );

        // (3) Anchor — each start is `sunrise + (slot - 1) · eighth` for the
        // slot the response itself reports, so a slot/window mismatch fails.
        let rahu_slot = v["vara"]["rahu_kalam_slot"].as_u64().expect("slot");
        let gulika_slot = v["vara"]["gulika_kalam_slot"].as_u64().expect("slot");
        assert_eq!((rahu_slot, gulika_slot), (8, 7), "Sunday's classical slots");
        #[expect(
            clippy::cast_precision_loss,
            reason = "slot is 1..=8 by construction (Weekday::rahu_kalam_slot / \
                      gulika_kalam_slot are exhaustive matches over literals in that \
                      range), so the u64 -> f64 conversion is exact"
        )]
        let anchor = |slot: u64| sunrise + (slot - 1) as f64 * eighth;
        assert!(
            (rahu_start - anchor(rahu_slot)).abs() < 1e-9,
            "rahu anchored at {rahu_start}, not at slot {rahu_slot}'s {}",
            anchor(rahu_slot)
        );
        assert!(
            (gulika_start - anchor(gulika_slot)).abs() < 1e-9,
            "gulika anchored at {gulika_start}, not at slot {gulika_slot}'s {}",
            anchor(gulika_slot)
        );

        // (4) Both windows lie inside the daytime they divide.
        assert!(gulika_start >= sunrise - 1e-9 && rahu_end <= sunset + 1e-9);
    }

    /// FIX 1. `vara.from_sunrise` must be `true` wherever a sunrise actually
    /// bounds the vara — the mid-latitude case, which is every observer this
    /// tool is normally asked about. Paired with
    /// `compute_panchanga_from_sunrise_is_false_in_the_polar_summer` below:
    /// a flag hardcoded to either constant fails one of the two.
    #[test]
    fn compute_panchanga_from_sunrise_is_true_at_a_mid_latitude() {
        // Chennai, J2000.0. `previous_rise` finds JD 2451544.542324732.
        let chennai = serde_json::json!({
            "jd": 2_451_545.0, "sun": 280.0, "moon": 223.3238,
            "latitude": 13.08, "longitude": 80.27, "tz_offset_minutes": 330
        });
        let v = McpServer::call_compute_panchanga(&chennai).expect("valid input");
        assert_eq!(v["vara"]["from_sunrise"], true);
        // Sanity: a real sunrise was found, so the windows exist too.
        assert!(v["vara"]["rahu_kalam"]["start_jd"].is_number());
    }

    /// FIX 1, the case that matters. Above the Arctic Circle in local summer
    /// the Sun never sets and so never rises: `previous_rise` returns `None`
    /// and the reported `weekday` is the observer's CIVIL weekday, a
    /// different quantity from a vara. Before this flag existed that fallback
    /// was emitted with no error and no marker — the original UT-weekday
    /// defect surviving at high latitude — and `rahu_kalam: null` was not a
    /// usable substitute, since the windows are also null when a sunrise WAS
    /// found but the sunset was not.
    ///
    /// Ny-Ålesund (78.22 N, 15.65 E) at JD 2459016.0 = 2020-06-15 12:00 UT,
    /// midnight sun. Verified by direct call: `previous_rise` there is
    /// `None`. `tz_offset_minutes = 60` (CEST-less Svalbard standard time)
    /// names the fallback Monday — 2020-06-15 was a Monday.
    #[test]
    fn compute_panchanga_from_sunrise_is_false_in_the_polar_summer() {
        let svalbard = serde_json::json!({
            "jd": 2_459_016.0, "sun": 84.0, "moon": 200.0,
            "latitude": 78.22, "longitude": 15.65, "tz_offset_minutes": 60
        });
        let v = McpServer::call_compute_panchanga(&svalbard).expect("valid input");
        assert_eq!(
            v["vara"]["from_sunrise"], false,
            "the midnight sun has no sunrise to reckon a vara from"
        );
        assert_eq!(v["vara"]["weekday"], "Monday", "the civil weekday fallback");

        // The key must be PRESENT and boolean on both branches, not omitted
        // on one — `serde_json` indexing cannot tell absent from null.
        let vara = v["vara"].as_object().expect("vara object");
        assert!(vara.contains_key("from_sunrise"));
        assert!(vara["from_sunrise"].is_boolean());
    }

    /// FIX 2. `search_muhurta` derived its vara at sea level while
    /// `compute_panchanga` was elevation-aware, so at altitude the two tools
    /// disagreed about the weekday for the same instant and observer, with no
    /// parameter a caller could set to reconcile them.
    ///
    /// Lhasa (29.65 N, 91.13 E, 3650 m), tz +480. Derived by direct call, not
    /// restated: the horizon dip at 3650 m is −0.0293·√3650 = −1.7702°, which
    /// puts sunrise on 2020-06-15 at JD 2459015.448311250 instead of the
    /// sea-level JD 2459015.454732473 — 9.2466 minutes earlier. (The review
    /// brief estimated ~8 minutes; the measured figure is 9.25.) Every
    /// instant in between is in one vara for a sea-level observer and the
    /// NEXT vara for the observer actually standing in Lhasa.
    ///
    /// The search window is collapsed to a single instant at the midpoint of
    /// that gap, JD 2459015.451521861, with `min_quality: 0.0` so the one
    /// candidate is kept regardless of score.
    #[test]
    fn search_muhurta_vara_uses_the_supplied_elevation() {
        let at = |elevation_m: f64| {
            serde_json::json!({
                "start_jd": 2_459_015.451_521_861_f64, "end_jd": 2_459_015.451_521_861_f64,
                "latitude": 29.65, "longitude": 91.13,
                "elevation_m": elevation_m, "tz_offset_minutes": 480,
                "min_quality": 0.0
            })
        };
        let sea = McpServer::call_search_muhurta(&at(0.0)).expect("valid input");
        let lhasa = McpServer::call_search_muhurta(&at(3650.0)).expect("valid input");

        assert_eq!(sea["result_count"].as_u64(), Some(1));
        assert_eq!(lhasa["result_count"].as_u64(), Some(1));

        assert_eq!(sea["results"][0]["weekday"], "Sunday");
        assert_eq!(
            lhasa["results"][0]["weekday"], "Monday",
            "elevation_m must reach the vara derivation inside search_muhurta \
             — dropping it (e.g. hardcoding 0.0) makes this Sunday too"
        );

        // The disagreement is not cosmetic: the vara feeds `quality_score`.
        // `assess_muhurta` adds +0.1 for Monday and nothing for Sunday, so
        // the two scores must differ by exactly that.
        let score = |v: &serde_json::Value| v["results"][0]["quality_score"].as_f64().unwrap();
        assert!(
            (score(&lhasa) - score(&sea) - 0.1).abs() < 1e-12,
            "expected the Monday/Sunday weekday term to shift the score by \
             0.1: sea {} vs Lhasa {}",
            score(&sea),
            score(&lhasa)
        );

        // And the answer says which horizon it was computed on.
        assert_eq!(sea["elevation_m"].as_f64(), Some(0.0));
        assert_eq!(lhasa["elevation_m"].as_f64(), Some(3650.0));
    }

    /// FIX 2's other half: the two tools must now AGREE, given the same
    /// observer. Same instant, same coordinates, same elevation — the vara
    /// `compute_panchanga` reports and the vara `search_muhurta` reports for
    /// its single candidate must be the same weekday, at altitude as well as
    /// at sea level.
    #[test]
    fn search_muhurta_and_compute_panchanga_agree_on_the_vara_at_altitude() {
        for elevation_m in [0.0_f64, 3650.0] {
            let jd = 2_459_015.451_521_861_f64;
            let p = McpServer::call_compute_panchanga(&serde_json::json!({
                "jd": jd, "sun": 84.0, "moon": 200.0,
                "latitude": 29.65, "longitude": 91.13,
                "elevation_m": elevation_m, "tz_offset_minutes": 480
            }))
            .expect("valid input");
            let s = McpServer::call_search_muhurta(&serde_json::json!({
                "start_jd": jd, "end_jd": jd,
                "latitude": 29.65, "longitude": 91.13,
                "elevation_m": elevation_m, "tz_offset_minutes": 480,
                "min_quality": 0.0
            }))
            .expect("valid input");
            assert_eq!(
                p["vara"]["weekday"], s["results"][0]["weekday"],
                "the two tools disagreed about the weekday at elevation \
                 {elevation_m} m for one instant and one observer"
            );
        }
    }

    /// The declared elevation bounds must be enforced, not decorative.
    #[test]
    fn compute_panchanga_and_search_muhurta_reject_an_absurd_elevation() {
        let p = serde_json::json!({
            "jd": 2_451_545.0, "sun": 84.0, "moon": 200.0,
            "latitude": 13.08, "longitude": 80.27, "elevation_m": 1e9
        });
        assert!(McpServer::call_compute_panchanga(&p).is_err());
        let s = serde_json::json!({
            "start_jd": 2_451_545.0, "end_jd": 2_451_546.0,
            "latitude": 13.08, "longitude": 80.27, "elevation_m": -1e9
        });
        assert!(McpServer::call_search_muhurta(&s).is_err());
    }

    /// The MCP wiring must actually pass `tz_offset_minutes` through to
    /// `vara_at`, not silently drop it (e.g. always call with 0). Same
    /// instant and observer position as `far_east_and_far_west_cannot_share_a_vara_at_one_instant`
    /// in `vedaksha_vedic::muhurta` (jd 2459015.75, lon 165°E — the far-east
    /// case from a downstream consumer's report), at UTC+11. Confirmed
    /// empirically (not hand-derived): calling `compute_panchanga` at
    /// tz_offset_minutes = +660 returns "Monday"; at the same jd/lat/lon with
    /// tz_offset_minutes forced to 0 it returns "Sunday" — the two must
    /// disagree, or the tz offset supplied by the caller is not reaching
    /// `vara_at`.
    #[test]
    fn compute_panchanga_vara_uses_the_supplied_tz_offset() {
        let with_tz = serde_json::json!({
            "jd": 2_459_015.75, "sun": 84.0, "moon": 200.0,
            "latitude": 0.0, "longitude": 165.0, "tz_offset_minutes": 660
        });
        let without_tz = serde_json::json!({
            "jd": 2_459_015.75, "sun": 84.0, "moon": 200.0,
            "latitude": 0.0, "longitude": 165.0, "tz_offset_minutes": 0
        });
        let v1 = McpServer::call_compute_panchanga(&with_tz).expect("valid input");
        let v2 = McpServer::call_compute_panchanga(&without_tz).expect("valid input");
        assert_eq!(v1["vara"]["weekday"], "Monday");
        assert_eq!(v2["vara"]["weekday"], "Sunday");
        assert_ne!(
            v1["vara"]["weekday"], v2["vara"]["weekday"],
            "tz_offset_minutes must reach vara_at — dropping it must change this result"
        );
    }

    /// Observer coordinates are required for a vara and must be rejected, not
    /// silently defaulted, when out of range.
    #[test]
    fn compute_panchanga_rejects_an_impossible_latitude() {
        let bad = serde_json::json!({
            "jd": 2_451_545.0, "sun": 84.0, "moon": 200.0,
            "latitude": 91.0, "longitude": 0.0
        });
        assert!(McpServer::call_compute_panchanga(&bad).is_err());
    }

    // ── compute_shadbala: the complete form, for a chart ─────────────────────

    const SHADBALA_JD: f64 = 2_461_338.0;

    fn shadbala_args() -> serde_json::Value {
        serde_json::json!({
            "julian_day": SHADBALA_JD, "latitude": 13.08, "longitude": 80.27,
            "ayanamsha": "IndianOfficial", "tz_offset_minutes": 330
        })
    }

    fn f(v: &serde_json::Value) -> f64 {
        v.as_f64()
            .unwrap_or_else(|| panic!("expected a number, got {v}"))
    }

    /// The verse's weak cusp for each graha, read from the NATAL tool's cusps:
    /// an oracle that shares no code with the shadbala handler. The Sun and
    /// Mars the fourth, Jupiter and Mercury the seventh, Saturn the first,
    /// Venus and the Moon the tenth (BPHS 27.7).
    fn weak_cusp(planet: &str, cusps: &[serde_json::Value]) -> f64 {
        let at = |i: usize| f(&cusps[i]);
        match planet {
            "Sun" | "Mars" => at(3),
            "Jupiter" | "Mercury" => at(6),
            "Saturn" => at(0),
            "Venus" | "Moon" => at(9),
            other => panic!("not a graha of shadbala: {other}"),
        }
    }

    #[test]
    fn compute_shadbala_serves_every_part_of_the_chart_natal_serves() {
        let out = McpServer::call_compute_shadbala(&shadbala_args()).expect("a mid-latitude day");
        let natal = McpServer::call_compute_natal(&serde_json::json!({
            "julian_day": SHADBALA_JD, "latitude": 13.08, "longitude": 80.27,
            "ayanamsha": "IndianOfficial"
        }))
        .expect("natal");

        // The same chart: the ayanamsha, the house system and the cusps.
        assert_eq!(out["true_ayanamsha_value"], natal["true_ayanamsha_value"]);
        assert_eq!(out["house_system"], natal["houses"]["system"]);
        assert_eq!(out["julian_day"], SHADBALA_JD);
        let cusps = natal["houses"]["cusps"].as_array().expect("cusps");
        for (key, i) in [("first", 0), ("fourth", 3), ("seventh", 6), ("tenth", 9)] {
            assert_eq!(out["cusps"][key], cusps[i], "{key}");
        }

        let planets = out["planets"].as_array().expect("planets");
        let names: Vec<&str> = planets
            .iter()
            .map(|p| p["planet"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Sun", "Moon", "Mars", "Mercury", "Jupiter", "Venus", "Saturn"
            ]
        );

        for p in planets {
            let name = p["planet"].as_str().unwrap();
            let n = natal["planets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["name"] == name)
                .expect("in the natal chart");

            // Dig Bala: the arc from the weak cusp, the short way, over 3.
            let diff = (f(&n["longitude"]) - weak_cusp(name, cusps)).rem_euclid(360.0);
            let arc = if diff > 180.0 { 360.0 - diff } else { diff };
            assert!((f(&p["dig_bala"]) - arc / 3.0).abs() < 1e-9, "{name} dig");
            // Kendradi Bala from the natal house; the motion from its speed.
            let house = u8::try_from(n["house"].as_u64().unwrap()).unwrap();
            let kendradi = vedaksha_vedic::shadbala::kendradi_bala(house);
            assert!(
                (f(&p["sthana"]["kendradi"]) - kendradi).abs() < 1e-9,
                "{name}"
            );
            assert!((f(&p["motion"]["speed_deg_per_day"]) - f(&n["speed"])).abs() < 1e-12);
            assert!(p["motion"]["state"].is_string());
            // Ayana Bala reads the sayana longitude: the sidereal one put back
            // by the ayanamsha the chart took off (the true value, reported).
            let graha = match name {
                "Sun" => vedaksha_vedic::graha::Graha::Sun,
                "Moon" => vedaksha_vedic::graha::Graha::Moon,
                "Mars" => vedaksha_vedic::graha::Graha::Mars,
                "Mercury" => vedaksha_vedic::graha::Graha::Mercury,
                "Jupiter" => vedaksha_vedic::graha::Graha::Jupiter,
                "Venus" => vedaksha_vedic::graha::Graha::Venus,
                _ => vedaksha_vedic::graha::Graha::Saturn,
            };
            let sayana = f(&n["longitude"]) + f(&natal["true_ayanamsha_value"]);
            let ayana = vedaksha_vedic::shadbala::ayana_bala_khanda(graha, sayana);
            assert!(
                (f(&p["kala"]["ayana"]) - ayana).abs() < 1e-9,
                "{name} ayana"
            );

            // Each total is the sum of its parts, every part present.
            let sum = |obj: &serde_json::Value, keys: &[&str]| -> f64 {
                keys.iter().map(|k| f(&obj[*k])).sum()
            };
            let sthana = sum(
                &p["sthana"],
                &["uccha", "saptavargaja", "ojhayugma", "kendradi", "drekkana"],
            );
            assert!((f(&p["sthana"]["total"]) - sthana).abs() < 1e-9, "{name}");
            let kala = sum(
                &p["kala"],
                &[
                    "nathonnata",
                    "paksha",
                    "tribhaga",
                    "abda",
                    "masa",
                    "vara",
                    "hora",
                    "ayana",
                    "yuddha",
                ],
            );
            assert!((f(&p["kala"]["total"]) - kala).abs() < 1e-9, "{name}");
            let total = sthana
                + f(&p["dig_bala"])
                + kala
                + f(&p["cheshta_bala"])
                + f(&p["naisargika_bala"])
                + f(&p["drik_bala"]);
            assert!((f(&p["total"]) - total).abs() < 1e-9, "{name} total");
            assert!(p["ishta_phala"].is_number() && p["kashta_phala"].is_number());
        }

        // The Hindu day: the engine's own sunrise before the birth, sunset
        // after it, the next sunrise after that; noon UT is 17:30 on the
        // clock, the civil day whose Julian Day Number is the integer JD.
        let m = &out["moment"];
        let (jd, rise, set, next) = (
            f(&m["jd"]),
            f(&m["jd_sunrise"]),
            f(&m["jd_sunset"]),
            f(&m["jd_next_sunrise"]),
        );
        assert_eq!(jd, SHADBALA_JD);
        assert!(rise <= jd && rise < set && set < next && jd < next);
        assert_eq!(m["hindu_day_jdn"], 2_461_338);
    }

    #[test]
    fn compute_shadbala_clock_offset_and_elevation_move_the_hindu_day() {
        let base = McpServer::call_compute_shadbala(&shadbala_args()).expect("ok");
        // Sunrise at Chennai is about 00:30 UT. Seen from UTC-12 that is 12:30
        // on the evening before, so the Hindu day carries the previous date.
        let mut west = shadbala_args();
        west["tz_offset_minutes"] = (-720).into();
        let west = McpServer::call_compute_shadbala(&west).expect("ok");
        assert_eq!(base["moment"]["hindu_day_jdn"], 2_461_338);
        assert_eq!(west["moment"]["hindu_day_jdn"], 2_461_337);
        // The offset moves the day label and nothing else of the moment.
        assert_eq!(base["moment"]["jd_sunrise"], west["moment"]["jd_sunrise"]);

        // At 3650 m the horizon is lowered and the Sun rises sooner and sets
        // later, by minutes.
        let mut high = shadbala_args();
        high["elevation_m"] = 3650.0.into();
        let high = McpServer::call_compute_shadbala(&high).expect("ok");
        let earlier = f(&base["moment"]["jd_sunrise"]) - f(&high["moment"]["jd_sunrise"]);
        let later = f(&high["moment"]["jd_sunset"]) - f(&base["moment"]["jd_sunset"]);
        assert!(
            earlier > 5.0 / 1440.0 && earlier < 15.0 / 1440.0,
            "{earlier}"
        );
        assert!(later > 5.0 / 1440.0 && later < 15.0 / 1440.0, "{later}");
    }

    #[test]
    fn compute_shadbala_refuses_what_it_cannot_serve() {
        let err = |args: serde_json::Value| McpServer::call_compute_shadbala(&args).unwrap_err();

        // The earlier planets-and-flags shape is refused, naming the field.
        let old = err(serde_json::json!({
            "planets": [{ "planet": "Sun", "sign": 2, "longitude": 60.6, "bhava": 10,
                          "speed": 0.9, "average_speed": 1.0 }],
            "is_daytime": true, "moon_phase_waxing": true
        }));
        assert_eq!(old.error_code, "INVALID_PARAMETER");
        assert!(old.message.contains("unknown field"), "{}", old.message);
        assert!(
            old.message.contains("is_daytime") || old.message.contains("planets"),
            "{}",
            old.message
        );

        // The ayanamsha is required, and must be one the engine has.
        let mut missing = shadbala_args();
        missing.as_object_mut().unwrap().remove("ayanamsha");
        let e = err(missing);
        assert_eq!(e.error_code, "INVALID_PARAMETER");
        assert!(e.message.contains("ayanamsha"), "{}", e.message);
        let mut unknown = shadbala_args();
        unknown["ayanamsha"] = "NoSuchSystem".into();
        assert_eq!(err(unknown).error_code, "INVALID_PARAMETER");

        let mut house = shadbala_args();
        house["house_system"] = "Nonsense".into();
        assert_eq!(err(house).error_code, "INVALID_PARAMETER");
        let mut lat = shadbala_args();
        lat["latitude"] = 95.0.into();
        assert_eq!(err(lat).error_code, "INVALID_LATITUDE");

        // The midnight sun: no sunset, so no Hindu day to divide. Named, not
        // a number built on nothing.
        let polar = err(serde_json::json!({
            "julian_day": 2_459_016.0, "latitude": 78.22, "longitude": 15.65,
            "ayanamsha": "IndianOfficial"
        }));
        assert_eq!(polar.error_code, "COMPUTATION_FAILED");
        assert!(polar.message.contains("polar"), "{}", polar.message);
    }

    /// Shadbala is defined on sidereal positions, so the tropical zodiac is
    /// refused rather than answered with a number that reads as Jyotish. Through
    /// the request path, so the error a client sees is the one asserted.
    /// Where Placidus is undefined the chart falls back, and the cusps Dig
    /// Bala reads are the fallback's; the response must say so rather than
    /// label them Placidus alone.
    #[test]
    fn compute_shadbala_reports_the_polar_house_fallback() {
        let at = |latitude: f64| {
            let mut args = shadbala_args();
            args["julian_day"] = 2_460_390.0.into();
            args["latitude"] = latitude.into();
            args["longitude"] = 20.0.into();
            McpServer::call_compute_shadbala(&args).unwrap()
        };
        let polar = at(70.0);
        assert_eq!(polar["polar_fallback"], true, "{}", polar["cusps"]);
        assert_eq!(at(13.0)["polar_fallback"], false);
    }

    #[test]
    fn compute_shadbala_refuses_the_tropical_ayanamsha() {
        for name in ["Tropical", "tropical", "None"] {
            let mut args = shadbala_args();
            args["ayanamsha"] = name.into();
            let e = McpServer::call_compute_shadbala(&args).unwrap_err();
            assert_eq!(e.error_code, "INVALID_PARAMETER", "{name}");
            assert!(e.message.contains("ayanamsha"), "{}", e.message);
            assert!(e.message.contains("sidereal"), "{}", e.message);
        }
        let server = McpServer::new();
        let mut args = shadbala_args();
        args["ayanamsha"] = "Tropical".into();
        let request = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "compute_shadbala", "arguments": args }
        });
        let response: serde_json::Value =
            serde_json::from_str(&server.handle_request(&request.to_string())).unwrap();
        assert_eq!(
            tool_error(&response)["error_code"],
            "INVALID_PARAMETER",
            "{response}"
        );
        // A sidereal system on the same moment is still served.
        assert!(McpServer::call_compute_shadbala(&shadbala_args()).is_ok());
    }

    #[test]
    fn compute_shadbala_house_system_changes_the_cusps_it_reads() {
        let placidus = McpServer::call_compute_shadbala(&shadbala_args()).expect("ok");
        let mut whole = shadbala_args();
        whole["house_system"] = "WholeSign".into();
        let whole = McpServer::call_compute_shadbala(&whole).expect("ok");
        assert_eq!(whole["house_system"], "WholeSign");
        assert_ne!(placidus["cusps"]["tenth"], whole["cusps"]["tenth"]);
        // Whole-sign cusps are the start of a sign.
        assert!((f(&whole["cusps"]["first"]) % 30.0).abs() < 1e-9);
    }

    // ── compute_dasha: Yogini rounds, Chara antardashas, the Jaimini dashas ──

    fn dasha(args: &serde_json::Value) -> serde_json::Value {
        McpServer::call_compute_dasha(args).expect("a valid dasha request")
    }

    fn dasha_err(args: &serde_json::Value) -> McpError {
        McpServer::call_compute_dasha(args).unwrap_err()
    }

    #[test]
    fn yogini_rounds_and_until_extend_the_tree_by_whole_rounds() {
        let base = serde_json::json!({
            "system": "Yogini", "moon_longitude": 45.0, "birth_jd": 2_451_545.0, "levels": 1
        });
        let with = |k: &str, v: serde_json::Value| {
            let mut a = base.clone();
            a[k] = v;
            a
        };
        let one = dasha(&base);
        assert_eq!(one["maha_periods"].as_array().unwrap().len(), 8);

        // Three rounds: 24 mahas, each carrying its round; every later round
        // is 1 + 2 + ... + 8 = 36 whole years of 365.25 days.
        let three = dasha(&with("rounds", 3.into()));
        let m = three["maha_periods"].as_array().unwrap();
        assert_eq!(m.len(), 24);
        assert_eq!(m[0]["round"], 1);
        assert_eq!(m[8]["round"], 2);
        assert_eq!(m[23]["round"], 3);
        let year = 36.0 * 365.25;
        assert!((f(&m[15]["end_jd"]) - f(&m[7]["end_jd"]) - year).abs() < 1e-6);
        assert!((f(&m[23]["end_jd"]) - f(&m[15]["end_jd"]) - year).abs() < 1e-6);
        // The first round is exactly the default tree's.
        assert_eq!(&m[..8], &one["maha_periods"].as_array().unwrap()[..]);

        // A horizon inside the first round gives that round; one 40 years out
        // takes round 2 whole (round 1 ends before the 36th year).
        let inside = dasha(&with("until", 2_451_545.0.into()));
        assert_eq!(inside, one);
        let two = dasha(&with("until", (2_451_545.0 + 40.0 * 365.25).into()));
        assert_eq!(two["maha_periods"].as_array().unwrap().len(), 16);
        // The cap holds however far the horizon is.
        let far = dasha(&with("until", 2_597_000.0.into()));
        assert_eq!(
            far["maha_periods"].as_array().unwrap().len(),
            8 * usize::from(vedaksha_vedic::dasha::yogini::MAX_YOGINI_ROUNDS)
        );
    }

    #[test]
    fn yogini_options_are_refused_where_they_do_not_apply_or_disagree() {
        let yogini = |extra: serde_json::Value| {
            let mut a = serde_json::json!({
                "system": "Yogini", "moon_longitude": 45.0, "birth_jd": 2_451_545.0
            });
            for (k, v) in extra.as_object().unwrap() {
                a[k] = v.clone();
            }
            dasha_err(&a)
        };
        let max = vedaksha_vedic::dasha::yogini::MAX_YOGINI_ROUNDS;
        for bad in [0, i32::from(max) + 1] {
            let e = yogini(serde_json::json!({ "rounds": bad }));
            assert_eq!(e.error_code, "INVALID_PARAMETER", "rounds {bad}");
            assert!(e.message.contains("rounds"));
        }
        let both = yogini(serde_json::json!({ "rounds": 2, "until": 2_460_000.0 }));
        assert!(both.message.contains("until"), "{}", both.message);

        // On a system that has no rounds the option would move nothing: refused.
        let e = dasha_err(&serde_json::json!({
            "system": "Vimshottari", "moon_longitude": 45.0,
            "birth_jd": 2_451_545.0, "rounds": 2
        }));
        assert_eq!(e.error_code, "INVALID_PARAMETER");
        assert!(e.message.contains("Yogini"), "{}", e.message);
    }

    #[test]
    fn chara_antardashas_are_opt_in_and_leave_the_mahadashas_untouched() {
        let args = |extra: &str| -> serde_json::Value {
            serde_json::from_str(&format!(
                r#"{{"system":"Chara","lagna_sign":10,"birth_jd":2451545.0,{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}{extra}}}"#
            ))
            .unwrap()
        };
        let plain = dasha(&args(""));
        let with = dasha(&args(r#","antardashas":true"#));
        let (p, w) = (
            plain["periods"].as_array().unwrap(),
            with["periods"].as_array().unwrap(),
        );
        assert_eq!(p.len(), 12);
        assert_eq!(w.len(), 12);
        for (a, b) in p.iter().zip(w) {
            assert!(a.get("antar").is_none(), "off by default: {a}");
            for k in [
                "sign_index",
                "sign_name",
                "start_jd",
                "end_jd",
                "duration_years",
            ] {
                assert_eq!(a[k], b[k], "{k}");
            }
            // Twelve antardashas, a twelfth of the period each, tiling it.
            let antar = b["antar"].as_array().expect("twelve antardashas");
            assert_eq!(antar.len(), 12);
            assert!((f(&antar[0]["start_jd"]) - f(&b["start_jd"])).abs() < 1e-9);
            assert!((f(&antar[11]["end_jd"]) - f(&b["end_jd"])).abs() < 1e-6);
            for pair in antar.windows(2) {
                assert!((f(&pair[0]["end_jd"]) - f(&pair[1]["start_jd"])).abs() < 1e-9);
            }
            for x in antar {
                assert!((f(&x["duration_years"]) - f(&b["duration_years"]) / 12.0).abs() < 1e-9);
            }
            let mut signs: Vec<u64> = antar
                .iter()
                .map(|x| x["sign_index"].as_u64().unwrap())
                .collect();
            signs.sort_unstable();
            signs.dedup();
            assert_eq!(signs.len(), 12, "each rashi once");
        }
        // Not for a system that already has levels.
        let e = dasha_err(&serde_json::json!({
            "system": "Vimshottari", "moon_longitude": 45.0,
            "birth_jd": 2_451_545.0, "antardashas": true
        }));
        assert!(e.message.contains("Chara"), "{}", e.message);
    }

    /// Lagna Aries. Sun 29 Aries, Moon 5 Cancer, Mars 10 Cancer, Mercury 8
    /// Taurus, Jupiter 12 Sagittarius, Venus 3 Gemini, Saturn 4 Leo, Rahu 20
    /// Pisces (so Ketu 20 Virgo). The Sun has the most degrees, so he is the
    /// atmakaraka. The lords of the sixth, eighth and twelfth are Mercury, Mars
    /// (with Ketu) and Jupiter; of those only Jupiter stands in an odd rashi
    /// inside the six rashis behind the base (Aries, holding the Sun, is the
    /// stronger of Aries and Libra). Brahma is Jupiter, in Sagittarius.
    fn brahma_chart() -> serde_json::Value {
        serde_json::json!({
            "lagna_sign": 0, "birth_jd": 2_451_545.0,
            "graha_longitudes": {
                "sun": 29.0, "moon": 95.0, "mars": 100.0, "mercury": 38.0,
                "jupiter": 252.0, "venus": 63.0, "saturn": 124.0, "rahu": 350.0
            }
        })
    }

    /// The same chart with Mercury in Aries beside the Sun and Jupiter in
    /// Cancer: the exclusive window leaves no candidate, so no Brahma.
    fn no_brahma_chart() -> serde_json::Value {
        let mut c = brahma_chart();
        c["graha_longitudes"]["mercury"] = 8.0.into();
        c["graha_longitudes"]["jupiter"] = 112.0.into();
        c
    }

    fn with_system(mut args: serde_json::Value, system: &str) -> serde_json::Value {
        args["system"] = system.into();
        args
    }

    #[test]
    fn sthira_runs_from_the_brahma_rashi_by_modality() {
        let d = dasha(&with_system(brahma_chart(), "Sthira"));
        assert_eq!(d["no_brahma"], false);
        assert_eq!(d["brahma"], "Jupiter");
        assert_eq!(d["anchor_sign"], 8);
        // Sagittarius is an odd rashi: forward. Years by modality (dual 9,
        // movable 7, fixed 8) from Sagittarius: 9, 7, 8, 9, 7, 8, ... = 96.
        assert_eq!(d["direction"], "Zodiacal");
        let periods = d["periods"].as_array().unwrap();
        let signs: Vec<u64> = periods
            .iter()
            .map(|p| p["sign_index"].as_u64().unwrap())
            .collect();
        assert_eq!(signs, [8, 9, 10, 11, 0, 1, 2, 3, 4, 5, 6, 7]);
        let years: Vec<f64> = periods.iter().map(|p| f(&p["duration_years"])).collect();
        assert_eq!(
            years,
            [9.0, 7.0, 8.0, 9.0, 7.0, 8.0, 9.0, 7.0, 8.0, 9.0, 7.0, 8.0]
        );
        assert!((f(&periods[0]["start_jd"]) - 2_451_545.0).abs() < 1e-9);
        assert!((f(&periods[0]["end_jd"]) - 2_451_545.0 - 9.0 * 365.25).abs() < 1e-9);
        assert_eq!(periods[0]["antar"].as_array().unwrap().len(), 12);
        // niryana_shoola spells the same as NiryanaShoola.
        assert!(McpServer::call_compute_dasha(&with_system(brahma_chart(), "sthira")).is_ok());
    }

    #[test]
    fn sthira_with_no_brahma_says_so_and_is_not_an_error() {
        let d = McpServer::call_compute_dasha(&with_system(no_brahma_chart(), "Sthira"))
            .expect("a chart without a Brahma is a result");
        assert_eq!(d["no_brahma"], true);
        assert!(d["brahma"].is_null() && d["anchor_sign"].is_null() && d["direction"].is_null());
        assert_eq!(d["periods"].as_array().unwrap().len(), 0);
        let message = d["message"].as_str().expect("a message");
        assert!(message.contains("No Brahma graha"), "{message}");
        // The same is said for Maheshwara, which reads the sthira dasha, with
        // the graha that does not depend on Brahma still given.
        let m = McpServer::call_compute_dasha(&with_system(no_brahma_chart(), "Maheshwara"))
            .expect("a result");
        assert_eq!(m["no_brahma"], true);
        assert!(m["message"].as_str().unwrap().contains("No Brahma graha"));
        assert!(m["maheshwara"].is_string() && m["rashi"].is_number());
        assert!(m.get("period").is_none());
    }

    #[test]
    fn niryana_shoola_runs_the_trikona_groups_from_the_stronger_of_lagna_and_seventh() {
        // Aries holds the Sun and Libra nothing: Aries is stronger, an odd
        // rashi, so forward. The groups (Jaimini 2.4.15) are the anchor, its
        // fifth and ninth, then the next rashi's trikona, and so on: 0, 4, 8,
        // 1, 5, 9, 2, 6, 10, 3, 7, 11, in sthira years (7, 8, 9 by modality),
        // 96 in all.
        for spelling in ["NiryanaShoola", "niryana_shoola"] {
            let d = dasha(&with_system(brahma_chart(), spelling));
            assert_eq!(d["anchor_sign"], 0);
            assert_eq!(d["direction"], "Zodiacal");
            let periods = d["periods"].as_array().unwrap();
            let signs: Vec<u64> = periods
                .iter()
                .map(|p| p["sign_index"].as_u64().unwrap())
                .collect();
            assert_eq!(signs, [0, 4, 8, 1, 5, 9, 2, 6, 10, 3, 7, 11]);
            let total: f64 = periods.iter().map(|p| f(&p["duration_years"])).sum();
            assert!((total - 96.0).abs() < 1e-12);
            assert_eq!(periods[3]["antar"].as_array().unwrap().len(), 12);
        }
    }

    #[test]
    fn maheshwara_reads_the_life_span_from_the_sthira_dasha() {
        let d = dasha(&with_system(brahma_chart(), "Maheshwara"));
        assert_eq!(d["no_brahma"], false);
        let sthira = dasha(&with_system(brahma_chart(), "Sthira"));
        let periods = sthira["periods"].as_array().unwrap();
        let rashi = d["rashi"].as_u64().unwrap();
        // The span is the years of the sthira periods up to and including the
        // one of Maheshwara's rashi (Jaimini 2.1.58), and that period, with
        // its antardashas, is the one served.
        let index = periods
            .iter()
            .position(|p| p["sign_index"] == rashi)
            .unwrap();
        let span: f64 = periods[..=index]
            .iter()
            .map(|p| f(&p["duration_years"]))
            .sum();
        assert!((f(&d["life_span_years"]) - span).abs() < 1e-12);
        assert_eq!(d["period"], periods[index]);
        // The death antardashas are exactly those in the trikona of the
        // eighth lord's rashi (2.1.59).
        let trikona: Vec<u64> = d["death_trikona"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_u64().unwrap())
            .collect();
        let antar = d["period"]["antar"].as_array().unwrap();
        let expected: Vec<usize> = (0..antar.len())
            .filter(|&i| trikona.contains(&antar[i]["sign_index"].as_u64().unwrap()))
            .collect();
        let got: Vec<usize> = d["death_antars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| usize::try_from(x.as_u64().unwrap()).unwrap())
            .collect();
        assert_eq!(got, expected);
        assert!(
            !got.is_empty(),
            "a trikona of three rashis is met in twelve antardashas"
        );
    }

    #[test]
    fn the_atmakaraka_scheme_reaches_sthira_and_the_longitudes_are_checked() {
        // Rahu at 29.9 Pisces reflects to 0.1 degrees under the 8-karaka
        // scheme, so it does not change the atmakaraka here; an inapplicable
        // scheme is refused, as is a bad value.
        let bad_scheme = dasha_err(&with_system(
            {
                let mut c = brahma_chart();
                c["karaka_scheme"] = "9".into();
                c
            },
            "Sthira",
        ));
        assert!(bad_scheme.message.contains("karaka_scheme"));

        // Rahu at 0.5 degrees of Pisces reflects to 29.5 degrees under the
        // 8-karaka scheme, past the Sun's 29: Rahu is then the atmakaraka, in
        // Pisces, and Maheshwara is drawn from the eighth and twelfth from
        // Pisces (the lords of Libra and Aquarius: Venus, Saturn or Rahu). In
        // the 7-karaka scheme the Sun is, in Aries, and the eighth lord of
        // Aries's Scorpio is Mars or Ketu. The two cannot agree.
        let maheshwara = |scheme: Option<&str>| {
            let mut c = brahma_chart();
            c["graha_longitudes"]["rahu"] = 330.5.into();
            if let Some(scheme) = scheme {
                c["karaka_scheme"] = scheme.into();
            }
            dasha(&with_system(c, "Maheshwara"))["maheshwara"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let seven = maheshwara(None);
        assert_eq!(seven, maheshwara(Some("7")), "7 is the default");
        assert!(["Mars", "Ketu"].contains(&seven.as_str()), "{seven}");
        let eight = maheshwara(Some("8"));
        assert!(
            ["Venus", "Saturn", "Rahu"].contains(&eight.as_str()),
            "{eight}"
        );
        let wrong_system = dasha_err(&serde_json::json!({
            "system": "Vimshottari", "moon_longitude": 45.0,
            "birth_jd": 2_451_545.0, "karaka_scheme": "8"
        }));
        assert!(
            wrong_system.message.contains("Sthira"),
            "{}",
            wrong_system.message
        );
        assert!(
            McpServer::call_compute_dasha(&with_system(
                {
                    let mut c = brahma_chart();
                    c["karaka_scheme"] = "8".into();
                    c
                },
                "Sthira"
            ))
            .is_ok()
        );

        // graha_longitudes is required and checked field by field.
        let mut no_longitudes = with_system(brahma_chart(), "Sthira");
        no_longitudes
            .as_object_mut()
            .unwrap()
            .remove("graha_longitudes");
        assert!(
            dasha_err(&no_longitudes)
                .message
                .contains("graha_longitudes")
        );
        let mut out_of_range = with_system(brahma_chart(), "Sthira");
        out_of_range["graha_longitudes"]["mars"] = 360.0.into();
        assert!(
            dasha_err(&out_of_range)
                .message
                .contains("graha_longitudes.mars")
        );
        let mut missing_rahu = with_system(brahma_chart(), "Maheshwara");
        missing_rahu["graha_longitudes"]
            .as_object_mut()
            .unwrap()
            .remove("rahu");
        assert!(
            dasha_err(&missing_rahu)
                .message
                .contains("graha_longitudes.rahu")
        );
        // Signs are not the input here, and both are not accepted.
        let mut both = with_system(brahma_chart(), "NiryanaShoola");
        both["graha_signs"] = serde_json::from_str::<serde_json::Value>(&format!(
            "{{{AQUARIUS_LAGNA_GRAHA_SIGNS_JSON}}}"
        ))
        .unwrap()["graha_signs"]
            .clone();
        assert!(dasha_err(&both).message.contains("graha_longitudes"));
        // Ketu is derived, not accepted.
        let mut ketu = with_system(brahma_chart(), "Sthira");
        ketu["graha_longitudes"]["ketu"] = 170.0.into();
        assert_eq!(dasha_err(&ketu).error_code, "INVALID_PARAMETER");
    }
}

/// The dual-era surface: legacy `initialize` negotiation, modern per-request
/// `_meta`, `server/discover`, `ping`, and the header rules of the Streamable
/// HTTP transport.
#[cfg(test)]
mod dual_era_tests {
    use super::*;
    use serde_json::{Value, json};

    const MODERN: &str = "2026-07-28";

    /// Send one request through `handle_request` and parse the response.
    fn rpc(request: &Value) -> Value {
        serde_json::from_str(&McpServer::new().handle_request(&request.to_string())).unwrap()
    }

    /// The `_meta` a 2026-07-28 client attaches to every request.
    fn meta(version: &str) -> Value {
        json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
        })
    }

    /// A modern request: `params` with the per-request `_meta` merged in.
    fn modern(method: &str, mut params: Value) -> Value {
        params["_meta"] = meta(MODERN);
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    }

    fn legacy(method: &str, params: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    }

    fn initialize(requested: &str) -> Value {
        rpc(&legacy("initialize", json!({"protocolVersion": requested})))
    }

    /// Send a POST body through `handle_http` with the given headers.
    fn http(body: &Value, headers: &HttpHeaders<'_>) -> (u16, Value) {
        let reply = McpServer::new().handle_http(&body.to_string(), headers);
        let parsed = reply
            .body
            .map_or(Value::Null, |b| serde_json::from_str(&b).unwrap());
        (reply.status, parsed)
    }

    /// The headers a conforming modern client sends for `method`.
    fn headers_for<'a>(method: &'a str, name: Option<&'a str>) -> HttpHeaders<'a> {
        HttpHeaders {
            protocol_version: Some(MODERN),
            mcp_method: Some(method),
            mcp_name: name,
        }
    }

    const NATAL_ARGS: &str = r#"{"julian_day":2451545.0,"latitude":28.6,"longitude":77.2}"#;

    fn natal_call(modern_era: bool) -> Value {
        let params = json!({
            "name": "compute_natal_chart",
            "arguments": serde_json::from_str::<Value>(NATAL_ARGS).unwrap(),
        });
        if modern_era {
            modern("tools/call", params)
        } else {
            legacy("tools/call", params)
        }
    }

    // ── legacy initialize: negotiation ───────────────────────────────────────

    #[test]
    fn initialize_echoes_every_supported_legacy_version() {
        for v in protocol::LEGACY_VERSIONS {
            assert_eq!(initialize(v)["result"]["protocolVersion"], v);
        }
    }

    #[test]
    fn initialize_with_an_unknown_version_falls_back_to_the_latest_legacy_one() {
        for requested in ["1900-01-01", "2027-01-01", "1.0.0", "garbage", ""] {
            assert_eq!(
                initialize(requested)["result"]["protocolVersion"],
                "2025-11-25",
                "requested {requested:?}"
            );
        }
        // No version at all, and no params at all.
        assert_eq!(
            rpc(&legacy("initialize", json!({})))["result"]["protocolVersion"],
            "2025-11-25"
        );
        assert_eq!(
            rpc(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"}))["result"]["protocolVersion"],
            "2025-11-25"
        );
    }

    #[test]
    fn initialize_never_answers_with_the_modern_revision() {
        // `initialize` does not exist in 2026-07-28, so an InitializeResult
        // that named it would contradict itself.
        assert_eq!(
            initialize(MODERN)["result"]["protocolVersion"],
            "2025-11-25"
        );
    }

    #[test]
    fn initialize_for_a_revision_we_omit_negotiates_down_to_one_the_client_knows() {
        // 2025-03-26 requires batch support, which this server lacks, so it is
        // not offered; a client asking for it knows 2024-11-05 as well.
        assert_eq!(
            initialize("2025-03-26")["result"]["protocolVersion"],
            "2024-11-05"
        );
    }

    #[test]
    fn initialize_is_legacy_even_when_the_request_carries_modern_meta() {
        let resp = rpc(&modern(
            "initialize",
            json!({"protocolVersion": "2025-06-18"}),
        ));
        assert_eq!(resp["result"]["protocolVersion"], "2025-06-18");
        assert!(resp["result"].get("resultType").is_none());
    }

    #[test]
    fn initialize_reports_the_server_and_the_tools_capability() {
        let result = initialize("2025-11-25")["result"].clone();
        assert_eq!(result["serverInfo"]["name"], "vedaksha-mcp");
        assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(result["capabilities"]["tools"].is_object());
    }

    // ── legacy responses are unchanged ───────────────────────────────────────

    #[test]
    fn legacy_results_carry_none_of_the_modern_fields() {
        let results = [
            initialize("2025-11-25")["result"].clone(),
            rpc(&legacy("tools/list", json!({})))["result"].clone(),
            rpc(&natal_call(false))["result"].clone(),
            rpc(&legacy("ping", json!({})))["result"].clone(),
        ];
        for result in results {
            for key in ["resultType", "ttlMs", "cacheScope", "_meta"] {
                assert!(result.get(key).is_none(), "{key} leaked into {result}");
            }
        }
    }

    #[test]
    fn legacy_tools_list_is_exactly_the_tool_array() {
        let result = rpc(&legacy("tools/list", Value::Null))["result"].clone();
        let keys: Vec<&String> = result.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["tools"]);
    }

    #[test]
    fn legacy_requests_need_no_initialize_first() {
        // The Python library, the wasm parity tests and the oracle fixtures
        // all call `tools/call` cold.
        let resp = rpc(&natal_call(false));
        assert!(resp["result"]["content"][0]["text"].is_string(), "{resp}");
    }

    // ── ping ─────────────────────────────────────────────────────────────────

    #[test]
    fn ping_answers_an_empty_result() {
        // Legacy revisions require it: "MUST respond promptly with an empty
        // response".
        let resp = rpc(&json!({"jsonrpc": "2.0", "id": "p", "method": "ping"}));
        assert_eq!(resp["id"], "p");
        assert_eq!(resp["result"], json!({}));
    }

    #[test]
    fn modern_ping_is_an_unknown_method() {
        // Revision 2026-07-28 removed it.
        let (status, body) = http(&modern("ping", json!({})), &headers_for("ping", None));
        assert_eq!(status, 404);
        assert_eq!(body["error"]["code"], METHOD_NOT_FOUND);
    }

    // ── modern requests ──────────────────────────────────────────────────────

    #[test]
    fn modern_tools_list_carries_the_modern_fields() {
        let result = rpc(&modern("tools/list", json!({})))["result"].clone();
        assert_eq!(result["resultType"], "complete");
        assert_eq!(result["ttlMs"], protocol::CACHE_TTL_MS);
        assert_eq!(result["cacheScope"], "public");
        let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
        assert_eq!(info["name"], "vedaksha-mcp");
        assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            result["tools"].as_array().unwrap().len(),
            crate::tools::tool_definitions().len()
        );
    }

    #[test]
    fn tools_list_order_is_deterministic_and_the_registry_order() {
        let names = |resp: &Value| -> Vec<String> {
            resp["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect()
        };
        let first = rpc(&modern("tools/list", json!({})));
        let second = rpc(&modern("tools/list", json!({})));
        assert_eq!(first["result"]["tools"], second["result"]["tools"]);
        let registry: Vec<String> = crate::tools::tool_definitions()
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert_eq!(names(&first), registry);
        // The legacy list is the same tools in the same order.
        assert_eq!(names(&rpc(&legacy("tools/list", Value::Null))), registry);
    }

    #[test]
    fn server_discover_has_the_documented_shape() {
        let resp = rpc(&modern("server/discover", json!({})));
        let result = &resp["result"];
        assert_eq!(resp["id"], 1);
        assert_eq!(result["resultType"], "complete");
        assert_eq!(
            result["supportedVersions"],
            json!(["2026-07-28", "2025-11-25", "2025-06-18", "2024-11-05"])
        );
        assert!(result["capabilities"]["tools"].is_object());
        let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
        assert_eq!(info["name"], "vedaksha-mcp");
        assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(result["ttlMs"], protocol::CACHE_TTL_MS);
        assert_eq!(result["cacheScope"], "public");
        // Not an initialize result.
        assert!(result.get("protocolVersion").is_none());
    }

    #[test]
    fn server_discover_lists_exactly_the_versions_negotiation_and_errors_use() {
        let listed =
            rpc(&modern("server/discover", json!({})))["result"]["supportedVersions"].clone();
        let refused = rpc(&modern_with_version("server/discover", "1900-01-01"))["error"]["data"]
            ["supported"]
            .clone();
        assert_eq!(listed, refused);
    }

    #[test]
    fn server_discover_is_answered_without_meta_too() {
        // How a client reads `supportedVersions` before it knows any version.
        let result = rpc(&legacy("server/discover", json!({})))["result"].clone();
        assert_eq!(result["resultType"], "complete");
        assert!(result["supportedVersions"].is_array());
    }

    /// A modern-shaped request naming `version`.
    fn modern_with_version(method: &str, version: &str) -> Value {
        json!({
            "jsonrpc": "2.0", "id": 1, "method": method,
            "params": {"_meta": meta(version)},
        })
    }

    #[test]
    fn a_supported_modern_version_is_served() {
        let resp = rpc(&modern_with_version("tools/list", MODERN));
        assert!(resp["result"]["tools"].is_array(), "{resp}");
    }

    #[test]
    fn an_unsupported_modern_version_is_error_32022_listing_what_is_served() {
        // A future revision, an unknown one, and one this server once
        // negotiated down to but does not list (`2025-03-26`). A listed legacy
        // revision is not here: it is served, see
        // `every_version_the_unsupported_error_offers_is_then_served`.
        for requested in ["2027-01-01", "1900-01-01", "2025-03-26"] {
            let resp = rpc(&modern_with_version("tools/list", requested));
            assert!(resp.get("result").is_none(), "{resp}");
            assert_eq!(resp["id"], 1);
            assert_eq!(resp["error"]["code"], UNSUPPORTED_PROTOCOL_VERSION);
            assert_eq!(resp["error"]["code"], -32022);
            assert_eq!(resp["error"]["message"], "Unsupported protocol version");
            assert_eq!(
                resp["error"]["data"]["supported"],
                json!(["2026-07-28", "2025-11-25", "2025-06-18", "2024-11-05"])
            );
            assert_eq!(resp["error"]["data"]["requested"], requested);
        }
    }

    #[test]
    fn the_version_is_checked_before_the_capabilities() {
        // What a request must carry depends on the revision it names, so a
        // request naming an unknown one is refused for that, not for lacking
        // fields that revision might not require.
        let resp = rpc(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list",
            "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}},
        }));
        assert_eq!(resp["error"]["code"], -32022);
    }

    /// The request form `modern_with_version` builds, as `tools/call` for a
    /// tool that exists and whose arguments are valid.
    fn natal_call_naming(version: &str) -> Value {
        let mut call = natal_call(true);
        call["params"]["_meta"] = meta(version);
        call
    }

    #[test]
    fn every_version_the_unsupported_error_offers_is_then_served() {
        // The retry the spec tells a client to make: take a version from
        // `data.supported` and resend the same request. None of them may come
        // back as -32022 again, or the client loops.
        let supported =
            rpc(&modern_with_version("tools/list", "1900-01-01"))["error"]["data"]["supported"]
                .clone();
        let supported: Vec<String> = serde_json::from_value(supported).unwrap();
        assert_eq!(supported, protocol::supported_versions());
        assert!(
            supported.len() > protocol::MODERN_VERSIONS.len(),
            "the premise: the list names legacy revisions as well"
        );
        for v in &supported {
            for (request, name) in [
                (modern_with_version("tools/list", v), None),
                (natal_call_naming(v), Some("compute_natal_chart")),
            ] {
                // As a bare JSON-RPC message (stdio).
                let resp = rpc(&request);
                assert!(resp.get("error").is_none(), "{v}: {resp}");
                assert!(resp["result"].is_object(), "{v}: {resp}");

                // Over HTTP, with the headers a client that names `v` sends.
                let method = request["method"].as_str().unwrap();
                let headers = HttpHeaders {
                    protocol_version: Some(v),
                    mcp_method: Some(method),
                    mcp_name: name,
                };
                let (status, body) = http(&request, &headers);
                assert_eq!(status, 200, "{v}: {body}");
                assert!(body.get("error").is_none(), "{v}: {body}");
            }
        }
    }

    #[test]
    fn a_legacy_version_in_meta_is_served_in_that_revisions_shape() {
        for v in protocol::LEGACY_VERSIONS {
            // No `clientCapabilities`: that field is this revision's, and a
            // legacy revision does not require it.
            let list = rpc(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/list",
                "params": {"_meta": {protocol::META_PROTOCOL_VERSION: v}},
            }));
            assert_eq!(
                list["result"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .collect::<Vec<_>>(),
                ["tools"],
                "{v}: no modern field may appear: {list}"
            );
            let call = rpc(&natal_call_naming(v));
            let result = call["result"].as_object().unwrap();
            for modern_field in ["resultType", "ttlMs", "cacheScope", "_meta"] {
                assert!(!result.contains_key(modern_field), "{v}: {modern_field}");
            }
            // The methods of that revision, not this one: `ping` exists.
            let ping = rpc(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "ping",
                "params": {"_meta": meta(v)},
            }));
            assert_eq!(ping["result"], json!({}), "{v}");
        }
    }

    #[test]
    fn a_legacy_version_in_meta_over_http_is_never_a_4xx_for_the_modern_rules() {
        let list = modern_with_version("tools/list", "2025-11-25");
        // No `Mcp-Method`, no header at all: a legacy revision sent none.
        for headers in [
            HttpHeaders::default(),
            HttpHeaders {
                protocol_version: Some("2025-11-25"),
                ..HttpHeaders::default()
            },
        ] {
            assert_eq!(http(&list, &headers).0, 200);
        }
        // An unknown method is a 200 JSON-RPC error here, as in the legacy era.
        let unknown = modern_with_version("no/such", "2025-11-25");
        let (status, body) = http(&unknown, &HttpHeaders::default());
        assert_eq!(
            (status, &body["error"]["code"]),
            (200, &json!(METHOD_NOT_FOUND))
        );
        // Nor is the absence of `clientCapabilities`.
        let mut bare = modern_with_version("tools/list", "2025-11-25");
        bare["params"]["_meta"] = json!({protocol::META_PROTOCOL_VERSION: "2025-11-25"});
        assert_eq!(http(&bare, &HttpHeaders::default()).0, 200);
    }

    #[test]
    fn a_header_that_disagrees_with_a_legacy_version_in_meta_is_400_header_mismatch() {
        let list = modern_with_version("tools/list", "2025-11-25");
        for sent in ["2025-06-18", MODERN, "1900-01-01"] {
            let headers = HttpHeaders {
                protocol_version: Some(sent),
                mcp_method: Some("tools/list"),
                mcp_name: None,
            };
            let (status, body) = http(&list, &headers);
            assert_eq!(status, 400, "{sent}");
            assert_eq!(body["error"]["code"], HEADER_MISMATCH, "{sent}");
        }
    }

    #[test]
    fn a_modern_request_without_client_capabilities_is_invalid_params() {
        for caps in [None, Some(json!("not an object")), Some(json!(null))] {
            let mut meta = json!({"io.modelcontextprotocol/protocolVersion": MODERN});
            if let Some(caps) = caps {
                meta["io.modelcontextprotocol/clientCapabilities"] = caps;
            }
            let resp = rpc(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/list",
                "params": {"_meta": meta},
            }));
            assert_eq!(resp["error"]["code"], INVALID_PARAMS, "{resp}");
            assert!(
                resp["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("clientCapabilities")
            );
        }
    }

    #[test]
    fn a_non_string_meta_version_is_invalid_params() {
        let resp = rpc(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list",
            "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": 20260728}},
        }));
        assert_eq!(resp["error"]["code"], INVALID_PARAMS, "{resp}");
    }

    #[test]
    fn a_modern_tool_call_is_the_legacy_call_plus_the_modern_fields() {
        let legacy_result = rpc(&natal_call(false))["result"].clone();
        let modern_result = rpc(&natal_call(true))["result"].clone();
        assert_eq!(modern_result["resultType"], "complete");
        assert_eq!(
            modern_result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "vedaksha-mcp"
        );
        // A call result is not cacheable.
        assert!(modern_result.get("ttlMs").is_none());
        assert!(modern_result.get("cacheScope").is_none());
        // The computed content is identical, text and structure.
        assert_eq!(modern_result["content"], legacy_result["content"]);
        assert_eq!(
            modern_result.get("structuredContent"),
            legacy_result.get("structuredContent")
        );
    }

    #[test]
    fn tool_errors_keep_their_code_in_the_modern_era() {
        let resp = rpc(&modern(
            "tools/call",
            json!({"name": "no_such_tool", "arguments": {}}),
        ));
        assert_eq!(resp["error"]["code"], INVALID_PARAMS);
    }

    // ── Streamable HTTP: handle_http ─────────────────────────────────────────

    #[test]
    fn a_fully_headered_modern_request_is_200() {
        let (status, body) = http(
            &modern("tools/list", json!({})),
            &headers_for("tools/list", None),
        );
        assert_eq!(status, 200);
        assert_eq!(body["result"]["resultType"], "complete");
    }

    #[test]
    fn a_notification_is_202_with_no_body_and_needs_no_header() {
        let reply = McpServer::new().handle_http(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &HttpHeaders::default(),
        );
        assert_eq!(
            reply,
            HttpReply {
                status: 202,
                body: None
            }
        );
    }

    #[test]
    fn a_modern_request_without_the_protocol_version_header_is_400_header_mismatch() {
        let headers = HttpHeaders {
            protocol_version: None,
            ..headers_for("tools/list", None)
        };
        let (status, body) = http(&modern("tools/list", json!({})), &headers);
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], HEADER_MISMATCH);
        assert_eq!(body["error"]["code"], -32020);
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("MCP-Protocol-Version")
        );
        // The refusal answers the request, so it carries its id.
        assert_eq!(body["id"], 1);
    }

    #[test]
    fn a_modern_request_whose_protocol_version_header_disagrees_is_400_header_mismatch() {
        let headers = HttpHeaders {
            protocol_version: Some("2025-11-25"),
            ..headers_for("tools/list", None)
        };
        let (status, body) = http(&modern("tools/list", json!({})), &headers);
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], -32020);
    }

    #[test]
    fn a_modern_request_without_mcp_method_is_400_header_mismatch() {
        let headers = HttpHeaders {
            mcp_method: None,
            ..headers_for("tools/list", None)
        };
        let (status, body) = http(&modern("tools/list", json!({})), &headers);
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], -32020);
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Mcp-Method")
        );
    }

    #[test]
    fn an_unsupported_modern_version_is_answered_before_its_headers_are_judged() {
        // A later revision's client whose headers differ from this revision's
        // must still learn the supported list (-32022), not a header error.
        let mut body = modern("tools/list", json!({}));
        body["params"]["_meta"][protocol::META_PROTOCOL_VERSION] = json!("2099-01-01");
        let headers = HttpHeaders {
            protocol_version: Some("2099-01-01"),
            mcp_method: None,
            mcp_name: None,
        };
        let (status, reply) = http(&body, &headers);
        assert_eq!(status, 400);
        assert_eq!(reply["error"]["code"], -32022);
        assert_eq!(reply["error"]["data"]["requested"], "2099-01-01");
    }

    #[test]
    fn a_modern_request_whose_mcp_method_disagrees_is_400_header_mismatch() {
        let (status, body) = http(
            &modern("tools/list", json!({})),
            &headers_for("tools/call", None),
        );
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], -32020);
    }

    #[test]
    fn a_modern_tool_call_needs_a_matching_mcp_name() {
        let call = natal_call(true);
        let ok = |name: Option<&str>| http(&call, &headers_for("tools/call", name)).0;
        assert_eq!(ok(Some("compute_natal_chart")), 200);
        assert_eq!(ok(None), 400);
        assert_eq!(ok(Some("compute_dasha")), 400);
        let (_, body) = http(&call, &headers_for("tools/call", Some("compute_dasha")));
        assert_eq!(body["error"]["code"], -32020);
    }

    #[test]
    fn mcp_name_is_decoded_from_the_base64_sentinel_before_it_is_compared() {
        let call = natal_call(true);
        // base64("compute_natal_chart") and base64("compute_dasha").
        let encoded = "=?base64?Y29tcHV0ZV9uYXRhbF9jaGFydA==?=";
        let other = "=?base64?Y29tcHV0ZV9kYXNoYQ==?=";
        assert_eq!(
            http(&call, &headers_for("tools/call", Some(encoded))).0,
            200
        );
        assert_eq!(http(&call, &headers_for("tools/call", Some(other))).0, 400);
        assert_eq!(
            http(&call, &headers_for("tools/call", Some("=?base64?***?="))).0,
            400
        );
        // A final group of one character is not Base64, so it is refused as a
        // mismatch and does not decode to an empty name.
        let (status, body) = http(&call, &headers_for("tools/call", Some("=?base64?A?=")));
        assert_eq!((status, &body["error"]["code"]), (400, &json!(-32020)));
        let mut nameless = natal_call(true);
        nameless["params"]["name"] = json!("");
        let (status, body) = http(&nameless, &headers_for("tools/call", Some("=?base64?A?=")));
        assert_eq!((status, &body["error"]["code"]), (400, &json!(-32020)));
    }

    #[test]
    fn mcp_name_is_not_required_for_other_methods() {
        let (status, _) = http(
            &modern("tools/list", json!({})),
            &headers_for("tools/list", None),
        );
        assert_eq!(status, 200);
    }

    #[test]
    fn a_legacy_request_needs_no_header_at_all() {
        // The client that POSTs initialize and then tools/call and has never
        // heard of `Mcp-Method`.
        let none = HttpHeaders::default();
        let (status, body) = http(
            &legacy("initialize", json!({"protocolVersion": "2025-06-18"})),
            &none,
        );
        assert_eq!(status, 200);
        assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(http(&natal_call(false), &none).0, 200);
        assert_eq!(http(&legacy("tools/list", Value::Null), &none).0, 200);
    }

    #[test]
    fn initialize_is_legacy_over_http_even_when_it_carries_modern_meta() {
        // Stdio and `dispatch` already treat it so; the header rules must
        // agree, or the same message is served on one transport and refused on
        // the other.
        let (status, body) = http(
            &modern("initialize", json!({"protocolVersion": "2025-06-18"})),
            &HttpHeaders::default(),
        );
        assert_eq!(status, 200);
        assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    }

    #[test]
    fn a_legacy_request_ignores_the_modern_only_headers() {
        let headers = HttpHeaders {
            protocol_version: Some("2025-11-25"),
            mcp_method: Some("something/else"),
            mcp_name: Some("whatever"),
        };
        assert_eq!(http(&natal_call(false), &headers).0, 200);
    }

    #[test]
    fn a_legacy_request_naming_an_unsupported_version_in_the_header_is_400() {
        // 2025-11-25: "MUST respond with 400 Bad Request" for an invalid or
        // unsupported MCP-Protocol-Version.
        for sent in ["1900-01-01", "2025-03-26", "garbage"] {
            let headers = HttpHeaders {
                protocol_version: Some(sent),
                ..HttpHeaders::default()
            };
            let (status, body) = http(&legacy("tools/list", Value::Null), &headers);
            assert_eq!(status, 400, "{sent}");
            assert_eq!(body["error"]["code"], -32022);
            assert_eq!(body["error"]["data"]["requested"], sent);
        }
    }

    #[test]
    fn a_request_whose_header_says_modern_but_whose_body_has_no_meta_is_400_header_mismatch() {
        let headers = HttpHeaders {
            protocol_version: Some(MODERN),
            ..HttpHeaders::default()
        };
        let (status, body) = http(&legacy("tools/list", Value::Null), &headers);
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], -32020);
    }

    #[test]
    fn a_modern_request_naming_an_unsupported_version_is_400_and_32022() {
        let headers = HttpHeaders {
            protocol_version: Some("1900-01-01"),
            mcp_method: Some("tools/list"),
            mcp_name: None,
        };
        let (status, body) = http(&modern_with_version("tools/list", "1900-01-01"), &headers);
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], -32022);
        assert_eq!(body["error"]["data"]["requested"], "1900-01-01");
    }

    #[test]
    fn a_malformed_modern_meta_is_400() {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list",
            "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": MODERN}},
        });
        let (status, reply) = http(&body, &headers_for("tools/list", None));
        assert_eq!(status, 400);
        assert_eq!(reply["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn a_modern_unknown_method_is_404_and_a_tool_error_stays_200() {
        let (status, body) = http(&modern("no/such", json!({})), &headers_for("no/such", None));
        assert_eq!(status, 404);
        assert_eq!(body["error"]["code"], METHOD_NOT_FOUND);
        // A dual-era client probing with a call whose arguments are wrong
        // must still see a recognised modern response, not a 4xx it would
        // read as a legacy server.
        let bad_args = modern(
            "tools/call",
            json!({"name": "compute_natal_chart", "arguments": {}}),
        );
        let (status, body) = http(
            &bad_args,
            &headers_for("tools/call", Some("compute_natal_chart")),
        );
        assert_eq!(status, 200);
        // Wrong arguments are a tool execution error: a result, not a
        // JSON-RPC error.
        assert!(body.get("error").is_none(), "{body}");
        assert_eq!(body["result"]["isError"], true);
        let unknown_tool = modern("tools/call", json!({"name": "nope", "arguments": {}}));
        let (status, body) = http(&unknown_tool, &headers_for("tools/call", Some("nope")));
        assert_eq!(status, 200);
        assert_eq!(body["error"]["code"], INVALID_PARAMS);
    }

    // ── tool execution errors and protocol errors ────────────────────────────

    /// Calls that reach a tool and are refused, with the code the refusal
    /// carries: a date outside the range, a latitude off the globe, an unknown
    /// dasha system, and arguments that omit what the tool requires.
    fn refused_calls() -> Vec<(Value, &'static str)> {
        vec![
            (
                json!({"name": "compute_natal_chart", "arguments":
                    {"julian_day": 1.0, "latitude": 28.6, "longitude": 77.2}}),
                "DATE_OUT_OF_RANGE",
            ),
            (
                json!({"name": "compute_natal_chart", "arguments":
                    {"julian_day": 2451545.0, "latitude": 95.0, "longitude": 77.2}}),
                "INVALID_LATITUDE",
            ),
            (
                json!({"name": "compute_dasha", "arguments":
                    {"system": "Bogus", "moon_longitude": 45.0, "birth_jd": 2451545.0}}),
                "INVALID_PARAMETER",
            ),
            (
                json!({"name": "compute_natal_chart", "arguments": {}}),
                "INVALID_PARAMETER",
            ),
            (json!({"name": "compute_natal_chart"}), "INVALID_PARAMETER"),
        ]
    }

    /// The tools page lists "Input validation errors (e.g., date in wrong
    /// format, value out of range)" under Tool Execution Errors, "reported in
    /// tool results with `isError: true`", and says they "contain actionable
    /// feedback that language models can use to self-correct". That is the
    /// 2025-11-25 and 2026-07-28 text; the 2025-11-25 changelog says it
    /// "Clarif[ied] that input validation errors should be returned as Tool
    /// Execution Errors rather than Protocol Errors to enable model
    /// self-correction". The 2025-06-18 page lists "Invalid arguments" under
    /// Protocol Errors (and "Invalid input data" under Tool Execution Errors),
    /// so for a client that negotiated it this is a departure. Every era
    /// answers so anyway: the dispatcher holds no session, so it cannot tell
    /// the legacy revisions apart on stdio. 2024-11-05 was not read.
    #[test]
    fn invalid_arguments_are_a_tool_execution_error_in_every_era() {
        for (params, code) in refused_calls() {
            let name = params["name"].as_str().unwrap();
            let requests = [
                legacy("tools/call", params.clone()),
                modern("tools/call", params.clone()),
                {
                    // A modern-form request naming a legacy revision.
                    let mut r = legacy("tools/call", params.clone());
                    r["params"]["_meta"] = meta("2025-11-25");
                    r
                },
            ];
            for request in requests {
                let resp = rpc(&request);
                assert!(resp.get("error").is_none(), "{name}: {resp}");
                let result = &resp["result"];
                assert_eq!(result["isError"], true, "{name}: {resp}");
                assert!(result.get("structuredContent").is_none(), "{name}");
                let content = result["content"].as_array().unwrap();
                assert_eq!(content.len(), 1, "{name}");
                assert_eq!(content[0]["type"], "text");
                // The text is the error, as JSON, so a caller can read the
                // code and a model can read the message and the hint.
                let error: Value = serde_json::from_str(content[0]["text"].as_str().unwrap())
                    .unwrap_or_else(|e| panic!("{name}: the text is not JSON: {e}"));
                assert_eq!(error["error_code"], code, "{name}: {error}");
                assert!(!error["message"].as_str().unwrap().is_empty(), "{name}");
                assert!(error.get("suggested_action").is_some(), "{name}");
            }
        }
    }

    #[test]
    fn a_tool_execution_error_is_http_200_with_no_modern_status_change() {
        for (params, _) in refused_calls() {
            let name = params["name"].as_str().unwrap().to_string();
            let (status, body) = http(
                &modern("tools/call", params.clone()),
                &headers_for("tools/call", Some(&name)),
            );
            assert_eq!(status, 200, "{name}: {body}");
            assert_eq!(body["result"]["isError"], true, "{name}");
            // Only the modern era adds its fields; an error result is still a
            // result.
            assert_eq!(body["result"]["resultType"], "complete", "{name}");
        }
    }

    #[test]
    fn a_successful_call_is_not_marked_as_an_error() {
        for request in [natal_call(false), natal_call(true)] {
            let result = &rpc(&request)["result"];
            assert!(
                result.get("isError").is_none_or(|e| e == &json!(false)),
                "{result}"
            );
            assert!(result["structuredContent"].is_object());
        }
    }

    /// What stays a protocol error: "Unknown tools", "Malformed requests
    /// (requests that fail to satisfy CallToolRequest schema)" and server
    /// errors, as JSON-RPC errors with `-32602` for the first two.
    #[test]
    fn an_unknown_tool_and_a_malformed_call_are_still_protocol_errors() {
        let malformed = [
            // Unknown tool, and a call that names none.
            json!({"name": "no_such_tool", "arguments": {}}),
            json!({"arguments": {}}),
            json!({"name": 7, "arguments": {}}),
            // `arguments`, when present, is an object.
            json!({"name": "compute_natal_chart", "arguments": "julian_day=1"}),
            json!({"name": "compute_natal_chart", "arguments": [1, 2]}),
            json!({"name": "compute_natal_chart", "arguments": 7}),
            json!({"name": "compute_natal_chart", "arguments": null}),
            json!({"name": "compute_natal_chart", "arguments": true}),
        ];
        for params in malformed {
            for request in [
                legacy("tools/call", params.clone()),
                modern("tools/call", params.clone()),
            ] {
                let resp = rpc(&request);
                assert!(resp.get("result").is_none(), "{params}: {resp}");
                assert_eq!(resp["error"]["code"], INVALID_PARAMS, "{params}: {resp}");
            }
        }
        // And a call with no `params` at all.
        let resp = rpc(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call"}));
        assert_eq!(resp["error"]["code"], INVALID_PARAMS);
        // The unknown-tool error keeps its data.
        let resp = rpc(&legacy(
            "tools/call",
            json!({"name": "no_such_tool", "arguments": {}}),
        ));
        assert_eq!(resp["error"]["data"]["error_code"], "INVALID_PARAMETER");
        assert!(
            resp["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Unknown tool: no_such_tool")
        );
    }

    #[test]
    fn a_legacy_unknown_method_is_a_200_json_rpc_error() {
        // Unchanged from before: only the modern era maps it to 404.
        let (status, body) = http(&legacy("no/such", Value::Null), &HttpHeaders::default());
        assert_eq!(status, 200);
        assert_eq!(body["error"]["code"], METHOD_NOT_FOUND);
    }

    /// Bodies that are not a JSON-RPC message. The same table is in
    /// `bindings/python/tests/test_mcp.py`
    /// (`test_a_body_that_is_not_a_json_rpc_message_is_400_on_both_surfaces`),
    /// and the two must keep agreeing: the Python HTTP layer forwards valid
    /// JSON to this dispatcher, so what is a message is decided here.
    const NOT_A_MESSAGE: [&str; 12] = [
        "this is not json",
        "",
        "   ",
        "[",
        "[]",
        r#""x""#,
        "42",
        "null",
        "{}",
        r#"{"jsonrpc":"2.0","id":1}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":7}"#,
        r#"{"jsonrpc":"2.0","method":7}"#,
    ];

    #[test]
    fn a_body_that_is_not_a_json_rpc_message_is_400_with_a_parse_error() {
        for raw in NOT_A_MESSAGE {
            let reply = McpServer::new().handle_http(raw, &HttpHeaders::default());
            assert_eq!(reply.status, 400, "{raw:?}");
            let body: Value = serde_json::from_str(&reply.body.unwrap()).unwrap();
            assert_eq!(body["error"]["code"], PARSE_ERROR, "{raw:?}");
            assert_eq!(body["id"], Value::Null, "{raw:?}");
        }
        // The table is not vacuous: a message the dispatcher does accept is
        // not in it.
        let ok = McpServer::new().handle_http(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            &HttpHeaders::default(),
        );
        assert_eq!(ok.status, 200);
    }

    #[test]
    fn over_stdio_a_body_that_is_not_a_message_is_still_a_parse_error_reply() {
        // `handle_message` has no status to set; the reply is the same.
        for raw in NOT_A_MESSAGE {
            let reply = McpServer::new().handle_message(raw).expect("answered");
            let body: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(body["error"]["code"], PARSE_ERROR, "{raw:?}");
        }
    }
}
