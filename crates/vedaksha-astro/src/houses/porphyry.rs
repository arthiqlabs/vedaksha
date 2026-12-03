// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Porphyry house system.
//!
//! Trisects each quadrant between the angles (ASC, MC, DSC, IC).
//! Simple proportional division — no projection mathematics needed.
//!
//! The trisection takes each quadrant as the forward arc from one angle to the
//! next, which is only a quadrant when that arc is under 180°. At polar
//! latitudes the ascendant can lie 180° or more forward of the midheaven; the
//! four arcs then each exceed 180° and the cusps would wrap the zodiac three
//! times. Those cases fall back to Equal houses with `polar_fallback = true`,
//! as Placidus and Koch do at polar latitudes.
//!
//! Source: Holden, *Elements of House Division*, pp. 29-30.

use vedaksha_math::angle::normalize_degrees;

use super::{HouseCusps, HouseSystem};

/// Compute Porphyry house cusps by trisecting each quadrant.
pub(super) fn compute(ramc: f64, latitude: f64, obliquity: f64) -> HouseCusps {
    let (asc, mc) = super::compute_asc_mc(ramc, latitude, obliquity);
    let dsc = normalize_degrees(asc + 180.0);
    let ic = normalize_degrees(mc + 180.0);

    // Arc from ASC to IC (going forward through zodiac)
    let arc_asc_ic = normalize_degrees(ic - asc);
    // Arc from IC to DSC
    let arc_ic_dsc = normalize_degrees(dsc - ic);
    // Arc from DSC to MC
    let arc_dsc_mc = normalize_degrees(mc - dsc);
    // Arc from MC to ASC (next)
    let arc_mc_asc = normalize_degrees(asc - mc);

    // The trisection below only makes sense when every arc is a true quadrant,
    // under 180 degrees forward. Because ic and dsc sit 180 degrees from mc and
    // asc, the arcs pair off (asc->ic equals dsc->mc, ic->dsc equals mc->asc)
    // and sum to 180 when sound or to 540 when not, so one arc at or past 180
    // means the quadrants are broken.
    if [arc_asc_ic, arc_ic_dsc, arc_dsc_mc, arc_mc_asc]
        .iter()
        .any(|&arc| arc >= 180.0)
    {
        let mut result = super::equal::compute(ramc, latitude, obliquity);
        result.system = HouseSystem::Porphyry;
        result.polar_fallback = true;
        return result;
    }

    let mut cusps = [0.0_f64; 12];
    cusps[0] = asc; // cusp 1 = ASC
    cusps[3] = ic; // cusp 4 = IC
    cusps[6] = dsc; // cusp 7 = DSC
    cusps[9] = mc; // cusp 10 = MC

    // Trisect quadrant ASC -> IC => cusps 2, 3
    cusps[1] = normalize_degrees(asc + arc_asc_ic / 3.0);
    cusps[2] = normalize_degrees(asc + 2.0 * arc_asc_ic / 3.0);

    // Trisect quadrant IC -> DSC => cusps 5, 6
    cusps[4] = normalize_degrees(ic + arc_ic_dsc / 3.0);
    cusps[5] = normalize_degrees(ic + 2.0 * arc_ic_dsc / 3.0);

    // Trisect quadrant DSC -> MC => cusps 8, 9
    cusps[7] = normalize_degrees(dsc + arc_dsc_mc / 3.0);
    cusps[8] = normalize_degrees(dsc + 2.0 * arc_dsc_mc / 3.0);

    // Trisect quadrant MC -> ASC => cusps 11, 12
    cusps[10] = normalize_degrees(mc + arc_mc_asc / 3.0);
    cusps[11] = normalize_degrees(mc + 2.0 * arc_mc_asc / 3.0);

    HouseCusps {
        cusps,
        asc,
        mc,
        system: HouseSystem::Porphyry,
        polar_fallback: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_placed_correctly() {
        let result = compute(30.0, 45.0, 23.44);
        let dsc = normalize_degrees(result.asc + 180.0);
        let ic = normalize_degrees(result.mc + 180.0);
        assert!((result.cusps[0] - result.asc).abs() < 1e-10);
        assert!((result.cusps[6] - dsc).abs() < 1e-10);
        assert!((result.cusps[9] - result.mc).abs() < 1e-10);
        assert!((result.cusps[3] - ic).abs() < 1e-10);
    }

    #[test]
    fn all_cusps_in_range() {
        let result = compute(120.0, 52.0, 23.44);
        for (i, &c) in result.cusps.iter().enumerate() {
            assert!((0.0..360.0).contains(&c), "cusp {i}: {c}");
        }
    }

    /// Width of house `i`, the forward arc from cusp `i` to cusp `i + 1`.
    fn house_width(cusps: &[f64; 12], i: usize) -> f64 {
        normalize_degrees(cusps[(i + 1) % 12] - cusps[i])
    }

    /// Internal audit finding: at a polar latitude the ascendant can lie more
    /// than 180 degrees forward of the midheaven. Each quadrant arc is then
    /// normalised to the long way round, the trisection yields 90 degree houses,
    /// and the twelve cusps wrap the zodiac three times with `polar_fallback`
    /// still false. RAMC 270 at latitude 80 puts the ASC at 180 and the MC at 270.
    #[test]
    fn polar_arcs_past_180_fall_back_to_equal_houses() {
        let result = compute(270.0, 80.0, 23.44);
        assert!((result.asc - 180.0).abs() < 1e-9, "ASC = {}", result.asc);
        assert!((result.mc - 270.0).abs() < 1e-9, "MC = {}", result.mc);
        assert!(result.polar_fallback, "the fallback must be flagged");
        assert_eq!(result.system, HouseSystem::Porphyry);
        for i in 0..12 {
            let width = house_width(&result.cusps, i);
            assert!(
                (width - 30.0).abs() < 1e-9,
                "house {} is {width} deg wide, equal houses are 30",
                i + 1
            );
        }
        assert!((result.cusps[0] - result.asc).abs() < 1e-9);
    }

    /// The fallback applies when the arcs break the trisection. A polar latitude
    /// with sound arcs keeps Porphyry's own cusps: RAMC 90 at latitude 80 has
    /// ASC 180 and MC 90, so every quadrant is 90 degrees.
    #[test]
    fn polar_latitude_with_sound_arcs_keeps_porphyry() {
        let result = compute(90.0, 80.0, 23.44);
        assert!(!result.polar_fallback);
        assert!((result.asc - 180.0).abs() < 1e-9, "ASC = {}", result.asc);
        assert!((result.mc - 90.0).abs() < 1e-9, "MC = {}", result.mc);
        // The angles are cusps 1 and 10, and each quadrant is trisected: 30
        // degree houses here because the quadrants are all 90.
        assert!((result.cusps[9] - result.mc).abs() < 1e-9);
        for i in 0..12 {
            let width = house_width(&result.cusps, i);
            assert!((width - 30.0).abs() < 1e-9, "house {} is {width}", i + 1);
        }
    }

    /// Whatever the latitude and sidereal time, twelve cusps must run once round
    /// the zodiac in order: no house of 180 degrees or more, widths summing to
    /// 360. Latitudes are swept to the poles themselves.
    #[test]
    fn cusps_run_once_round_the_zodiac_at_every_latitude() {
        let mut fallbacks = 0;
        let mut trisected = 0;
        for lat_step in -18..=18 {
            let lat = f64::from(lat_step) * 5.0;
            for ramc_step in 0..36 {
                let ramc = f64::from(ramc_step) * 10.0;
                let result = compute(ramc, lat, 23.44);
                let widths: Vec<f64> = (0..12).map(|i| house_width(&result.cusps, i)).collect();
                let sum: f64 = widths.iter().sum();
                assert!(
                    (sum - 360.0).abs() < 1e-6,
                    "ramc {ramc}, lat {lat}: widths sum to {sum}: {widths:?}"
                );
                for (i, w) in widths.iter().enumerate() {
                    assert!(
                        *w < 180.0,
                        "ramc {ramc}, lat {lat}: house {} is {w} deg wide: {widths:?}",
                        i + 1
                    );
                }
                if result.polar_fallback {
                    fallbacks += 1;
                } else {
                    trisected += 1;
                }
            }
        }
        // The sweep must be able to tell the two paths apart, or it proves nothing.
        assert!(fallbacks > 0, "no grid point reached the fallback");
        assert!(trisected > 0, "no grid point was trisected");
    }

    #[test]
    fn system_tag() {
        let result = compute(0.0, 0.0, 23.44);
        assert_eq!(result.system, HouseSystem::Porphyry);
    }
}
