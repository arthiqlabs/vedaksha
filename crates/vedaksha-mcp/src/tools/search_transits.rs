// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! `search_transits` — search for transiting planet–natal planet aspects
//! within a time window.

use serde::{Deserialize, Serialize};

use crate::validation::{self, McpError};

/// Most natal positions one call accepts. A chart carries the seven grahas, the
/// lunar nodes and a handful of angles or derived points, so this sits well
/// above any real chart; the scan cost grows with the list length.
pub const MAX_NATAL_POSITIONS: usize = 64;

/// Most entries `bodies` may carry: the number of distinct transiting bodies
/// the tool can serve (the seven grahas, the mean node, the true node and the
/// osculating true node). A longer list can only repeat a body, and each entry
/// costs a full scan of the window. The server pins this to its body table
/// with a test.
pub const MAX_TRANSIT_BODIES: usize = 10;

/// A natal planet position for transit-to-natal aspect computation.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NatalPosition {
    /// Planet name (e.g. `"Mars"`, `"Venus"`).
    pub name: String,
    /// Natal sidereal longitude in degrees \[0, 360\).
    pub longitude: f64,
}

/// Input parameters for the `search_transits` tool.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchTransitsInput {
    /// Natal planet positions to check transits against.
    pub natal_positions: Vec<NatalPosition>,
    /// Start of the search window as a Julian Day in **UT1** (Universal
    /// Time) — not TT, not TDB. The engine converts to TT internally for the
    /// dynamical terms. `exact_jd` in each returned event is on the same UT1
    /// scale.
    pub start_jd: f64,
    /// End of the search window as a Julian Day in **UT1** (Universal Time) —
    /// not TT, not TDB.
    pub end_jd: f64,
    /// Transiting bodies to include (e.g. `["Mars", "Jupiter"]`).
    /// Defaults to all planets when absent. At most
    /// [`MAX_TRANSIT_BODIES`] entries; a repeated body is scanned once.
    pub bodies: Option<Vec<String>>,
    /// Aspect types to filter (e.g. `["conjunction", "opposition", "trine"]`).
    /// Defaults to major aspects when absent.
    pub aspects: Option<Vec<String>>,
    /// Maximum orb in degrees (default 1.0).
    pub max_orb: Option<f64>,
}

/// Tool metadata for MCP tool-listing.
#[must_use]
pub fn definition() -> super::ToolDefinition {
    super::ToolDefinition {
        name: "search_transits",
        description: "Search for transiting planet–natal planet aspects within a time window. \
            Supply natal positions and a Julian Day range; receive a list of exact transit \
            moments with aspect type and orb. Every event is an exact crossing, so its applying \
            flag is always true.",
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "natal_positions": {
                    "type": "array",
                    "description": "Array of natal planet positions to check transits against. At most 64 entries.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {
                                "type": "string",
                                "description": "Planet name (e.g. Mars, Venus)"
                            },
                            "longitude": {
                                "type": "number",
                                "description": "Natal sidereal longitude in degrees [0, 360)"
                            }
                        },
                        "required": ["name", "longitude"]
                    },
                    "minItems": 1,
                    "maxItems": 64
                },
                "start_jd": {
                    "type": "number",
                    "description": "Start of the search window as a Julian Day in \
                        UT1 (Universal Time) — not TT, not TDB. The engine converts to TT \
                        internally for the dynamical terms; each event's exact_jd is \
                        returned on this same UT1 scale."
                },
                "end_jd": {
                    "type": "number",
                    "description": "End of the search window as a Julian Day in UT1 \
                        (Universal Time) — not TT, not TDB."
                },
                "bodies": {
                    "type": "array",
                    "items": { "type": "string" },
                    "maxItems": 10,
                    "description": "Transiting bodies to include. Defaults to all planets. At most 10 entries, the number of distinct bodies the tool can serve; a repeated body is scanned once."
                },
                "aspects": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Aspect types to filter (e.g. conjunction, opposition, trine). Defaults to major aspects."
                },
                "max_orb": {
                    "type": "number",
                    "description": "Maximum orb in degrees (default 1.0)",
                    "default": 1.0
                }
            },
            "required": ["natal_positions", "start_jd", "end_jd"]
        }),
        annotations: super::ToolAnnotations::READ_ONLY,
        output_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "start_jd": {
                    "type": "number",
                    "description": "Start of the searched window, echoed back."
                },
                "end_jd": {
                    "type": "number",
                    "description": "End of the searched window, echoed back."
                },
                "max_orb": {
                    "type": "number",
                    "description": "Orb the search used, in degrees."
                },
                "event_count": {
                    "type": "integer",
                    "description": "Number of entries in events."
                },
                "events": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "transiting_body": {
                                "type": "string",
                                "description": "Transiting graha."
                            },
                            "natal_body": {
                                "type": "string",
                                "description": "Natal point aspected."
                            },
                            "aspect_type": {
                                "type": "string",
                                "description": "Aspect name."
                            },
                            "exact_jd": {
                                "type": "number",
                                "description": "Julian Day at which the aspect is closest to exact."
                            },
                            "exact_orb": {
                                "type": "number",
                                "description": "Orb at that moment, in degrees."
                            },
                            "applying": {
                                "type": "boolean",
                                "description": "Always true. An event is an exact crossing, and the orb closes into every crossing, so no separating event is returned. The field is kept so the output keeps its shape. For a flag that varies, see compute_transit, which reports applying at an arbitrary moment."
                            }
                        },
                        "required": [
                            "transiting_body",
                            "natal_body",
                            "aspect_type",
                            "exact_jd"
                        ]
                    }
                }
            },
            "required": [
                "start_jd",
                "end_jd",
                "event_count",
                "events"
            ]
        })),
        structured_key: None,
    }
}

/// Validate all input fields before computation.
///
/// # Errors
///
/// Returns the first [`McpError`] encountered.
pub fn validate(input: &SearchTransitsInput) -> Result<(), McpError> {
    validation::validate_search_span(input.start_jd, input.end_jd)?;

    if input.natal_positions.is_empty() {
        return Err(McpError::invalid_parameter(
            "natal_positions",
            "at least one natal position must be provided",
        ));
    }

    if input.natal_positions.len() > MAX_NATAL_POSITIONS {
        return Err(McpError::invalid_parameter(
            "natal_positions",
            &format!(
                "at most {MAX_NATAL_POSITIONS} natal positions are accepted, got {}",
                input.natal_positions.len()
            ),
        ));
    }

    if let Some(bodies) = &input.bodies
        && bodies.len() > MAX_TRANSIT_BODIES
    {
        return Err(McpError::invalid_parameter(
            "bodies",
            &format!(
                "at most {MAX_TRANSIT_BODIES} bodies are accepted (the number of distinct \
                 transiting bodies), got {}",
                bodies.len()
            ),
        ));
    }

    for pos in &input.natal_positions {
        if pos.name.is_empty() {
            return Err(McpError::invalid_parameter(
                "natal_positions",
                "planet name must not be empty",
            ));
        }
        if !pos.longitude.is_finite() || !(0.0..360.0).contains(&pos.longitude) {
            return Err(McpError::invalid_parameter(
                "natal_positions",
                &format!(
                    "longitude {} for '{}' must be in [0, 360)",
                    pos.longitude, pos.name
                ),
            ));
        }
    }

    if let Some(orb) = input.max_orb
        && (!orb.is_finite() || orb <= 0.0 || orb > 30.0)
    {
        return Err(McpError::invalid_parameter(
            "max_orb",
            "max_orb must be a positive finite number not exceeding 30 degrees",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::JD_MIN;

    fn valid_input() -> SearchTransitsInput {
        SearchTransitsInput {
            natal_positions: vec![NatalPosition {
                name: "Mars".into(),
                longitude: 45.0,
            }],
            start_jd: 2_451_545.0,
            end_jd: 2_451_545.0 + 365.0,
            bodies: None,
            aspects: None,
            max_orb: None,
        }
    }

    #[test]
    fn validate_accepts_valid_input() {
        assert!(validate(&valid_input()).is_ok());
    }

    #[test]
    fn validate_rejects_jd_range_too_large() {
        let mut input = valid_input();
        input.end_jd = input.start_jd + 40_000.0; // > 100 years
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "SEARCH_RANGE_TOO_LARGE");
    }

    #[test]
    fn validate_rejects_start_jd_below_min() {
        let mut input = valid_input();
        input.start_jd = JD_MIN - 1.0;
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "DATE_OUT_OF_RANGE");
    }

    #[test]
    fn validate_rejects_empty_natal_positions() {
        let mut input = valid_input();
        input.natal_positions = vec![];
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_PARAMETER");
    }

    #[test]
    fn validate_rejects_invalid_natal_longitude() {
        let mut input = valid_input();
        input.natal_positions[0].longitude = 400.0;
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_PARAMETER");
    }

    #[test]
    fn validate_caps_natal_positions() {
        let mut input = valid_input();
        let one = input.natal_positions[0].clone();
        input.natal_positions = vec![one; MAX_NATAL_POSITIONS];
        assert!(validate(&input).is_ok(), "the limit itself is accepted");
        input.natal_positions.push(input.natal_positions[0].clone());
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_PARAMETER");
        assert!(err.message.contains("natal_positions"), "{}", err.message);
    }

    #[test]
    fn validate_caps_bodies_at_the_distinct_body_count() {
        let mut input = valid_input();
        input.bodies = Some(vec!["Saturn".into(); MAX_TRANSIT_BODIES]);
        assert!(validate(&input).is_ok(), "the limit itself is accepted");
        input.bodies = Some(vec!["Saturn".into(); MAX_TRANSIT_BODIES + 1]);
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_PARAMETER");
        assert!(err.message.contains("bodies"), "{}", err.message);
    }

    #[test]
    fn validate_rejects_zero_orb() {
        let mut input = valid_input();
        input.max_orb = Some(0.0);
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_PARAMETER");
    }

    #[test]
    fn definition_has_required_fields() {
        let def = definition();
        let required = def.input_schema["required"].as_array().unwrap();
        let names: Vec<&str> = required.iter().map(|v| v.as_str().unwrap()).collect();
        assert!(names.contains(&"natal_positions"));
        assert!(names.contains(&"start_jd"));
        assert!(names.contains(&"end_jd"));
    }
}
