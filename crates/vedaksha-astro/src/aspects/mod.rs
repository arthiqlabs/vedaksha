// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Aspect calculation and pattern detection.
//!
//! Source: Standard astrological definitions. Orb tables from William Lilly.

pub mod patterns;

/// Type of aspect between two celestial bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AspectType {
    // Major
    /// 0°
    Conjunction,
    /// 60°
    Sextile,
    /// 90°
    Square,
    /// 120°
    Trine,
    /// 180°
    Opposition,
    // Minor
    /// 30°
    SemiSextile,
    /// 150°
    Quincunx,
    /// 45°
    SemiSquare,
    /// 135°
    Sesquiquadrate,
    /// 72°
    Quintile,
    /// 144°
    BiQuintile,
}

impl AspectType {
    /// The exact angle of this aspect in degrees.
    #[must_use]
    pub const fn angle(&self) -> f64 {
        match self {
            Self::Conjunction => 0.0,
            Self::Sextile => 60.0,
            Self::Square => 90.0,
            Self::Trine => 120.0,
            Self::Opposition => 180.0,
            Self::SemiSextile => 30.0,
            Self::Quincunx => 150.0,
            Self::SemiSquare => 45.0,
            Self::Sesquiquadrate => 135.0,
            Self::Quintile => 72.0,
            Self::BiQuintile => 144.0,
        }
    }

    /// Whether this is a major (Ptolemaic) aspect.
    #[must_use]
    pub const fn is_major(&self) -> bool {
        matches!(
            self,
            Self::Conjunction | Self::Sextile | Self::Square | Self::Trine | Self::Opposition
        )
    }

    /// Default orb for this aspect in degrees.
    ///
    /// Source: Traditional orbs from William Lilly.
    #[must_use]
    pub const fn default_orb(&self) -> f64 {
        match self {
            Self::Sextile => 6.0,
            Self::Square => 7.0,
            Self::Conjunction | Self::Trine | Self::Opposition => 8.0,
            Self::SemiSextile
            | Self::Quincunx
            | Self::SemiSquare
            | Self::Sesquiquadrate
            | Self::Quintile
            | Self::BiQuintile => 2.0,
        }
    }

    /// All aspect types.
    pub const ALL: &'static [Self] = &[
        Self::Conjunction,
        Self::Sextile,
        Self::Square,
        Self::Trine,
        Self::Opposition,
        Self::SemiSextile,
        Self::Quincunx,
        Self::SemiSquare,
        Self::Sesquiquadrate,
        Self::Quintile,
        Self::BiQuintile,
    ];

    /// Major aspects only.
    pub const MAJOR: &'static [Self] = &[
        Self::Conjunction,
        Self::Sextile,
        Self::Square,
        Self::Trine,
        Self::Opposition,
    ];
}

/// Whether a body is applying to or separating from an aspect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AspectMotion {
    /// Bodies are moving closer to exact aspect.
    Applying,
    /// Bodies are moving away from exact aspect.
    Separating,
}

/// A detected aspect between two bodies.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Aspect {
    /// Index of the first body.
    pub body1_index: usize,
    /// Index of the second body.
    pub body2_index: usize,
    /// The type of aspect.
    pub aspect_type: AspectType,
    /// The exact orb (difference from exact aspect angle) in degrees.
    pub orb: f64,
    /// Whether applying or separating.
    pub motion: AspectMotion,
    /// Aspect strength: 1.0 at exact, 0.0 at orb boundary (inverse orb ratio).
    pub strength: f64,
}

/// A body's position and speed for aspect calculation.
#[derive(Debug, Clone, Copy)]
pub struct BodyPosition {
    /// Ecliptic longitude in degrees \[0, 360).
    pub longitude: f64,
    /// Daily speed in degrees/day (positive = direct, negative = retrograde).
    pub speed: f64,
}

/// Find all aspects between a set of bodies.
///
/// Checks all pairs. Uses the provided aspect types and their default orbs.
///
/// # Arguments
/// * `positions` — array of body positions
/// * `aspect_types` — which aspects to check for (e.g., `AspectType::MAJOR`)
/// * `orb_factor` — multiplier for default orbs (1.0 = standard, 0.5 = tight)
#[must_use]
pub fn find_aspects(
    positions: &[BodyPosition],
    aspect_types: &[AspectType],
    orb_factor: f64,
) -> Vec<Aspect> {
    let mut aspects = Vec::new();

    for i in 0..positions.len() {
        for j in (i + 1)..positions.len() {
            let separation = vedaksha_math::angle::angular_separation(
                positions[i].longitude,
                positions[j].longitude,
            );

            for &aspect_type in aspect_types {
                let target_angle = aspect_type.angle();
                let max_orb = aspect_type.default_orb() * orb_factor;
                let orb = (separation - target_angle).abs();

                if orb <= max_orb {
                    let relative_speed = positions[i].speed - positions[j].speed;
                    let motion = determine_motion(
                        positions[i].longitude,
                        positions[j].longitude,
                        relative_speed,
                        target_angle,
                    );

                    let strength = 1.0 - orb / max_orb;

                    aspects.push(Aspect {
                        body1_index: i,
                        body2_index: j,
                        aspect_type,
                        orb,
                        motion,
                        strength,
                    });
                }
            }
        }
    }

    aspects
}

/// Determine if an aspect is applying or separating.
///
/// Steps the pair a short time forward and asks whether the orb to the nearest
/// equivalent target shrank. The same measure is used for the current position
/// and the stepped one, so the answer does not depend on which body is listed
/// first.
fn determine_motion(lon1: f64, lon2: f64, relative_speed: f64, target_angle: f64) -> AspectMotion {
    // The separation `|d|`, with `d` the signed short-way difference in
    // (-180, 180], changes at `relative_speed` signed by the side body 1 is on.
    // The orb is `||d| - target|`, so it closes exactly when the separation's
    // rate and the offset from exact have opposite signs. This is the
    // derivative itself, where a finite forward step misread the motion
    // whenever the orb was smaller than the step's travel.
    let d = vedaksha_math::angle::normalize_degrees(lon1 - lon2 + 180.0) - 180.0;
    let offset_from_exact = d.abs() - target_angle;
    let separation_rate = if d == 0.0 {
        relative_speed.abs()
    } else if d == -180.0 {
        -relative_speed.abs()
    } else {
        d.signum() * relative_speed
    };
    if offset_from_exact.signum() * separation_rate < 0.0 && offset_from_exact != 0.0 {
        AspectMotion::Applying
    } else {
        AspectMotion::Separating
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    fn pos(longitude: f64, speed: f64) -> BodyPosition {
        BodyPosition { longitude, speed }
    }

    // --- AspectType helpers ---

    #[test]
    fn conjunction_angle_is_zero() {
        assert!((AspectType::Conjunction.angle() - 0.0).abs() < EPS);
    }

    #[test]
    fn opposition_angle_is_180() {
        assert!((AspectType::Opposition.angle() - 180.0).abs() < EPS);
    }

    #[test]
    fn is_major_for_trine() {
        assert!(AspectType::Trine.is_major());
    }

    #[test]
    fn is_not_major_for_quincunx() {
        assert!(!AspectType::Quincunx.is_major());
    }

    // --- find_aspects: basic detection ---

    #[test]
    fn detects_sextile_at_60_degrees() {
        let positions = [pos(0.0, 1.0), pos(60.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        assert!(
            aspects.iter().any(|a| a.aspect_type == AspectType::Sextile),
            "Expected a sextile"
        );
    }

    #[test]
    fn detects_square_at_90_degrees() {
        let positions = [pos(0.0, 1.0), pos(90.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        assert!(
            aspects.iter().any(|a| a.aspect_type == AspectType::Square),
            "Expected a square"
        );
    }

    #[test]
    fn detects_trine_at_120_degrees() {
        let positions = [pos(0.0, 1.0), pos(120.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        assert!(
            aspects.iter().any(|a| a.aspect_type == AspectType::Trine),
            "Expected a trine"
        );
    }

    #[test]
    fn detects_conjunction_wrap_around() {
        // 359° and 1° are 2° apart — well within conjunction orb of 8°
        let positions = [pos(359.0, 1.0), pos(1.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        assert!(
            aspects
                .iter()
                .any(|a| a.aspect_type == AspectType::Conjunction),
            "Expected a conjunction across 0°"
        );
    }

    #[test]
    fn orb_boundary_just_within_trine() {
        // 0° and 127° → separation = 127°, orb from 120° = 7° ≤ 8° (trine orb)
        let positions = [pos(0.0, 1.0), pos(127.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        assert!(
            aspects.iter().any(|a| a.aspect_type == AspectType::Trine),
            "Expected trine within orb"
        );
    }

    #[test]
    fn no_trine_outside_orb() {
        // 0° and 129° → separation = 129°, orb = 9° > 8° (trine orb)
        let positions = [pos(0.0, 1.0), pos(129.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        assert!(
            !aspects.iter().any(|a| a.aspect_type == AspectType::Trine),
            "Should not find trine outside orb"
        );
    }

    #[test]
    fn applying_when_faster_body_approaches() {
        // Body at 118° moving at 2°/day, body at 120° stationary.
        // Faster body is catching up to trine → applying.
        let positions = [pos(118.0, 2.0), pos(0.0, 0.0)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        let trine = aspects.iter().find(|a| a.aspect_type == AspectType::Trine);
        assert!(trine.is_some(), "Expected a trine");
        assert_eq!(
            trine.unwrap().motion,
            AspectMotion::Applying,
            "Should be applying"
        );
    }

    #[test]
    fn separating_when_bodies_move_apart() {
        // Body at 122° moving at 2°/day, body at 0° stationary.
        // Faster body already past trine and moving further.
        let positions = [pos(122.0, 2.0), pos(0.0, 0.0)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        let trine = aspects.iter().find(|a| a.aspect_type == AspectType::Trine);
        assert!(trine.is_some(), "Expected a trine");
        assert_eq!(
            trine.unwrap().motion,
            AspectMotion::Separating,
            "Should be separating"
        );
    }

    // --- determine_motion: both body orders ---
    //
    // Internal audit finding: the orb was measured against `target_angle` only,
    // so when body 1 sat behind body 2 (`lon1 - lon2` above 180 degrees) the
    // equivalent target is `360 - target_angle` and applying/separating came out
    // inverted for every aspect but the conjunction and the opposition.
    //
    // Each case is derived by hand from the geometry, not from the code under
    // test: the separation of the pair is `y` (or `360 - y` when the second body
    // sits behind the first), and the mover advances by `speed` per day.

    /// The aspect `kind` found in `aspects`, or a failure naming the case.
    fn motion_of(aspects: &[Aspect], kind: AspectType, case: &str) -> AspectMotion {
        aspects
            .iter()
            .find(|a| a.aspect_type == kind)
            .unwrap_or_else(|| panic!("{case}: no {kind:?} found in {aspects:?}"))
            .motion
    }

    #[test]
    fn motion_is_right_when_the_orb_is_under_one_step_of_travel() {
        // Internal audit finding: motion was read from a forward step of 0.01
        // day, so a fast mover within that step's travel of exact (the Moon at
        // ~13 deg/day travels 0.13 deg) stepped THROUGH exact and was reported
        // separating while still closing. Hand-derived: the still body sits
        // 120.05 deg ahead, the mover advances, so the separation shrinks
        // toward 120 and the trine is applying.
        let case = "Moon-speed mover 0.05 deg short of an exact trine";
        for positions in [
            [pos(0.0, 13.0), pos(120.05, 0.0)],
            [pos(120.05, 0.0), pos(0.0, 13.0)],
        ] {
            let aspects = find_aspects(&positions, &[AspectType::Trine], 1.0);
            assert_eq!(
                motion_of(&aspects, AspectType::Trine, case),
                AspectMotion::Applying,
                "{case}"
            );
        }
        // The same pair just past exact is separating.
        let past = find_aspects(
            &[pos(0.0, 13.0), pos(119.95, 0.0)],
            &[AspectType::Trine],
            1.0,
        );
        assert_eq!(
            motion_of(&past, AspectType::Trine, "just past exact"),
            AspectMotion::Separating
        );
    }

    #[test]
    fn motion_is_right_for_either_body_order_and_either_side() {
        for (kind, target) in [
            (AspectType::Sextile, 60.0),
            (AspectType::Square, 90.0),
            (AspectType::Trine, 120.0),
        ] {
            // (mover speed, offset of the still body from the mover, expected)
            //
            // The still body at `target + 2` ahead of the mover (+2 past exact):
            //   mover forward  -> separation shrinks toward `target`  -> Applying
            //   mover backward -> separation grows away from `target` -> Separating
            // The still body at `target - 2` ahead (2 short of exact): the reverse.
            // The still body BEHIND the mover (`360 - (target +/- 2)`) has the
            // same separation, but a forward mover now opens it, so each answer
            // flips again.
            let cases = [
                (1.0, target + 2.0, AspectMotion::Applying),
                (-1.0, target + 2.0, AspectMotion::Separating),
                (1.0, target - 2.0, AspectMotion::Separating),
                (-1.0, target - 2.0, AspectMotion::Applying),
                (1.0, 360.0 - (target + 2.0), AspectMotion::Separating),
                (-1.0, 360.0 - (target + 2.0), AspectMotion::Applying),
                (1.0, 360.0 - (target - 2.0), AspectMotion::Applying),
                (-1.0, 360.0 - (target - 2.0), AspectMotion::Separating),
            ];
            for (speed, still_lon, expected) in cases {
                let case = format!("{kind:?}, mover speed {speed}, still body at {still_lon}");
                // Mover first, then still body first: the answer must not
                // depend on which body is listed first.
                let mover_first =
                    find_aspects(&[pos(0.0, speed), pos(still_lon, 0.0)], &[kind], 1.0);
                assert_eq!(
                    motion_of(&mover_first, kind, &case),
                    expected,
                    "{case}, mover listed first"
                );
                let still_first =
                    find_aspects(&[pos(still_lon, 0.0), pos(0.0, speed)], &[kind], 1.0);
                assert_eq!(
                    motion_of(&still_first, kind, &case),
                    expected,
                    "{case}, still body listed first"
                );
            }
        }
    }

    #[test]
    fn trine_seen_from_the_body_behind_is_applying() {
        // The internal audit's example: 0 deg moving at +1 deg/day, 122 deg still.
        // The separation is 122 and shrinks toward 120, so the trine applies.
        let aspects = find_aspects(&[pos(0.0, 1.0), pos(122.0, 0.0)], AspectType::MAJOR, 1.0);
        assert_eq!(
            motion_of(&aspects, AspectType::Trine, "audit example"),
            AspectMotion::Applying
        );
    }

    #[test]
    fn exact_aspect_has_strength_one() {
        let positions = [pos(0.0, 1.0), pos(120.0, 0.0)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 1.0);
        let trine = aspects
            .iter()
            .find(|a| a.aspect_type == AspectType::Trine)
            .expect("Expected a trine");
        assert!(
            (trine.strength - 1.0).abs() < EPS,
            "Exact aspect should have strength 1.0, got {}",
            trine.strength
        );
    }

    #[test]
    fn orb_factor_restricts_detection() {
        // With tight orb_factor=0.1, only very close aspects detected.
        // 0° and 127° (orb=7°) should not be found with trine orb * 0.1 = 0.8°
        let positions = [pos(0.0, 1.0), pos(127.0, 0.5)];
        let aspects = find_aspects(&positions, AspectType::MAJOR, 0.1);
        assert!(
            !aspects.iter().any(|a| a.aspect_type == AspectType::Trine),
            "Should not find trine with very tight orb factor"
        );
    }
}
