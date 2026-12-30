// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.com | https://vedaksha.net

//! Vedaksha MCP server — stdio and HTTP transports.
//!
//! ## Stdio (default)
//! Reads JSON-RPC 2.0 requests from stdin (one per line), writes responses
//! to stdout. Compatible with Claude Desktop, Claude Code, VS Code, Cursor.
//!
//! ## HTTP (Streamable HTTP transport)
//! Listens on a configurable port and accepts POST requests with JSON-RPC
//! bodies at `/mcp` (or `/`). Returns JSON responses. Compatible with any MCP
//! client supporting the Streamable HTTP transport.
//!
//! The server is dual-era (see `vedaksha_mcp::protocol`): a request carrying
//! per-request `_meta` is served statelessly under revision 2026-07-28 and
//! must carry the `MCP-Protocol-Version` and `Mcp-Method` headers (and
//! `Mcp-Name` for `tools/call`); a request without it is served as the
//! initialize-based revisions expect and needs no header.
//!
//! Only `POST` is served on the MCP endpoint. `GET` and `DELETE` there answer
//! `405 Method Not Allowed`, because this server offers no server-to-client
//! stream and mints no session; the 2026-07-28 revision says a server that
//! does not offer them SHOULD answer exactly that.
//!
//! ### HTTP authentication (on by default)
//! In HTTP mode every `POST` must carry `Authorization: Bearer <token>`, where
//! the token is read from `VEDAKSHA_MCP_TOKEN`. The server refuses to start
//! without a token unless `--insecure-no-auth` is passed. `/health` is always
//! open (no computation, no data). This is a deliberate break from the
//! previous open-by-default server: the endpoint computes on request and must
//! not be exposed unauthenticated.
//!
//! ### HTTP `Origin`
//! A request whose `Origin` header does not match `VEDAKSHA_MCP_CORS_ORIGIN`
//! is refused with `403` before anything else is looked at, which is what the
//! transport requires against DNS rebinding. A request with no `Origin`
//! (every non-browser client) is never refused for it, and the default `*`
//! admits every origin.
//!
//! Usage:
//!   vedaksha-mcp                       # stdio mode (default)
//!   vedaksha-mcp --stdio               # stdio mode, stated explicitly
//!   VEDAKSHA_MCP_TOKEN=… vedaksha-mcp --http          # HTTP on :3100, auth on
//!   VEDAKSHA_MCP_TOKEN=… vedaksha-mcp --http --port 8080
//!   vedaksha-mcp --http --insecure-no-auth            # no auth (trusted net only)
//!   vedaksha-mcp --http --host 127.0.0.1              # override bind host
//!   vedaksha-mcp --http --workers 8                   # size the worker pool
//!
//! ### HTTP concurrency
//! Requests are served by a bounded pool of worker threads (default: the
//! machine's available parallelism), not one at a time. `McpServer` is
//! stateless, so workers share a single instance and need no locking.
//!
//! Environment:
//!   VEDAKSHA_MCP_TOKEN        bearer token required of every POST
//!   VEDAKSHA_MCP_HOST         bind host (default 0.0.0.0; --host overrides)
//!   VEDAKSHA_MCP_CORS_ORIGIN  the one origin allowed: sent as
//!                             Access-Control-Allow-Origin and enforced on the
//!                             Origin header (default *, every origin)
//!   VEDAKSHA_MCP_WORKERS      HTTP worker threads (default: available cores)

use std::io::{self, BufRead, Write};

/// Which transport the arguments select.
#[derive(Debug, PartialEq, Eq)]
enum Transport {
    Stdio,
    Http,
    /// Both were asked for, which cannot be honoured.
    Conflict,
}

/// Decide the transport from the argument list.
///
/// `--stdio` exists so stdio can be selected by a *positive* argument rather
/// than by the absence of `--http`. That matters wherever the invocation is
/// assembled by something else: a container image's `CMD`, an MCP client's
/// launch config, a registry entry. Overriding a default `CMD` requires an
/// argument to override it *with*, and before this flag there was none, so
/// `ghcr.io/arthiqlabs/vedaksha-mcp-server` could not be run over stdio without also
/// overriding the entrypoint.
fn transport_from(args: &[String]) -> Transport {
    let http = args.iter().any(|a| a == "--http");
    let stdio = args.iter().any(|a| a == "--stdio");
    match (http, stdio) {
        (true, true) => Transport::Conflict,
        (true, false) => Transport::Http,
        (false, _) => Transport::Stdio,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if transport_from(&args) == Transport::Conflict {
        eprintln!("--http and --stdio are mutually exclusive; pass one or neither");
        std::process::exit(2);
    }

    if transport_from(&args) == Transport::Http {
        serve_http_or_exit(&args);
    } else {
        run_stdio();
    }
}

#[cfg(feature = "http")]
fn serve_http_or_exit(args: &[String]) {
    run_http(parse_port(args), args);
}

#[cfg(not(feature = "http"))]
fn serve_http_or_exit(_args: &[String]) {
    eprintln!("HTTP transport not available. Build with --features http");
    std::process::exit(1);
}

fn run_stdio() {
    let server = vedaksha_mcp::server::McpServer::new();
    serve_lines(&server, io::stdin().lock(), io::stdout().lock());
}

/// Answer one JSON-RPC message per line until the input ends.
///
/// Lines are read as bytes: `BufRead::lines` reports invalid UTF-8 as a read
/// error, and ending the loop on it let one bad byte stop the server.
fn serve_lines(
    server: &vedaksha_mcp::server::McpServer,
    mut input: impl BufRead,
    mut output: impl Write,
) {
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }

        // The replacement character is not JSON, so a line that is not UTF-8
        // gets the same parse error as any other malformed message.
        let trimmed = std::str::from_utf8(&line).unwrap_or("\u{FFFD}").trim();
        if trimmed.is_empty() {
            continue;
        }

        // A notification gets no reply: JSON-RPC 2.0 forbids answering one.
        let Some(response) = server.handle_message(trimmed) else {
            continue;
        };
        let _ = writeln!(output, "{response}");
        let _ = output.flush();
    }
}

/// Resolved HTTP auth policy: `Some(token)` requires that bearer token on every
/// POST; `None` means auth is explicitly disabled via `--insecure-no-auth`.
#[cfg(feature = "http")]
struct AuthConfig {
    token: Option<String>,
}

#[cfg(feature = "http")]
impl AuthConfig {
    /// Build the policy from flags + env, exiting with a clear message if HTTP
    /// mode is requested without a token and without `--insecure-no-auth`.
    fn resolve(args: &[String]) -> Self {
        let insecure = args.iter().any(|a| a == "--insecure-no-auth");
        let token = std::env::var("VEDAKSHA_MCP_TOKEN")
            .ok()
            .filter(|t| !t.is_empty());

        match (insecure, token) {
            (true, _) => {
                eprintln!(
                    "WARNING: --insecure-no-auth set; the MCP HTTP endpoint is UNAUTHENTICATED. \
                     Only run this behind a trusted network boundary."
                );
                Self { token: None }
            }
            (false, Some(t)) => Self { token: Some(t) },
            (false, None) => {
                eprintln!(
                    "error: HTTP mode requires authentication. Set VEDAKSHA_MCP_TOKEN to a \
                     bearer token, or pass --insecure-no-auth to run without auth (only behind \
                     a trusted boundary)."
                );
                std::process::exit(1);
            }
        }
    }

    /// True if `header_value` (the raw `Authorization` header) presents the
    /// correct bearer token. Always true when auth is disabled.
    fn authorized(&self, header_value: Option<&str>) -> bool {
        let Some(expected) = self.token.as_deref() else {
            return true; // auth disabled
        };
        let Some(v) = header_value else {
            return false;
        };
        let Some(presented) = v.strip_prefix("Bearer ") else {
            return false;
        };
        constant_time_eq(presented.as_bytes(), expected.as_bytes())
    }
}

/// Length-then-content constant-time comparison, to avoid leaking the token
/// via response timing. (The length check is standard and acceptable.)
#[cfg(feature = "http")]
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Number of HTTP worker threads: `--workers N`, else `VEDAKSHA_MCP_WORKERS`,
/// else the machine's available parallelism.
///
/// Clamped to `1..=64`. The pool is deliberately *bounded* rather than
/// thread-per-connection: a single MCP call can run a multi-body ephemeris
/// solve, so unbounded spawning would let a burst of requests multiply that
/// cost without limit. A fixed pool caps concurrent compute at the number of
/// cores that can actually retire it, and queues the rest.
#[cfg(feature = "http")]
fn worker_count(args: &[String]) -> usize {
    let explicit = args
        .iter()
        .position(|a| a == "--workers")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<usize>().ok())
        .or_else(|| {
            std::env::var("VEDAKSHA_MCP_WORKERS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
        });

    let n = explicit.unwrap_or_else(|| {
        std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get)
    });

    n.clamp(1, 64)
}

/// Everything the HTTP layer decides from configuration rather than from the
/// request: who may call, and from which origin.
#[cfg(feature = "http")]
struct HttpPolicy {
    auth: AuthConfig,
    /// `VEDAKSHA_MCP_CORS_ORIGIN`, read once at startup (default `*`). It is
    /// both the `Access-Control-Allow-Origin` value and the one `Origin` a
    /// request may present; `*` admits every origin.
    cors_origin: String,
}

#[cfg(feature = "http")]
impl HttpPolicy {
    fn resolve(args: &[String]) -> Self {
        let cors_origin = std::env::var("VEDAKSHA_MCP_CORS_ORIGIN")
            .ok()
            .filter(|o| !o.is_empty())
            .unwrap_or_else(|| "*".to_string());
        Self {
            auth: AuthConfig::resolve(args),
            cors_origin,
        }
    }
}

#[cfg(feature = "http")]
fn run_http(port: u16, args: &[String]) {
    use std::sync::Arc;
    use tiny_http::Server;

    let policy = HttpPolicy::resolve(args);
    let host = parse_host(args);
    let addr = format!("{host}:{port}");
    let server = match Server::http(&addr) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to bind to {addr}: {e}");
            std::process::exit(1);
        }
    };

    let auth_state = if policy.auth.token.is_some() {
        "auth required"
    } else {
        "AUTH DISABLED"
    };
    let workers = worker_count(args);
    eprintln!(
        "Vedaksha MCP server listening on http://{addr}/mcp  \
         ({auth_state}, {workers} worker threads)"
    );

    // `McpServer` is stateless and every handler is a pure function of the
    // request, so the pool shares one instance with no synchronisation. The
    // accept loop was previously serial: one slow request — a transit search
    // over a long window, say — blocked every other client until it finished.
    // `tiny_http::Server` is `Sync` and hands each `recv()` to exactly one
    // caller, so N threads can pull from the same listener safely.
    let server = Arc::new(server);
    let policy = Arc::new(policy);
    let mcp = Arc::new(vedaksha_mcp::server::McpServer::new());

    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        let server = Arc::clone(&server);
        let policy = Arc::clone(&policy);
        let mcp = Arc::clone(&mcp);
        handles.push(std::thread::spawn(move || {
            for request in server.incoming_requests() {
                serve_one(request, &policy, &mcp);
            }
        }));
    }

    for handle in handles {
        let _ = handle.join();
    }
}

/// The request headers [`route`] looks at, read off the wire up front so that
/// routing is a pure function of plain values and tests need no socket.
#[cfg(feature = "http")]
#[derive(Default)]
struct RequestHeaders {
    origin: Option<String>,
    authorization: Option<String>,
    protocol_version: Option<String>,
    mcp_method: Option<String>,
    mcp_name: Option<String>,
}

/// One HTTP response, as plain values.
#[cfg(feature = "http")]
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Option<String>,
}

#[cfg(feature = "http")]
impl Reply {
    fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", "application/json".into())],
            body: Some(body.into()),
        }
    }

    fn with_header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// Mark the response readable by the one origin the server allows.
    fn with_cors(self, policy: &HttpPolicy) -> Self {
        self.with_header("Access-Control-Allow-Origin", policy.cors_origin.clone())
    }

    /// The response header called `name`, case-insensitively.
    #[cfg(test)]
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// The largest POST body the server reads, the same cap as the Python
/// transport's `MAX_BODY_BYTES`. A larger body is answered 413 without being
/// buffered, so a client cannot make the server hold an unbounded body.
#[cfg(feature = "http")]
const MAX_BODY_BYTES: usize = 1 << 20;

/// Read at most `limit` bytes of `reader` as UTF-8; one byte more is
/// `ErrorKind::FileTooLarge`, which `route` answers with 413.
#[cfg(feature = "http")]
fn read_capped(reader: impl io::Read, limit: usize) -> io::Result<String> {
    use io::Read as _;
    // Bytes first, so an oversized body is 413 even when the cut would fall
    // inside a multi-byte character; UTF-8 is checked only on what is kept.
    let mut body = Vec::new();
    let cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    reader.take(cap).read_to_end(&mut body)?;
    if body.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "request body too large",
        ));
    }
    String::from_utf8(body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Decide the response to one HTTP request. Order matters and is part of the
/// contract:
///
/// 1. `Origin` — a present, disallowed origin is `403` whatever the path,
///    method or credentials, because it is the DNS-rebinding defence.
/// 2. Path — `/health` (always open), then anything but `/mcp` and `/` is 404.
/// 3. `OPTIONS` — the CORS preflight, answered without credentials.
/// 4. Method — only `POST` is served on the MCP endpoint; the rest are `405`.
/// 5. Authentication — `401`; nothing below it runs for an unauthenticated
///    caller, not even reading the body.
/// 6. The body, handed to [`vedaksha_mcp::server::McpServer::handle_http`],
///    which owns the era and header rules and the status that follows.
#[cfg(feature = "http")]
fn route(
    policy: &HttpPolicy,
    mcp: &vedaksha_mcp::server::McpServer,
    method: &str,
    path: &str,
    headers: &RequestHeaders,
    read_body: impl FnOnce() -> io::Result<String>,
) -> Reply {
    if !vedaksha_mcp::protocol::origin_allowed(
        headers.origin.as_deref(),
        &policy.cors_origin,
        policy.auth.token.is_some(),
    ) {
        return Reply::json(403, r#"{"error":"origin not allowed"}"#);
    }

    // Health check — always open (liveness only, no computation).
    if path == "/health" {
        return Reply::json(200, r#"{"status":"ok"}"#);
    }

    // Only accept /mcp (or root /)
    if path != "/mcp" && path != "/" {
        return Reply {
            status: 404,
            headers: Vec::new(),
            body: Some("Not Found".into()),
        };
    }

    // CORS preflight: browsers preflight because we require the Authorization
    // header, and the modern era adds the three MCP request headers.
    if method == "OPTIONS" {
        return Reply {
            status: 204,
            headers: Vec::new(),
            body: None,
        }
        .with_cors(policy)
        .with_header("Access-Control-Allow-Methods", "POST, OPTIONS")
        .with_header(
            "Access-Control-Allow-Headers",
            "Authorization, Content-Type, MCP-Protocol-Version, Mcp-Method, Mcp-Name",
        );
    }

    if method != "POST" {
        // GET, DELETE and the rest: this server has no stream to open and no
        // session to end. `Allow` is required on a 405.
        return Reply {
            status: 405,
            headers: Vec::new(),
            body: Some("Method Not Allowed".into()),
        }
        .with_header("Allow", "POST, OPTIONS");
    }

    // Authenticate the POST (the only path that computes).
    if !policy.auth.authorized(headers.authorization.as_deref()) {
        return Reply::json(401, r#"{"error":"unauthorized"}"#).with_cors(policy);
    }

    let body = match read_body() {
        Ok(body) => body,
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
            return Reply::json(413, r#"{"error": "request body too large"}"#).with_cors(policy);
        }
        Err(_) => {
            return Reply::json(
                400,
                r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#,
            );
        }
    };

    let reply = mcp.handle_http(
        &body,
        &vedaksha_mcp::server::HttpHeaders {
            protocol_version: headers.protocol_version.as_deref(),
            mcp_method: headers.mcp_method.as_deref(),
            mcp_name: headers.mcp_name.as_deref(),
        },
    );
    match reply.body {
        // A notification gets no JSON-RPC reply; the MCP HTTP transport
        // answers it with 202 Accepted and an empty body.
        None => Reply {
            status: reply.status,
            headers: Vec::new(),
            body: None,
        }
        .with_cors(policy),
        Some(body) => Reply::json(reply.status, body).with_cors(policy),
    }
}

/// Read the headers [`route`] needs off a `tiny_http` request.
#[cfg(feature = "http")]
fn read_headers(request: &tiny_http::Request) -> RequestHeaders {
    let find = |name: &'static str| {
        request
            .headers()
            .iter()
            .find(|h| h.field.equiv(name))
            .map(|h| h.value.as_str().to_string())
    };
    RequestHeaders {
        origin: find("Origin"),
        authorization: find("Authorization"),
        protocol_version: find("MCP-Protocol-Version"),
        mcp_method: find("Mcp-Method"),
        mcp_name: find("Mcp-Name"),
    }
}

/// Serve one HTTP request: a thin adapter between `tiny_http` and [`route`],
/// factored out so a pool of workers can each run it.
#[cfg(feature = "http")]
fn serve_one(
    mut request: tiny_http::Request,
    policy: &HttpPolicy,
    mcp: &vedaksha_mcp::server::McpServer,
) {
    let headers = read_headers(&request);
    let method = request.method().as_str().to_string();
    let path = request.url().to_string();

    let reply = route(policy, mcp, &method, &path, &headers, || {
        read_capped(request.as_reader(), MAX_BODY_BYTES)
    });

    let mut response = tiny_http::Response::from_data(reply.body.unwrap_or_default().into_bytes())
        .with_status_code(reply.status);
    for (name, value) in reply.headers {
        if let Ok(header) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

#[cfg(feature = "http")]
fn parse_host(args: &[String]) -> String {
    for (i, arg) in args.iter().enumerate() {
        if arg == "--host"
            && let Some(val) = args.get(i + 1)
        {
            return val.clone();
        }
    }
    std::env::var("VEDAKSHA_MCP_HOST").unwrap_or_else(|_| "0.0.0.0".to_string())
}

#[cfg(feature = "http")]
fn parse_port(args: &[String]) -> u16 {
    for (i, arg) in args.iter().enumerate() {
        if arg == "--port"
            && let Some(val) = args.get(i + 1)
        {
            return val.parse().unwrap_or(3100);
        }
    }
    3100
}

#[cfg(all(test, feature = "http"))]
mod tests {
    use super::*;
    use vedaksha_mcp::server::McpServer;

    #[test]
    fn constant_time_eq_matches_semantics() {
        assert!(constant_time_eq(b"token", b"token"));
        assert!(!constant_time_eq(b"token", b"toshi")); // same length, differ
        assert!(!constant_time_eq(b"token", b"tok")); // length differs
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn disabled_auth_allows_anything() {
        let auth = AuthConfig { token: None };
        assert!(auth.authorized(None));
        assert!(auth.authorized(Some("Bearer whatever")));
        assert!(auth.authorized(Some("garbage")));
    }

    #[test]
    fn enabled_auth_requires_exact_bearer_token() {
        let auth = AuthConfig {
            token: Some("s3cr3t".to_string()),
        };
        assert!(auth.authorized(Some("Bearer s3cr3t")));
        assert!(!auth.authorized(Some("Bearer wrong")));
        assert!(!auth.authorized(Some("s3cr3t"))); // missing "Bearer " prefix
        assert!(!auth.authorized(Some("bearer s3cr3t"))); // case-sensitive scheme
        assert!(!auth.authorized(None));
        assert!(!auth.authorized(Some("")));
    }

    // ── routing ───────────────────────────────────────────────────────────────

    fn policy(token: Option<&str>, cors_origin: &str) -> HttpPolicy {
        HttpPolicy {
            auth: AuthConfig {
                token: token.map(String::from),
            },
            cors_origin: cors_origin.to_string(),
        }
    }

    /// Route one request with no body-read failure.
    fn call(
        policy: &HttpPolicy,
        method: &str,
        path: &str,
        headers: &RequestHeaders,
        body: &str,
    ) -> Reply {
        route(policy, &McpServer::new(), method, path, headers, || {
            Ok(body.to_string())
        })
    }

    fn json_body(reply: &Reply) -> serde_json::Value {
        serde_json::from_str(reply.body.as_deref().expect("a body")).expect("a JSON body")
    }

    const LIST: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    fn origin(value: &str) -> RequestHeaders {
        RequestHeaders {
            origin: Some(value.to_string()),
            ..RequestHeaders::default()
        }
    }

    #[test]
    fn a_disallowed_origin_is_403_on_every_path_and_method() {
        let p = policy(None, "https://app.example");
        let evil = origin("https://evil.example");
        for (method, path) in [
            ("POST", "/mcp"),
            ("POST", "/"),
            ("GET", "/mcp"),
            ("OPTIONS", "/mcp"),
            ("GET", "/health"),
            ("POST", "/nope"),
        ] {
            let reply = call(&p, method, path, &evil, LIST);
            assert_eq!(reply.status, 403, "{method} {path}");
            assert_eq!(json_body(&reply)["error"], "origin not allowed");
            // The refusal must not invite the page to read it.
            assert_eq!(reply.header("Access-Control-Allow-Origin"), None);
        }
    }

    #[test]
    fn a_wildcard_origin_without_auth_refuses_a_foreign_page() {
        let p = policy(None, "*");
        let reply = call(&p, "POST", "/mcp", &origin("https://evil.example"), LIST);
        assert_eq!(reply.status, 403);
        let reply = call(&p, "POST", "/mcp", &origin("http://localhost:5173"), LIST);
        assert_eq!(reply.status, 200);
        let p = policy(Some("s3cr3t"), "*");
        let reply = call(&p, "POST", "/mcp", &origin("https://evil.example"), LIST);
        assert_eq!(
            reply.status, 401,
            "with auth on, `*` admits the origin and the token decides"
        );
    }

    #[test]
    fn the_origin_check_comes_before_authentication() {
        // A rebinding page has no token; it must be told 403, not 401, so the
        // answer does not depend on credentials it cannot have.
        let p = policy(Some("s3cr3t"), "https://app.example");
        let reply = call(&p, "POST", "/mcp", &origin("https://evil.example"), LIST);
        assert_eq!(reply.status, 403);
    }

    #[test]
    fn an_absent_or_matching_origin_is_not_refused() {
        let p = policy(None, "https://app.example");
        // No Origin: every non-browser client.
        let none = call(&p, "POST", "/mcp", &RequestHeaders::default(), LIST);
        assert_eq!(none.status, 200);
        let same = call(&p, "POST", "/mcp", &origin("https://app.example"), LIST);
        assert_eq!(same.status, 200);
    }

    #[test]
    fn the_default_wildcard_admits_a_loopback_page_without_auth() {
        let p = policy(None, "*");
        let reply = call(&p, "POST", "/mcp", &origin("http://127.0.0.1:5173"), LIST);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("Access-Control-Allow-Origin"), Some("*"));
    }

    #[test]
    fn get_and_delete_on_the_mcp_endpoint_are_405_with_allow() {
        let p = policy(None, "*");
        for method in ["GET", "DELETE", "PUT", "HEAD"] {
            for path in ["/mcp", "/"] {
                let reply = call(&p, method, path, &RequestHeaders::default(), "");
                assert_eq!(reply.status, 405, "{method} {path}");
                assert_eq!(reply.header("Allow"), Some("POST, OPTIONS"));
            }
        }
    }

    #[test]
    fn health_stays_open_and_unknown_paths_are_404() {
        // Auth is on and no token is presented: `/health` must still answer.
        let p = policy(Some("s3cr3t"), "*");
        let health = call(&p, "GET", "/health", &RequestHeaders::default(), "");
        assert_eq!(health.status, 200);
        assert_eq!(json_body(&health)["status"], "ok");
        let missing = call(&p, "GET", "/nope", &RequestHeaders::default(), "");
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn the_preflight_allows_the_modern_request_headers() {
        let p = policy(Some("s3cr3t"), "https://app.example");
        let reply = call(&p, "OPTIONS", "/mcp", &origin("https://app.example"), "");
        assert_eq!(reply.status, 204);
        assert_eq!(
            reply.header("Access-Control-Allow-Origin"),
            Some("https://app.example")
        );
        let allowed = reply
            .header("Access-Control-Allow-Headers")
            .expect("allowed headers");
        for h in [
            "Authorization",
            "MCP-Protocol-Version",
            "Mcp-Method",
            "Mcp-Name",
        ] {
            assert!(allowed.contains(h), "preflight must allow {h}: {allowed}");
        }
    }

    #[test]
    fn a_post_without_the_token_is_401_and_with_it_is_served() {
        let p = policy(Some("s3cr3t"), "*");
        let denied = call(&p, "POST", "/mcp", &RequestHeaders::default(), LIST);
        assert_eq!(denied.status, 401);
        let allowed = RequestHeaders {
            authorization: Some("Bearer s3cr3t".into()),
            ..RequestHeaders::default()
        };
        assert_eq!(call(&p, "POST", "/mcp", &allowed, LIST).status, 200);
    }

    #[test]
    fn an_unauthenticated_post_never_reads_its_body() {
        let p = policy(Some("s3cr3t"), "*");
        let reply = route(
            &p,
            &McpServer::new(),
            "POST",
            "/mcp",
            &RequestHeaders::default(),
            || panic!("the body of an unauthenticated request was read"),
        );
        assert_eq!(reply.status, 401);
    }

    #[test]
    fn a_notification_is_202_with_no_body() {
        let p = policy(None, "*");
        let reply = call(
            &p,
            "POST",
            "/mcp",
            &RequestHeaders::default(),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        );
        assert_eq!(reply.status, 202);
        assert_eq!(reply.body, None);
    }

    #[test]
    fn a_body_over_the_cap_is_413_and_one_at_the_cap_is_read() {
        let at = "x".repeat(MAX_BODY_BYTES);
        assert_eq!(
            read_capped(at.as_bytes(), MAX_BODY_BYTES).unwrap().len(),
            MAX_BODY_BYTES
        );
        let over = "x".repeat(MAX_BODY_BYTES + 1);
        let err = read_capped(over.as_bytes(), MAX_BODY_BYTES).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);

        let p = policy(None, "*");
        let reply = route(
            &p,
            &McpServer::new(),
            "POST",
            "/mcp",
            &RequestHeaders::default(),
            || read_capped(over.as_bytes(), MAX_BODY_BYTES),
        );
        assert_eq!(reply.status, 413);
        assert_eq!(json_body(&reply)["error"], "request body too large");
    }

    #[test]
    fn a_body_that_cannot_be_read_is_a_400_parse_error() {
        let p = policy(None, "*");
        let reply = route(
            &p,
            &McpServer::new(),
            "POST",
            "/mcp",
            &RequestHeaders::default(),
            || Err(io::Error::other("connection reset")),
        );
        assert_eq!(reply.status, 400);
        assert_eq!(json_body(&reply)["error"]["code"], -32700);
    }

    /// A modern `tools/list`, as a 2026-07-28 client sends it.
    const MODERN_LIST: &str = r#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{"_meta":{
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientCapabilities":{}}}}"#;

    fn modern_headers(version: &str, method: &str) -> RequestHeaders {
        RequestHeaders {
            protocol_version: Some(version.into()),
            mcp_method: Some(method.into()),
            ..RequestHeaders::default()
        }
    }

    #[test]
    fn a_modern_request_is_served_through_the_http_layer() {
        let p = policy(None, "*");
        let reply = call(
            &p,
            "POST",
            "/mcp",
            &modern_headers("2026-07-28", "tools/list"),
            MODERN_LIST,
        );
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("Content-Type"), Some("application/json"));
        assert_eq!(json_body(&reply)["result"]["resultType"], "complete");
    }

    #[test]
    fn a_modern_request_without_its_headers_is_400_header_mismatch() {
        let p = policy(None, "*");
        let reply = call(&p, "POST", "/mcp", &RequestHeaders::default(), MODERN_LIST);
        assert_eq!(reply.status, 400);
        let body = json_body(&reply);
        assert_eq!(body["error"]["code"], -32020);
        assert_eq!(body["id"], 7);
        // A browser must be able to read the refusal.
        assert_eq!(reply.header("Access-Control-Allow-Origin"), Some("*"));
    }

    #[test]
    fn a_legacy_request_without_headers_is_still_served() {
        // The client that POSTs `initialize` and then `tools/call` and has
        // never heard of `Mcp-Method` must keep working.
        let p = policy(None, "*");
        let init = call(
            &p,
            "POST",
            "/mcp",
            &RequestHeaders::default(),
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        );
        assert_eq!(init.status, 200);
        assert_eq!(json_body(&init)["result"]["protocolVersion"], "2025-06-18");
        let list = call(&p, "POST", "/mcp", &RequestHeaders::default(), LIST);
        assert_eq!(list.status, 200);
        assert!(json_body(&list)["result"].get("resultType").is_none());
    }
}

// Named apart from the `tests` module above, which is gated on the `http`
// feature; transport selection is unconditional and must be tested either way.
#[cfg(test)]
mod transport_tests {
    use super::{Transport, transport_from};

    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("vedaksha-mcp")
            .chain(list.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn no_arguments_is_stdio() {
        assert_eq!(transport_from(&args(&[])), Transport::Stdio);
    }

    #[test]
    fn stdio_can_be_stated_explicitly() {
        // The whole point of the flag: an argument that *selects* stdio, so a
        // container CMD or a client launch config has something to pass.
        assert_eq!(transport_from(&args(&["--stdio"])), Transport::Stdio);
    }

    #[test]
    fn http_is_selected_by_its_flag() {
        assert_eq!(transport_from(&args(&["--http"])), Transport::Http);
        assert_eq!(
            transport_from(&args(&["--http", "--port", "8080"])),
            Transport::Http
        );
    }

    #[test]
    fn asking_for_both_is_a_conflict() {
        // Silently preferring one would make `docker run … --stdio` on an image
        // whose CMD is ["--http"] look like it worked while serving HTTP.
        assert_eq!(
            transport_from(&args(&["--http", "--stdio"])),
            Transport::Conflict
        );
        assert_eq!(
            transport_from(&args(&["--stdio", "--http"])),
            Transport::Conflict
        );
    }

    #[test]
    fn unrelated_arguments_do_not_select_a_transport() {
        assert_eq!(transport_from(&args(&["--workers", "8"])), Transport::Stdio);
    }
}

#[cfg(test)]
mod stdio_tests {
    use super::serve_lines;

    #[test]
    fn an_invalid_byte_is_a_parse_error_and_does_not_end_the_loop() {
        let input = b"{\"a\":\"\xff\"}\n\n{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/list\"}";
        let mut output = Vec::new();
        serve_lines(
            &vedaksha_mcp::server::McpServer::new(),
            &input[..],
            &mut output,
        );
        let replies: Vec<serde_json::Value> = output
            .split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_slice(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["error"]["code"], -32700);
        assert_eq!(replies[1]["id"], 5);
        assert!(replies[1]["result"]["tools"].is_array());
    }
}
