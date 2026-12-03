// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! `compute_transit` — compute transiting planet positions relative to a
//! natal chart at a given moment.

use serde::Deserialize;

use crate::validation::{self, McpError};

/// Input parameters for the `compute_transit` tool.
#[derive(Debug, Clone, Deserialize)]
pub struct ComputeTransitInput {
    /// Julian Day of the natal chart in **UT1** (Universal Time) — not TT,
    /// not TDB. The engine converts to TT internally for the dynamical terms
    /// (planetary positions, nutation, obliquity).
    pub natal_jd: f64,
    /// Natal geographic latitude in degrees \[-90, +90\].
    pub natal_lat: f64,
    /// Natal geographic longitude in degrees \[-180, +180\], east positive.
    pub natal_lon: f64,
    /// Julian Day of the transit moment to compute, in **UT1** (Universal
    /// Time) — not TT, not TDB. The engine converts to TT internally for the
    /// dynamical terms.
    pub transit_jd: f64,
}

/// Tool metadata for MCP tool-listing.
#[must_use]
pub fn definition() -> super::ToolDefinition {
    super::ToolDefinition {
        name: "compute_transit",
        description: "Compute transiting planet positions relative to a natal chart at a specific \
            moment. Returns planet longitudes for the transit time alongside natal positions, \
            enabling aspect calculation between transit and natal placements.",
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "natal_jd": {
                    "type": "number",
                    "description": "Julian Day of the natal chart in UT1 \
                        (Universal Time) — not TT, not TDB. The engine converts to TT \
                        internally for the dynamical terms."
                },
                "natal_lat": {
                    "type": "number",
                    "description": "Natal geographic latitude in degrees [-90, +90]"
                },
                "natal_lon": {
                    "type": "number",
                    "description": "Natal geographic longitude in degrees [-180, +180], east positive"
                },
                "transit_jd": {
                    "type": "number",
                    "description": "Julian Day of the transit moment to compute, \
                        in UT1 (Universal Time) — not TT, not TDB. The engine converts to \
                        TT internally for the dynamical terms."
                }
            },
            "required": ["natal_jd", "natal_lat", "natal_lon", "transit_jd"]
        }),
        annotations: super::ToolAnnotations::READ_ONLY,
        output_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "natal_jd": {
                    "type": "number",
                    "description": "Julian Day of the natal chart, echoed back."
                },
                "transit_jd": {
                    "type": "number",
                    "description": "Julian Day of the transit moment, echoed back."
                },
                "natal_positions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {
                                "type": "string",
                                "description": "Body name."
                            },
                            "longitude": {
                                "type": "number",
                                "description": "Longitude in degrees [0, 360), sidereal when an ayanamsha was applied."
                            },
                            "latitude": {
                                "type": "number",
                                "description": "Ecliptic latitude in degrees."
                            },
                            "distance": {
                                "type": "number",
                                "description": "Distance from the observer in AU."
                            },
                            "speed": {
                                "type": "number",
                                "description": "Daily motion in degrees per day, negative when retrograde."
                            }
                        },
                        "required": [
                            "name",
                            "longitude",
                            "latitude",
                            "distance",
                            "speed"
                        ]
                    },
                    "description": "Natal positions used for the comparison."
                },
                "transit_positions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {
                                "type": "string",
                                "description": "Body name."
                            },
                            "longitude": {
                                "type": "number",
                                "description": "Longitude in degrees [0, 360), sidereal when an ayanamsha was applied."
                            },
                            "latitude": {
                                "type": "number",
                                "description": "Ecliptic latitude in degrees."
                            },
                            "distance": {
                                "type": "number",
                                "description": "Distance from the observer in AU."
                            },
                            "speed": {
                                "type": "number",
                                "description": "Daily motion in degrees per day, negative when retrograde."
                            }
                        },
                        "required": [
                            "name",
                            "longitude",
                            "latitude",
                            "distance",
                            "speed"
                        ]
                    },
                    "description": "Positions at the transit moment."
                },
                "transit_natal_aspects": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "transit_body": {
                                "type": "string",
                                "description": "Transiting graha."
                            },
                            "transit_body_index": {
                                "type": "integer",
                                "description": "Index into transit_positions."
                            },
                            "natal_body": {
                                "type": "string",
                                "description": "Natal graha aspected."
                            },
                            "natal_body_index": {
                                "type": "integer",
                                "description": "Index into natal_positions."
                            },
                            "aspect_type": {
                                "type": "string",
                                "description": "Aspect name."
                            },
                            "aspect_angle": {
                                "type": "number",
                                "description": "Exact angle of the aspect in degrees."
                            },
                            "orb": {
                                "type": "number",
                                "description": "Departure from exact, in degrees."
                            },
                            "applying": {
                                "type": "boolean",
                                "description": "True when the aspect is closing."
                            }
                        },
                        "required": [
                            "transit_body",
                            "natal_body",
                            "aspect_type",
                            "orb"
                        ]
                    }
                }
            },
            "required": [
                "natal_jd",
                "transit_jd",
                "natal_positions",
                "transit_positions",
                "transit_natal_aspects"
            ]
        })),
        structured_key: None,
    }
}

/// Whether a transiting body is closing on an exact aspect to a natal point.
///
/// "Closing" is the question search_transits asks of its event: does the
/// distance from exact shrink as time advances. The natal point is fixed, so
/// the only motion is the transiting body's `transit_speed` (degrees per day,
/// negative when retrograde).
///
/// The orb is `|separation - aspect_angle|`, with the separation the shorter
/// arc between the two longitudes. Which way that separation changes follows
/// from the signed offset `d` of the transit from the natal point, taken in
/// `[-180, 180)`: the separation is `|d|`, so a body ahead of the natal point
/// (`d > 0`) lengthens it by moving forward and a body behind it (`d < 0`)
/// lengthens it by moving back. At `d == 0` any motion lengthens it and at
/// `d == -180` (the antipode) any motion shortens it. An aspect that is exactly
/// on its angle is not closing, and neither is a body at a standstill.
#[must_use]
pub fn aspect_is_applying(
    transit_longitude: f64,
    natal_longitude: f64,
    aspect_angle: f64,
    transit_speed: f64,
) -> bool {
    if !(transit_longitude.is_finite()
        && natal_longitude.is_finite()
        && aspect_angle.is_finite()
        && transit_speed.is_finite())
    {
        return false;
    }
    let d = (transit_longitude - natal_longitude + 180.0).rem_euclid(360.0) - 180.0;
    let offset_from_exact = d.abs() - aspect_angle;
    if offset_from_exact == 0.0 {
        return false;
    }
    // Rate of change of the separation `|d|`, in degrees per day.
    let separation_rate = if d == 0.0 {
        transit_speed.abs()
    } else if d == -180.0 {
        -transit_speed.abs()
    } else if d > 0.0 {
        transit_speed
    } else {
        -transit_speed
    };
    // The orb is `|offset_from_exact|`, so its rate is the separation's rate
    // signed by which side of exact the body is on.
    offset_from_exact.signum() * separation_rate < 0.0
}

/// Validate all input fields before computation.
///
/// # Errors
///
/// Returns the first [`McpError`] encountered.
pub fn validate(input: &ComputeTransitInput) -> Result<(), McpError> {
    validation::validate_jd(input.natal_jd)?;
    validation::validate_latitude(input.natal_lat)?;
    validation::validate_longitude(input.natal_lon)?;
    validation::validate_jd(input.transit_jd)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::{JD_MAX, JD_MIN};

    fn valid_input() -> ComputeTransitInput {
        ComputeTransitInput {
            natal_jd: 2_451_545.0,
            natal_lat: 28.6,
            natal_lon: 77.2,
            transit_jd: 2_451_910.0,
        }
    }

    #[test]
    fn validate_accepts_valid_input() {
        assert!(validate(&valid_input()).is_ok());
    }

    #[test]
    fn validate_rejects_natal_jd_below_min() {
        let mut input = valid_input();
        input.natal_jd = JD_MIN - 1.0;
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "DATE_OUT_OF_RANGE");
    }

    #[test]
    fn validate_rejects_transit_jd_above_max() {
        let mut input = valid_input();
        input.transit_jd = JD_MAX + 1.0;
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "DATE_OUT_OF_RANGE");
    }

    #[test]
    fn validate_rejects_invalid_natal_lat() {
        let mut input = valid_input();
        input.natal_lat = 95.0;
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_LATITUDE");
    }

    #[test]
    fn validate_rejects_invalid_natal_lon() {
        let mut input = valid_input();
        input.natal_lon = -200.0;
        let err = validate(&input).unwrap_err();
        assert_eq!(err.error_code, "INVALID_LONGITUDE");
    }

    const NATAL: f64 = 100.0;

    #[test]
    fn direct_body_before_exact_conjunction_is_applying() {
        // 0.5 deg short of the natal point, moving forward.
        assert!(aspect_is_applying(99.5, NATAL, 0.0, 1.0));
    }

    #[test]
    fn direct_body_past_exact_conjunction_is_separating() {
        // The internal audit's case: 0.5 deg past the natal point, moving forward.
        assert!(!aspect_is_applying(100.5, NATAL, 0.0, 1.0));
    }

    #[test]
    fn retrograde_mirror_of_the_conjunction_cases() {
        // Past exact and moving back: closing. Short of exact and moving back: opening.
        assert!(aspect_is_applying(100.5, NATAL, 0.0, -1.0));
        assert!(!aspect_is_applying(99.5, NATAL, 0.0, -1.0));
    }

    #[test]
    fn square_is_judged_on_both_sides_and_both_directions() {
        // Exact square is at 190 (ahead) and 10 (behind) of a natal point at 100.
        // Ahead of the natal point: 189 is short of 190.
        assert!(aspect_is_applying(189.0, NATAL, 90.0, 1.0));
        assert!(!aspect_is_applying(191.0, NATAL, 90.0, 1.0));
        assert!(aspect_is_applying(191.0, NATAL, 90.0, -1.0));
        assert!(!aspect_is_applying(189.0, NATAL, 90.0, -1.0));
        // Behind the natal point: exact at 10; 11 is past it in the direct sense.
        assert!(aspect_is_applying(9.0, NATAL, 90.0, 1.0));
        assert!(!aspect_is_applying(11.0, NATAL, 90.0, 1.0));
        assert!(aspect_is_applying(11.0, NATAL, 90.0, -1.0));
        assert!(!aspect_is_applying(9.0, NATAL, 90.0, -1.0));
    }

    #[test]
    fn opposition_closes_from_either_side() {
        // Exact opposition to 100 is at 280. Direct 279 closes, 281 opens.
        assert!(aspect_is_applying(279.0, NATAL, 180.0, 1.0));
        assert!(!aspect_is_applying(281.0, NATAL, 180.0, 1.0));
        assert!(aspect_is_applying(281.0, NATAL, 180.0, -1.0));
        assert!(!aspect_is_applying(279.0, NATAL, 180.0, -1.0));
    }

    #[test]
    fn trine_across_the_zero_degree_wrap() {
        // Natal at 350: exact trine ahead is at 110, behind at 230.
        assert!(aspect_is_applying(109.0, 350.0, 120.0, 1.0));
        assert!(!aspect_is_applying(111.0, 350.0, 120.0, 1.0));
        assert!(!aspect_is_applying(231.0, 350.0, 120.0, 1.0));
        assert!(aspect_is_applying(229.0, 350.0, 120.0, 1.0));
    }

    #[test]
    fn exact_or_stationary_is_not_closing() {
        assert!(!aspect_is_applying(100.0, NATAL, 0.0, 1.0));
        assert!(!aspect_is_applying(190.0, NATAL, 90.0, 1.0));
        assert!(!aspect_is_applying(99.5, NATAL, 0.0, 0.0));
        assert!(!aspect_is_applying(99.5, NATAL, 0.0, f64::NAN));
    }

    #[test]
    fn definition_has_required_fields() {
        let def = definition();
        let required = def.input_schema["required"].as_array().unwrap();
        let names: Vec<&str> = required.iter().map(|v| v.as_str().unwrap()).collect();
        assert!(names.contains(&"natal_jd"));
        assert!(names.contains(&"natal_lat"));
        assert!(names.contains(&"natal_lon"));
        assert!(names.contains(&"transit_jd"));
    }
}
