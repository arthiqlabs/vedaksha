// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Which MCP protocol revisions this server speaks, and how a message picks
//! one.
//!
//! The server is dual-era, as MCP revision 2026-07-28 allows. A request that
//! carries `params._meta["io.modelcontextprotocol/protocolVersion"]` is
//! **modern**: it is served statelessly, according to the revision it names. A
//! request without that key is **legacy**: it is served as the earlier
//! initialize-based revisions expect, and the server never requires an
//! `initialize` first, because the dispatcher holds no session. A request that
//! carries the key with the name of a legacy revision is served as that
//! revision serves it ([`names_legacy_version`]).
//!
//! The list holds the revisions whose rules this server meets:
//!
//! * `2025-03-26` is left out. That revision says implementations "MUST
//!   support receiving JSON-RPC batches", and no surface here accepts an
//!   array. `2025-06-18` removed batching, and `2024-11-05` never had it.
//! * `2024-11-05` is kept. Its schema puts no `additionalProperties: false` on
//!   `Tool`, `CallToolResult` or `InitializeResult`, so the `annotations`,
//!   `outputSchema` and `structuredContent` this server already emits are
//!   extra members the schema allows, and its `ping` is answered.

use serde_json::Value;

/// Revisions that carry their version, identity and capabilities in each
/// request's `_meta` instead of an `initialize` handshake.
pub const MODERN_VERSIONS: [&str; 1] = ["2026-07-28"];

/// Revisions that open with an `initialize` handshake, newest first.
pub const LEGACY_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2024-11-05"];

/// `_meta` key a modern request uses to name its protocol version.
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";

/// `_meta` key a modern request uses to declare its capabilities. Required,
/// like the version: a request without it is malformed.
pub const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

/// `_meta` key a modern result uses to name the server.
pub const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// Freshness hint, in milliseconds, on `server/discover` and `tools/list`.
///
/// One hour. The tool list is a compile-time constant of the binary, so it
/// can change only when a new build is deployed; a long TTL would let a client
/// keep serving the old list for that whole span after the deploy, while a
/// refetch costs one cheap request. It is also the value the specification's
/// own `server/discover` example uses.
pub const CACHE_TTL_MS: u64 = 3_600_000;

/// Every revision served, newest first. What `server/discover` lists as
/// `supportedVersions` and what an unsupported-version error offers.
#[must_use]
pub fn supported_versions() -> Vec<&'static str> {
    MODERN_VERSIONS
        .iter()
        .chain(LEGACY_VERSIONS.iter())
        .copied()
        .collect()
}

/// The legacy revision to answer an `initialize` that asked for `requested`.
///
/// A supported legacy revision is echoed back, as the lifecycle rule
/// requires. Otherwise the answer is the newest legacy revision not newer
/// than the one asked for, and the newest legacy revision when there is none
/// (a future revision, an unknown string, a missing field).
///
/// Never a modern revision: `initialize` does not exist there, so an
/// `InitializeResult` naming one would contradict itself.
///
/// The lifecycle text says the fallback "SHOULD be the latest version
/// supported by the server". "Not newer than requested" departs from that in
/// exactly one case that matters: a client asking for `2025-03-26`, which this
/// server does not list. Such a client knows `2025-03-26` and `2024-11-05` and
/// would disconnect on `2025-11-25`; `2024-11-05` is a version it can speak.
/// Revisions are ISO dates, so a string comparison orders them.
#[must_use]
pub fn negotiate_legacy(requested: Option<&str>) -> &'static str {
    let latest = LEGACY_VERSIONS[0];
    let Some(requested) = requested else {
        return latest;
    };
    LEGACY_VERSIONS
        .iter()
        .copied()
        .find(|v| *v <= requested)
        .unwrap_or(latest)
}

/// The `_meta` protocol-version value of a request's `params`, if present.
///
/// A request carrying the key is in the modern form, whatever its value. A
/// request naming a revision this server does not serve has to be recognised
/// as modern so that it is refused with `UnsupportedProtocolVersionError` and
/// not served as legacy. What the value then selects is in
/// [`names_legacy_version`].
#[must_use]
pub fn modern_marker(params: &Value) -> Option<&Value> {
    params.get("_meta")?.get(META_PROTOCOL_VERSION)
}

/// Whether a `_meta` protocol-version value names a legacy revision this server
/// serves.
///
/// The unsupported-version error lists every revision served, as the
/// versioning page requires ("listing the versions it does support") and as its
/// own example does (`["2026-07-28", "2025-11-25"]`), and tells the client to
/// "select a mutually supported version from the `supported` list and retry".
/// A client that retries the same request form with a legacy revision from that
/// list must not get the same error back, so such a request is served by the
/// rules of the revision it names: statelessly, with that revision's result
/// shape and none of the modern fields. The compatibility matrix says it of a
/// dual-era server: "The server serves the client statelessly according to that
/// version."
#[must_use]
pub fn names_legacy_version(value: &Value) -> bool {
    value.as_str().is_some_and(|v| LEGACY_VERSIONS.contains(&v))
}

/// Decode an HTTP header value that a client may have wrapped in the
/// `=?base64?...?=` sentinel format (used by `Mcp-Name` when a name is not
/// plain ASCII, or itself looks like the sentinel).
///
/// A value without the sentinel is returned as it is. `None` means the
/// sentinel was present but its payload is not valid Base64 or not valid
/// UTF-8, which the caller treats as a mismatch.
#[must_use]
pub fn decode_header_value(raw: &str) -> Option<String> {
    const OPEN: &str = "=?base64?";
    const CLOSE: &str = "?=";
    let Some(payload) = raw
        .strip_prefix(OPEN)
        .and_then(|rest| rest.strip_suffix(CLOSE))
    else {
        return Some(raw.to_string());
    };
    String::from_utf8(base64_decode(payload)?).ok()
}

/// Standard-alphabet Base64, padding optional. Hand-rolled because the
/// server takes no dependency for one header.
///
/// Accepts exactly what the Python transport accepts
/// (`decode_header_value` in `bindings/python/src/vedaksha/mcp/server.py`):
/// the final group of data characters is 0, 2 or 3 long, because a lone
/// character carries 6 bits and no encoder writes it, and `=` appears only
/// at the end, no more of it than completes the final group.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let data = s.trim_end_matches('=');
    let padding = s.len() - data.len();
    let leftover = data.len() % 4;
    if leftover == 1 || padding > (4 - leftover) % 4 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for c in data.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xFF).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Whether a request's `Origin` header is acceptable.
///
/// The Streamable HTTP rule is that a server "MUST validate the `Origin`
/// header on all incoming connections to prevent DNS rebinding attacks" and
/// "if the `Origin` header is present and invalid" respond `403`. The
/// specification leaves "invalid" to the operator, so it is defined by the
/// configured origin (`VEDAKSHA_MCP_CORS_ORIGIN`):
///
/// * No `Origin` header is allowed. Browsers attach one to a cross-origin
///   request and a DNS-rebinding page is a browser page, while a command-line
///   or server-side client sends none, and rejecting it would break every
///   non-browser client.
/// * A present `Origin` equal to `allowed` (case-insensitively, ignoring a
///   trailing slash) is allowed.
/// * `allowed` of `*`, the default, admits every origin only while requests
///   need a bearer token (`auth_required`): a rebinding page cannot hold the
///   token, so the token is what stops it. With auth off (`--insecure-no-auth`)
///   nothing else would, so `*` then admits loopback origins alone
///   (`localhost`, `127.0.0.1`, `[::1]`, any scheme and port). Without this, a
///   page on any site could POST a CORS simple request to an unauthenticated
///   server and read the answer.
#[must_use]
pub fn origin_allowed(origin: Option<&str>, allowed: &str, auth_required: bool) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    if allowed == "*" {
        return auth_required || is_loopback_origin(origin);
    }
    origin
        .trim()
        .trim_end_matches('/')
        .eq_ignore_ascii_case(allowed.trim().trim_end_matches('/'))
}

/// Whether an `Origin` value (`scheme://host[:port]`) names a loopback host.
fn is_loopback_origin(origin: &str) -> bool {
    let Some((_, rest)) = origin.trim().split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().map_or("", |h| h)
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_versions_lists_modern_then_legacy_newest_first() {
        assert_eq!(
            supported_versions(),
            ["2026-07-28", "2025-11-25", "2025-06-18", "2024-11-05"]
        );
    }

    #[test]
    fn version_lists_are_sorted_newest_first() {
        // `negotiate_legacy` and the unsupported-version error both lean on
        // the order; a list edited out of order would silently change them.
        let all = supported_versions();
        assert!(all.windows(2).all(|w| w[0] > w[1]), "{all:?}");
    }

    #[test]
    fn negotiate_echoes_a_supported_legacy_version() {
        for v in LEGACY_VERSIONS {
            assert_eq!(negotiate_legacy(Some(v)), v);
        }
    }

    #[test]
    fn negotiate_falls_back_to_the_latest_legacy_version() {
        let latest = "2025-11-25";
        // Missing, a future revision, a modern revision (which has no
        // `initialize`), and strings that are not versions at all.
        for requested in [
            None,
            Some("2027-01-01"),
            Some("2026-07-28"),
            Some("1.0.0"),
            Some("1900-01-01"),
            Some("not a version"),
            Some(""),
        ] {
            assert_eq!(negotiate_legacy(requested), latest, "{requested:?}");
        }
    }

    #[test]
    fn negotiate_gives_a_2025_03_26_client_a_version_it_can_speak() {
        assert_eq!(negotiate_legacy(Some("2025-03-26")), "2024-11-05");
        assert_eq!(negotiate_legacy(Some("2025-09-01")), "2025-06-18");
    }

    #[test]
    fn negotiate_never_returns_a_modern_version() {
        for requested in [None, Some("2026-07-28"), Some("2099-01-01")] {
            assert!(!MODERN_VERSIONS.contains(&negotiate_legacy(requested)));
        }
    }

    #[test]
    fn modern_marker_is_the_presence_of_the_meta_version() {
        let modern = serde_json::json!({"_meta": {META_PROTOCOL_VERSION: "2026-07-28"}});
        assert_eq!(
            modern_marker(&modern),
            Some(&serde_json::json!("2026-07-28"))
        );
        // A non-string value is still the marker; it is rejected later.
        let odd = serde_json::json!({"_meta": {META_PROTOCOL_VERSION: 7}});
        assert!(modern_marker(&odd).is_some());
        // Progress tokens and an empty `_meta` do not make a request modern.
        assert!(modern_marker(&serde_json::json!({"_meta": {"progressToken": 1}})).is_none());
        assert!(modern_marker(&serde_json::json!({"_meta": {}})).is_none());
        assert!(modern_marker(&serde_json::json!({"name": "x"})).is_none());
        assert!(modern_marker(&Value::Null).is_none());
    }

    #[test]
    fn header_values_without_the_sentinel_pass_through() {
        assert_eq!(
            decode_header_value("compute_dasha").as_deref(),
            Some("compute_dasha")
        );
        assert_eq!(decode_header_value("").as_deref(), Some(""));
        // A value that only starts or only ends like the sentinel is plain.
        assert_eq!(
            decode_header_value("=?base64?abc").as_deref(),
            Some("=?base64?abc")
        );
    }

    #[test]
    fn header_values_in_the_sentinel_are_decoded() {
        // The examples from the specification's Value Encoding table.
        assert_eq!(
            decode_header_value("=?base64?SGVsbG8sIOS4lueVjA==?=").as_deref(),
            Some("Hello, 世界")
        );
        assert_eq!(
            decode_header_value("=?base64?IHBhZGRlZCA=?=").as_deref(),
            Some(" padded ")
        );
        assert_eq!(
            decode_header_value("=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?=").as_deref(),
            Some("=?base64?literal?=")
        );
        // Padding is optional.
        assert_eq!(
            decode_header_value("=?base64?IHBhZGRlZCA?=").as_deref(),
            Some(" padded ")
        );
    }

    #[test]
    fn a_malformed_sentinel_payload_is_refused() {
        assert_eq!(decode_header_value("=?base64?***?="), None);
        // Valid Base64 of bytes that are not UTF-8.
        assert_eq!(decode_header_value("=?base64?/w==?="), None);
    }

    /// Payloads and what the header decodes them to, `None` for a refusal. The
    /// same table is in `bindings/python/tests/test_mcp_http.py`
    /// (`test_base64_payloads_decode_as_the_rust_transport_decodes_them`), and
    /// the two must keep agreeing: a name one transport accepts and the other
    /// refuses is served by one and rejected by the other.
    const PAYLOADS: [(&str, Option<&str>); 40] = [
        ("", Some("")),
        ("QQ", Some("A")),
        ("QQ=", Some("A")),
        ("QQ==", Some("A")),
        ("QUI", Some("AB")),
        ("QUI=", Some("AB")),
        ("QUJD", Some("ABC")),
        ("Zm9vYg", Some("foob")),
        ("Zm9vYg=", Some("foob")),
        ("Zm9vYg==", Some("foob")),
        ("Zm9vYmE", Some("fooba")),
        ("Zm9vYmE=", Some("fooba")),
        ("5LiW55WM", Some("世界")),
        ("SGVsbG8sIOS4lueVjA==", Some("Hello, 世界")),
        ("SGVsbG8sIOS4lueVjA", Some("Hello, 世界")),
        // Non-zero bits left over in the final group are dropped, as Python does.
        ("QR==", Some("A")),
        // A final group of one character is no Base64 at all.
        ("A", None),
        ("AAAAA", None),
        ("AAAAAAAAA", None),
        // More padding than completes the final group.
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
        // Padding before the end.
        ("QQ==QQ==", None),
        ("QQ==QQ", None),
        ("=QQ", None),
        ("Zg=A", None),
        // Outside the alphabet.
        ("Zm 9v", None),
        ("Zm9v\n", None),
        ("Zm9v-_", None),
        ("QQ==\u{e9}", None),
        ("\u{e9}QQ=", None),
        // Valid Base64 of bytes that are not UTF-8.
        ("/w==", None),
        ("gA==", None),
    ];

    #[test]
    fn base64_payloads_decode_as_the_python_transport_decodes_them() {
        for (payload, expected) in PAYLOADS {
            let header = format!("=?base64?{payload}?=");
            assert_eq!(
                decode_header_value(&header).as_deref(),
                expected,
                "{payload:?}"
            );
        }
        // The table is not vacuous: it holds refusals and acceptances of each
        // padding shape.
        assert!(PAYLOADS.iter().filter(|(_, e)| e.is_none()).count() >= 20);
        assert!(PAYLOADS.iter().filter(|(_, e)| e.is_some()).count() >= 14);
    }

    #[test]
    fn a_final_group_of_one_character_is_refused_not_decoded_to_nothing() {
        // `A` once decoded to the empty string, where Python refused it.
        assert_eq!(decode_header_value("=?base64?A?="), None);
        assert_eq!(decode_header_value("=?base64??=").as_deref(), Some(""));
    }

    #[test]
    fn origin_absent_is_always_allowed() {
        for auth in [true, false] {
            assert!(origin_allowed(None, "*", auth));
            assert!(origin_allowed(None, "https://app.example", auth));
        }
    }

    #[test]
    fn origin_wildcard_allows_any_present_origin_when_auth_is_required() {
        assert!(origin_allowed(Some("https://evil.example"), "*", true));
        assert!(origin_allowed(Some("null"), "*", true));
    }

    #[test]
    fn origin_wildcard_without_auth_admits_loopback_only() {
        for ok in [
            "http://localhost",
            "http://localhost:5173",
            "https://LOCALHOST:8443/",
            "http://127.0.0.1:3000",
            "http://[::1]:8080",
        ] {
            assert!(origin_allowed(Some(ok), "*", false), "{ok}");
        }
        for bad in [
            "https://evil.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "http://evil.example/localhost",
            "null",
            "",
            "localhost",
        ] {
            assert!(!origin_allowed(Some(bad), "*", false), "{bad}");
        }
    }

    #[test]
    fn origin_configured_must_match() {
        let allowed = "https://app.example";
        assert!(origin_allowed(Some("https://app.example"), allowed, false));
        assert!(origin_allowed(Some("HTTPS://App.Example"), allowed, false));
        assert!(origin_allowed(Some("https://app.example/"), allowed, false));
        assert!(!origin_allowed(
            Some("https://evil.example"),
            allowed,
            false
        ));
        assert!(!origin_allowed(Some("http://app.example"), allowed, false));
        assert!(!origin_allowed(
            Some("https://app.example:8443"),
            allowed,
            false
        ));
        assert!(!origin_allowed(Some("null"), allowed, false));
        assert!(!origin_allowed(Some(""), allowed, false));
    }
}
