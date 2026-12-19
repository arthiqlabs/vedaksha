// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Transit search engine with adaptive step + bisection refinement.
//!
//! Finds all times in a date range when a transiting planet forms a
//! specified aspect to a natal position. Also computes solar and lunar
//! returns.
//!
//! Source: Meeus, "Astronomical Algorithms" 2nd ed., Ch. 3 (bisection method).

use vedaksha_math::angle;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// A transit event — a moment when a transiting planet forms an aspect to a natal point.
#[derive(Debug, Clone)]
pub struct TransitEvent {
    /// The transiting body.
    pub transiting_body: String,
    /// The natal body/point being aspected.
    pub natal_body: String,
    /// Type of aspect.
    pub aspect_type: String,
    /// Exact Julian Day of the aspect.
    pub exact_jd: f64,
    /// Whether the orb is closing at the exact moment.
    ///
    /// Always `true` for an event [`search_transits`] returns. An event is an
    /// exact crossing, and the orb can only reach zero by closing, so no
    /// separating event exists to report. The field is kept so that this type
    /// and the tool output built from it keep their shape. A flag that varies
    /// is the one the `compute_transit` tool gives for an arbitrary moment.
    pub applying: bool,
    /// Orb at the exact moment (should be ~0).
    pub exact_orb: f64,
}

/// Configuration for a transit search.
#[derive(Debug, Clone)]
pub struct TransitSearchConfig {
    /// Natal positions: (body name, longitude in degrees).
    pub natal_positions: Vec<(String, f64)>,
    /// Start of search range (Julian Day).
    pub start_jd: f64,
    /// End of search range (Julian Day).
    pub end_jd: f64,
    /// Which transiting bodies to track: (name, body index for the callback).
    pub transiting_bodies: Vec<(String, usize)>,
    /// Which aspect types to search for: (name, angle in degrees).
    pub aspect_types: Vec<(String, f64)>,
    /// Maximum orb for detection (degrees).
    pub max_orb: f64,
    /// Step size for coarse scan (days).
    pub step_size: f64,
}

// ---------------------------------------------------------------------------
// Core search
// ---------------------------------------------------------------------------

/// Search for transits in a date range.
///
/// Uses adaptive step search: coarse scan at `step_size`-day intervals,
/// then bisection refinement when a sign change is detected in the
/// aspect function.
///
/// # Arguments
/// * `config` — search configuration
/// * `get_longitude` — callback returning ecliptic longitude (degrees)
///   for a body index at a Julian Day, or `None` on failure.
///
/// # Returns
/// Transit events found, sorted by Julian Day.
///
/// For the Moon or the Sun, `vedaksha_vedic::walked::WalkedSky` serves
/// `get_longitude` from an interpolated walk: a year of both against eight natal
/// points and five aspects makes 7 times fewer provider calls (the Moon alone, 10
/// times) and every event lands within the search's own 1e-8 day (0.86 ms)
/// bisection width of the direct one. The planets are not served from a walk.
///
/// The outer loop over `config.transiting_bodies` is independent per body:
/// each body's coarse scan and crossing detection reads nothing but its own
/// index and the shared, read-only `config`/`get_longitude`. With the `std`
/// feature, that independence is split across
/// [`std::thread::available_parallelism`] workers over contiguous ascending
/// chunks of `transiting_bodies` — see `search_transits_in_parallel`. Bodies
/// within one chunk still run in their original left-to-right order, and
/// chunks are joined and concatenated in spawn order, then the whole set is
/// sorted by `exact_jd` exactly as the serial path always has been — so the
/// returned events are bit-identical and in the same order regardless of
/// which path ran, which `threaded_and_serial_scans_agree_bit_for_bit`
/// asserts field by field. Ranges with too few bodies to split, and targets
/// that report no parallelism (wasm32 among them), run serially.
pub fn search_transits(
    config: &TransitSearchConfig,
    get_longitude: &(dyn Fn(usize, f64) -> Option<f64> + Sync),
) -> Vec<TransitEvent> {
    #[cfg(feature = "std")]
    if let Some(events) = search_transits_in_parallel(config, get_longitude) {
        return finish_events(events);
    }

    let events = evaluate_bodies(config, &config.transiting_bodies, get_longitude);
    finish_events(events)
}

/// Sort the whole search's events by exact Julian Day, matching
/// `search_transits`'s long-standing output order.
fn finish_events(mut events: Vec<TransitEvent>) -> Vec<TransitEvent> {
    events.sort_by(|a, b| {
        a.exact_jd
            .partial_cmp(&b.exact_jd)
            .unwrap_or(core::cmp::Ordering::Equal)
    });
    events
}

/// Run the coarse-scan-then-crossing-detection pipeline for each of `bodies`,
/// in order, concatenating their events.
///
/// This is the whole of [`search_transits`]'s per-body work, factored out so
/// a worker thread can run it over a slice of `transiting_bodies`.
fn evaluate_bodies(
    config: &TransitSearchConfig,
    bodies: &[(String, usize)],
    get_longitude: &(dyn Fn(usize, f64) -> Option<f64> + Sync),
) -> Vec<TransitEvent> {
    let mut events = Vec::new();

    for (body_name, body_idx) in bodies {
        // Coarse-scan this body's longitudes once on the shared time grid. The
        // longitude at a given (body, jd) is independent of the natal point and
        // aspect, so caching it removes the `N_natal × N_aspect` redundant
        // re-evaluation that the inner loops would otherwise trigger per step.
        let coarse = coarse_scan(config, *body_idx, get_longitude);

        for (natal_name, natal_lon) in &config.natal_positions {
            for (aspect_name, aspect_angle) in &config.aspect_types {
                // For an aspect at angle A, there are two crossing points
                // on the ecliptic: natal+A and natal+(360-A). Both produce
                // the same angular_separation. Conjunction (0) and
                // opposition (180) have only one distinct crossing each.
                let mut search_angles = vec![*aspect_angle];
                if *aspect_angle > 0.0 && *aspect_angle < 180.0 {
                    search_angles.push(360.0 - *aspect_angle);
                }

                for &search_angle in &search_angles {
                    scan_for_crossings(
                        config,
                        &coarse,
                        *body_idx,
                        body_name,
                        natal_name,
                        *natal_lon,
                        aspect_name,
                        *aspect_angle,
                        search_angle,
                        get_longitude,
                        &mut events,
                    );
                }
            }
        }
    }

    events
}

/// Fewest transiting bodies [`search_transits`] will hand a worker.
///
/// Unlike `vedaksha-vedic::muhurta`'s per-day candidate split, a body's
/// pipeline carries no memo and no cross-chunk state: each body's coarse scan
/// and crossing detection is entirely self-contained, so splitting bodies
/// across workers re-derives nothing and has no cold-start penalty. The only
/// cost of a finer split is thread-spawn overhead against a coarse scan that
/// is at minimum `step_size`-many `get_longitude` calls (366 for a 1-year,
/// 1-day-step search) plus bisection refinement per candidate crossing — work
/// that dominates spawn cost by orders of magnitude even for a single body.
///
/// The threshold is set low — bodies, not grid points, are the parallel
/// unit, and `search_transits`'s callers request few of them. The MCP
/// `search_transits` tool (`call_search_transits` in `vedaksha-mcp`) draws
/// from a fixed 10-body catalog and defaults to all of them when the caller
/// does not filter; a single-digit `MIN_BODIES_PER_WORKER` is what lets that
/// common "search everything" call actually split, rather than leaving the
/// served path serial in the case that matters most.
#[cfg(feature = "std")]
const MIN_BODIES_PER_WORKER: usize = 2;

/// Evaluate `config.transiting_bodies` across worker threads, or `None` when
/// there are too few bodies to be worth splitting or the platform reports no
/// parallelism.
///
/// Chunks are contiguous and ascending over `transiting_bodies`, are joined
/// in the order they were spawned, and are concatenated in that order before
/// the final by-`exact_jd` sort — so the pre-sort sequence is exactly the one
/// [`evaluate_bodies`] would produce serially over the whole slice, and the
/// sort itself is identical either way. Nothing is summed across bodies, so
/// no floating-point accumulation order changes.
#[cfg(feature = "std")]
fn search_transits_in_parallel(
    config: &TransitSearchConfig,
    get_longitude: &(dyn Fn(usize, f64) -> Option<f64> + Sync),
) -> Option<Vec<TransitEvent>> {
    let bodies = &config.transiting_bodies;

    // `available_parallelism` reports `Err` on the single-threaded targets
    // this crate also builds for (wasm32 among them), which lands on the
    // serial path below rather than on a `spawn` that would fail at run time.
    let available = std::thread::available_parallelism().ok()?.get();
    let workers = (bodies.len() / MIN_BODIES_PER_WORKER).min(available);
    if workers < 2 {
        return None;
    }

    let per_worker = bodies.len().div_ceil(workers);
    let mut chunked: Vec<Vec<TransitEvent>> = Vec::with_capacity(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = bodies
            .chunks(per_worker)
            .map(|chunk| scope.spawn(move || evaluate_bodies(config, chunk, get_longitude)))
            .collect();
        for handle in handles {
            chunked.push(
                handle
                    .join()
                    .expect("transit search worker thread panicked"),
            );
        }
    });

    Some(chunked.into_iter().flatten().collect())
}

/// Evaluate one body's longitude on the coarse `step_size` grid once, so the
/// per-(natal, aspect) crossing scans below reuse it instead of recomputing.
///
/// Returns `(jd, longitude)` for the same grid `scan_for_crossings` walks:
/// `start_jd`, then each `(t + step).min(end_jd)` up to and including `end_jd`.
fn coarse_scan(
    config: &TransitSearchConfig,
    body_idx: usize,
    get_longitude: &(dyn Fn(usize, f64) -> Option<f64> + Sync),
) -> Vec<(f64, Option<f64>)> {
    let step = config.step_size;
    let mut grid = Vec::new();
    let mut t = config.start_jd;
    grid.push((t, get_longitude(body_idx, t)));
    while t < config.end_jd {
        let next_t = (t + step).min(config.end_jd);
        grid.push((next_t, get_longitude(body_idx, next_t)));
        t = next_t;
    }
    grid
}

/// Scan a single directed angle for zero-crossings of the aspect function,
/// over the precomputed coarse longitude grid for this body.
#[allow(clippy::too_many_arguments)]
fn scan_for_crossings(
    config: &TransitSearchConfig,
    coarse: &[(f64, Option<f64>)],
    body_idx: usize,
    body_name: &str,
    natal_name: &str,
    natal_lon: f64,
    aspect_name: &str,
    aspect_angle: f64,
    search_angle: f64,
    get_longitude: &(dyn Fn(usize, f64) -> Option<f64> + Sync),
    events: &mut Vec<TransitEvent>,
) {
    // A sample exactly on zero is credited to the window it ENDS (see
    // `crosses_zero`), so the first sample, which ends no window, needs its own
    // check: without it a body exact at `start_jd` is never reported.
    if let Some(&(t0, Some(lon0))) = coarse.first()
        && aspect_function(lon0, natal_lon, search_angle) == 0.0
    {
        let orb = (angle::angular_separation(lon0, natal_lon) - aspect_angle).abs();
        if orb <= config.max_orb {
            events.push(TransitEvent {
                transiting_body: body_name.to_owned(),
                natal_body: natal_name.to_owned(),
                aspect_type: aspect_name.to_owned(),
                exact_jd: t0,
                // Every reported crossing is one the orb closed into (see
                // `orb_closing_into_crossing`); the sample before `start_jd`
                // is outside the window, so this one is stated, not measured.
                applying: true,
                exact_orb: orb,
            });
        }
    }
    for window in coarse.windows(2) {
        let (t, prev_lon) = window[0];
        let (next_t, curr_lon) = window[1];

        if let (Some(prev), Some(curr)) = (prev_lon, curr_lon) {
            let prev_f = aspect_function(prev, natal_lon, search_angle);
            let curr_f = aspect_function(curr, natal_lon, search_angle);

            // A genuine zero crossing, not the +/-180 branch cut of `f`.
            if crosses_zero(prev_f, curr_f)
                && let Some(exact_jd) = bisect_transit(
                    t,
                    next_t,
                    natal_lon,
                    search_angle,
                    body_idx,
                    get_longitude,
                    50,
                )
                && let Some(exact_lon) = get_longitude(body_idx, exact_jd)
            {
                let orb = (angle::angular_separation(exact_lon, natal_lon) - aspect_angle).abs();
                if orb <= config.max_orb {
                    events.push(TransitEvent {
                        transiting_body: body_name.to_owned(),
                        natal_body: natal_name.to_owned(),
                        aspect_type: aspect_name.to_owned(),
                        exact_jd,
                        applying: orb_closing_into_crossing(prev_f, curr_f),
                        exact_orb: orb,
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Solar / Lunar returns
// ---------------------------------------------------------------------------

/// Find the exact moment of a solar return (Sun returns to natal longitude).
///
/// # Arguments
/// * `natal_sun_longitude` — natal Sun longitude in degrees
/// * `search_start_jd` — approximate date (near birthday)
/// * `get_sun_longitude` — callback returning Sun longitude at a JD
///
/// Searches +/- 1 day from `search_start_jd` using bisection.
pub fn solar_return(
    natal_sun_longitude: f64,
    search_start_jd: f64,
    get_sun_longitude: &(dyn Fn(f64) -> Option<f64> + Sync),
) -> Option<f64> {
    // Sun moves ~1 deg/day — search a 2-day window.
    find_return(
        natal_sun_longitude,
        search_start_jd - 1.0,
        search_start_jd + 1.0,
        get_sun_longitude,
        60,
    )
}

/// Find the exact moment of a lunar return (Moon returns to natal longitude).
///
/// # Arguments
/// * `natal_moon_longitude` — natal Moon longitude in degrees
/// * `search_start_jd` — approximate date
/// * `get_moon_longitude` — callback returning Moon longitude at a JD
///
/// Searches forward in 1-day steps for up to 30 days.
pub fn lunar_return(
    natal_moon_longitude: f64,
    search_start_jd: f64,
    get_moon_longitude: &(dyn Fn(f64) -> Option<f64> + Sync),
) -> Option<f64> {
    // Moon moves ~13 deg/day, full cycle ~27.3 days.
    let mut t = search_start_jd;
    for _ in 0..30 {
        let lon = get_moon_longitude(t)?;
        let next_lon = get_moon_longitude(t + 1.0)?;
        if longitude_crosses(lon, next_lon, natal_moon_longitude) {
            return find_return(natal_moon_longitude, t, t + 1.0, get_moon_longitude, 60);
        }
        t += 1.0;
    }
    None
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Signed aspect function using directed difference.
///
/// Computes `normalize_degrees(transit_lon - natal_lon) - target_angle`,
/// wrapped to `(-180, 180]`. A zero-crossing indicates the transit body
/// is at exactly the target angular distance from the natal point.
fn aspect_function(transit_lon: f64, natal_lon: f64, target_angle: f64) -> f64 {
    let diff = angle::normalize_degrees(transit_lon - natal_lon) - target_angle;
    angle::normalize_degrees_signed(diff)
}

/// Whether the signed aspect function `f` runs through zero between two
/// consecutive samples, `prev_f` then `curr_f`.
///
/// `f` is an offset wrapped to `[-180, 180)`, so it changes sign in two ways: it
/// passes through zero when the body reaches the target, and it jumps by almost
/// 360 across the wrap where the body passes the ANTIPODE of the target. Only the
/// first is a crossing. A body moves well under half a circle between samples,
/// so a real crossing changes `f` by under 180 and a branch-cut jump by over 180.
/// The test uses only that difference, so it holds however far from the target
/// the window opens, which a proximity bound on `prev_f` cannot do for a fast
/// body.
///
/// A sample that lands exactly on zero counts as the crossing of the window it
/// ends, and not of the window it opens, so consecutive windows do not both
/// report it.
fn crosses_zero(prev_f: f64, curr_f: f64) -> bool {
    let sign_change = (prev_f * curr_f < 0.0) || (prev_f != 0.0 && curr_f == 0.0);
    sign_change && (curr_f - prev_f).abs() < 180.0
}

/// Whether the orb `|f|` is closing at the instant of a crossing found between
/// the samples `prev_f` and `curr_f`, from the direction of motion there.
///
/// Through the crossing `f` keeps the sign of `prev_f` until it reaches zero and
/// moves at the sign of `curr_f - prev_f` (the two differ by under 180, see
/// [`crosses_zero`], so the difference is the true motion), so `|f|` changes just
/// before the crossing at the sign of `prev_f * (curr_f - prev_f)`. It depends on
/// the direction of motion and on which side the body arrives from, never on
/// where the crossing falls between the samples, which the endpoint comparison
/// this replaces recorded instead.
///
/// For a window holding a crossing the orb is always closing into it: `f` must
/// move toward zero to reach it. The value is still computed, not assumed, so a
/// detector that admits other candidates reads it correctly.
fn orb_closing_into_crossing(prev_f: f64, curr_f: f64) -> bool {
    prev_f * (curr_f - prev_f) < 0.0
}

/// Bisection to find exact transit moment.
fn bisect_transit(
    mut t_low: f64,
    mut t_high: f64,
    natal_lon: f64,
    target_angle: f64,
    body_idx: usize,
    get_longitude: &(dyn Fn(usize, f64) -> Option<f64> + Sync),
    max_iter: u32,
) -> Option<f64> {
    let threshold = 1e-8; // ~0.86 microseconds

    // Memoize the low-endpoint longitude: it only changes when `t_low` advances
    // to the previous midpoint, in which case its longitude is `lon_mid`. This
    // halves the bisection's ephemeris calls (one per iteration, not two).
    let mut lon_low: Option<f64> = None;

    for _ in 0..max_iter {
        let t_mid = f64::midpoint(t_low, t_high);
        if (t_high - t_low) < threshold {
            return Some(t_mid);
        }

        let low = if let Some(l) = lon_low {
            l
        } else {
            let l = get_longitude(body_idx, t_low)?;
            lon_low = Some(l);
            l
        };
        let lon_mid = get_longitude(body_idx, t_mid)?;

        let f_low = aspect_function(low, natal_lon, target_angle);
        let f_mid = aspect_function(lon_mid, natal_lon, target_angle);

        // The body stands exactly on the aspect at the midpoint. The product
        // test below would read that as "no sign change in the lower half" and
        // move the bracket to the half that holds no crossing at all.
        if f_mid == 0.0 {
            return Some(t_mid);
        }

        if f_low * f_mid < 0.0 {
            t_high = t_mid;
        } else {
            t_low = t_mid;
            lon_low = Some(lon_mid);
        }
    }

    Some(f64::midpoint(t_low, t_high))
}

/// Check whether the target longitude is crossed between two consecutive
/// longitude samples (accounting for the 360-to-0 wraparound).
///
/// Only the target itself counts. The point opposite it, where the offset to the
/// target wraps through 180, is not a crossing; see [`crosses_zero`]. A sample
/// standing exactly on the target at either end counts, since a caller that opens
/// a window on a return wants that instant.
fn longitude_crosses(lon1: f64, lon2: f64, target: f64) -> bool {
    let f1 = aspect_function(lon1, target, 0.0);
    let f2 = aspect_function(lon2, target, 0.0);
    f1 == 0.0 || crosses_zero(f1, f2)
}

/// Bisection to find the exact moment a body reaches a target longitude inside
/// `[t_start, t_end]`, or `None` if the body does not reach it there (or the
/// callback fails).
///
/// The window must hold a crossing at its ends before any bisecting starts;
/// without that check the bisection collapses onto one end of the window and
/// reports it as if it were the moment, which for `solar_return` meant a search
/// start a few days off came back as a plausible but wrong return. The window
/// must be short enough that the body covers under half a circle in it.
fn find_return(
    target_lon: f64,
    t_start: f64,
    t_end: f64,
    get_longitude: &(dyn Fn(f64) -> Option<f64> + Sync),
    max_iter: u32,
) -> Option<f64> {
    let offset = |t: f64| get_longitude(t).map(|lon| aspect_function(lon, target_lon, 0.0));

    let f_start = offset(t_start)?;
    if f_start == 0.0 {
        return Some(t_start);
    }
    let f_end = offset(t_end)?;
    if !crosses_zero(f_start, f_end) {
        return None;
    }

    let mut low = t_start;
    let mut high = t_end;
    let threshold = 1e-10; // sub-millisecond

    for _ in 0..max_iter {
        let mid = f64::midpoint(low, high);
        if (high - low) < threshold {
            return Some(mid);
        }

        let f_low = offset(low)?;
        let f_mid = offset(mid)?;

        if crosses_zero(f_low, f_mid) {
            high = mid;
        } else {
            low = mid;
        }
    }

    Some(f64::midpoint(low, high))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_JD: f64 = 2_451_545.0; // J2000.0

    /// Synthetic linear motion: body 0 at 1 deg/day, body 1 at 13 deg/day.
    fn linear_longitude(body_idx: usize, jd: f64) -> Option<f64> {
        let speed = match body_idx {
            0 => 1.0,
            1 => 13.0,
            _ => 0.5,
        };
        Some(angle::normalize_degrees(speed * (jd - BASE_JD)))
    }

    fn sun_longitude(jd: f64) -> Option<f64> {
        Some(angle::normalize_degrees(1.0 * (jd - BASE_JD)))
    }

    fn moon_longitude(jd: f64) -> Option<f64> {
        Some(angle::normalize_degrees(13.0 * (jd - BASE_JD)))
    }

    // -- Transit search tests -----------------------------------------------

    #[test]
    fn find_conjunction_with_natal_point() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalSun".into(), 30.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 60.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(!events.is_empty(), "Should find at least one conjunction");
        let first = &events[0];
        assert!(
            (first.exact_jd - (BASE_JD + 30.0)).abs() < 0.5,
            "Expected near day 30, got {}",
            first.exact_jd
        );
    }

    #[test]
    fn a_crossing_exactly_at_start_jd_is_reported_once() {
        // Internal audit finding: an exact sample is credited to the window it
        // ends, and the first sample ends none, so a body exact at `start_jd`
        // was dropped. The Sun at 1 deg/day is at 0 deg at BASE_JD, exact on a
        // natal point at 0 deg.
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 10.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert_eq!(events.len(), 1, "expected one event, got {events:?}");
        assert!((events[0].exact_jd - BASE_JD).abs() < 1e-9, "{events:?}");
    }

    #[test]
    fn find_opposition() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 200.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Opposition".into(), 180.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(!events.is_empty(), "Should find opposition");
        let first = &events[0];
        assert!(
            (first.exact_jd - (BASE_JD + 180.0)).abs() < 0.5,
            "Expected near day 180, got {}",
            first.exact_jd
        );
    }

    #[test]
    fn find_trine() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 150.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Trine".into(), 120.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(!events.is_empty(), "Should find trine");
        let first = &events[0];
        assert!(
            (first.exact_jd - (BASE_JD + 120.0)).abs() < 0.5,
            "Expected near day 120, got {}",
            first.exact_jd
        );
    }

    #[test]
    fn find_square() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 120.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Square".into(), 90.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(!events.is_empty(), "Should find square");
        let first = &events[0];
        assert!(
            (first.exact_jd - (BASE_JD + 90.0)).abs() < 0.5,
            "Expected near day 90, got {}",
            first.exact_jd
        );
    }

    #[test]
    fn find_sextile() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 80.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Sextile".into(), 60.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(!events.is_empty(), "Should find sextile");
        let first = &events[0];
        assert!(
            (first.exact_jd - (BASE_JD + 60.0)).abs() < 0.5,
            "Expected near day 60, got {}",
            first.exact_jd
        );
    }

    #[test]
    fn no_events_outside_range() {
        // Natal at 90 deg, search only first 10 days — Sun won't reach 90 yet.
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 90.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 10.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(events.is_empty(), "Should find no events in short range");
    }

    #[test]
    fn events_sorted_by_jd() {
        // Multiple aspects should come back sorted.
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 200.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![
                ("Sextile".into(), 60.0),
                ("Square".into(), 90.0),
                ("Trine".into(), 120.0),
                ("Opposition".into(), 180.0),
            ],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(events.len() >= 4, "Should find multiple aspects");
        for w in events.windows(2) {
            assert!(
                w[0].exact_jd <= w[1].exact_jd,
                "Events not sorted: {} > {}",
                w[0].exact_jd,
                w[1].exact_jd
            );
        }
    }

    #[test]
    fn orb_at_exact_moment_is_small() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 30.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 60.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert!(!events.is_empty());
        assert!(
            events[0].exact_orb < 0.001,
            "Orb should be near zero, got {}",
            events[0].exact_orb
        );
    }

    #[test]
    fn multiple_bodies_and_natal_points() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalSun".into(), 30.0), ("NatalMoon".into(), 60.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 60.0,
            transiting_bodies: vec![("Sun".into(), 0), ("Moon".into(), 1)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        // At least Sun-NatalSun conjunction (day 30) should exist.
        assert!(!events.is_empty(), "Should find events for multiple bodies");
    }

    /// Splitting the per-body scan across workers must not change one bit of
    /// the answer, nor the order events come back in.
    ///
    /// Eight synthetic bodies is `2 * MIN_BODIES_PER_WORKER` — enough that,
    /// on any host reporting 2-way parallelism, `search_transits_in_parallel`
    /// actually splits rather than falling back to `None`.
    /// `search_transits_in_parallel` is called directly as well, so the
    /// threaded values are compared even if `search_transits`'s own dispatch
    /// were to change.
    ///
    /// The floats are compared as raw bit patterns, not with a tolerance: the
    /// claim is that chunking reproduces the identical sequence, and a
    /// tolerance would not test that claim.
    ///
    /// `std`-gated because it names `search_transits_in_parallel` and
    /// `MIN_BODIES_PER_WORKER` directly, both `#[cfg(feature = "std")]` --
    /// without this gate, `cargo test --no-default-features` fails to
    /// compile. Not caught by CI today (the no-default-features check runs
    /// `cargo check --workspace`, not `--all-targets`, so test code is never
    /// compiled under that feature set) but a real break all the same.
    #[cfg(feature = "std")]
    #[test]
    fn threaded_and_serial_scans_agree_bit_for_bit() {
        let bodies: Vec<(String, usize)> = (0..8).map(|i| (format!("Body{i}"), i)).collect();
        assert!(
            bodies.len() >= 2 * MIN_BODIES_PER_WORKER,
            "the body count must be enough for the scan to split at all: {}",
            bodies.len()
        );

        // Distinct rates per body index so the scan walks full cycles for
        // every body and hits many crossings, rather than degenerating to a
        // handful of trivial cases.
        let get_lon = |body_idx: usize, jd: f64| -> Option<f64> {
            let speed = 0.7 + (body_idx as f64) * 1.3;
            Some(angle::normalize_degrees(speed * (jd - BASE_JD)))
        };

        let config = TransitSearchConfig {
            natal_positions: vec![("N1".into(), 10.0), ("N2".into(), 200.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 365.0,
            transiting_bodies: bodies,
            aspect_types: vec![
                ("Conjunction".into(), 0.0),
                ("Square".into(), 90.0),
                ("Trine".into(), 120.0),
            ],
            max_orb: 1.0,
            step_size: 1.0,
        };

        let serial = finish_events(evaluate_bodies(
            &config,
            &config.transiting_bodies,
            &get_lon,
        ));
        assert!(!serial.is_empty(), "should detect crossings");

        // Every path that can produce this answer, checked against the
        // serial walk. `search_transits_in_parallel` is `None` only on a host
        // that reports no parallelism, where there is no threaded path to
        // check -- but on any host reporting 2-way parallelism or more (with
        // 8 bodies and MIN_BODIES_PER_WORKER = 2, that means `workers >= 2`),
        // it must actually return `Some`, or this test would silently
        // degrade into comparing the serial path against itself.
        let parallel_result = search_transits_in_parallel(&config, &get_lon);
        if let Ok(available) = std::thread::available_parallelism() {
            assert!(
                available.get() < 2 || parallel_result.is_some(),
                "host reports {available} threads but search_transits_in_parallel \
                 returned None -- this would make the comparison below vacuous"
            );
        }

        let mut under_test = vec![search_transits(&config, &get_lon)];
        if let Some(parallel) = parallel_result {
            under_test.push(finish_events(parallel));
        }

        for got in &under_test {
            assert_eq!(
                got.len(),
                serial.len(),
                "the threaded scan must report the same number of events"
            );
            for (i, (t, s)) in got.iter().zip(&serial).enumerate() {
                assert_eq!(
                    t.exact_jd.to_bits(),
                    s.exact_jd.to_bits(),
                    "event {i}: exact_jd differs bitwise"
                );
                assert_eq!(
                    t.exact_orb.to_bits(),
                    s.exact_orb.to_bits(),
                    "event {i}: exact_orb differs bitwise"
                );
                assert_eq!(t.applying, s.applying, "event {i}: applying differs");
                assert_eq!(
                    t.transiting_body, s.transiting_body,
                    "event {i}: transiting_body differs"
                );
                assert_eq!(t.natal_body, s.natal_body, "event {i}: natal_body differs");
                assert_eq!(
                    t.aspect_type, s.aspect_type,
                    "event {i}: aspect_type differs"
                );
            }
        }
    }

    /// Times in `[0, window]` days after `BASE_JD` at which a body of constant
    /// `speed` (deg/day, either sign) stands at ecliptic longitude `target`.
    fn crossing_times(speed: f64, target: f64, window: f64) -> Vec<f64> {
        let mut times: Vec<f64> = (-100..=100)
            .map(|lap| BASE_JD + (target + 360.0 * f64::from(lap)) / speed)
            .filter(|t| (BASE_JD..=BASE_JD + window).contains(t))
            .collect();
        times.sort_by(f64::total_cmp);
        times
    }

    /// Internal audit finding: the proximity guard `prev_f.abs() < max_orb + 5`
    /// meant to reject the +/-180 branch cut also rejected every genuine crossing
    /// whose window opened more than `max_orb + 5` degrees short of it, which for
    /// the Moon (13 deg/day against a 1 deg orb) is most of a day's worth.
    ///
    /// The expectation is every crossing of every target longitude, derived from
    /// the body's constant speed alone, so a missed event and a spurious one both
    /// fail it. Speeds cover the Sun and the Moon, direct and retrograde.
    #[test]
    fn every_crossing_is_found_at_any_speed_and_phase() {
        let natal = 41.7;
        let aspects: [(&str, f64); 5] = [
            ("Conjunction", 0.0),
            ("Sextile", 60.0),
            ("Square", 90.0),
            ("Trine", 120.0),
            ("Opposition", 180.0),
        ];
        for speed in [1.0, 13.0, -1.0, -13.0] {
            let get_lon =
                move |_: usize, jd: f64| Some(angle::normalize_degrees(speed * (jd - BASE_JD)));
            let config = TransitSearchConfig {
                natal_positions: vec![("Natal".into(), natal)],
                start_jd: BASE_JD,
                end_jd: BASE_JD + 60.0,
                transiting_bodies: vec![("Body".into(), 0)],
                aspect_types: aspects.iter().map(|(n, a)| ((*n).to_owned(), *a)).collect(),
                max_orb: 1.0,
                step_size: 1.0,
            };
            let events = search_transits(&config, &get_lon);

            for (name, angle_deg) in aspects {
                // An aspect at A is exact where the body stands at natal + A and,
                // unless A is 0 or 180, at natal - A as well.
                let mut targets = vec![angle::normalize_degrees(natal + angle_deg)];
                if angle_deg > 0.0 && angle_deg < 180.0 {
                    targets.push(angle::normalize_degrees(natal - angle_deg));
                }
                let mut want: Vec<f64> = targets
                    .iter()
                    .flat_map(|t| crossing_times(speed, *t, 60.0))
                    .collect();
                want.sort_by(f64::total_cmp);

                let mut got: Vec<f64> = events
                    .iter()
                    .filter(|e| e.aspect_type == name)
                    .map(|e| e.exact_jd)
                    .collect();
                got.sort_by(f64::total_cmp);

                assert_eq!(
                    got.len(),
                    want.len(),
                    "speed {speed}, {name}: found {got:?}, expected {want:?}"
                );
                for (g, w) in got.iter().zip(&want) {
                    assert!(
                        (g - w).abs() < 1e-6,
                        "speed {speed}, {name}: event at {g}, expected {w}"
                    );
                }
            }
        }
    }

    /// The Moon, late in a 1-day window: this is the internal audit's case. At
    /// 13 deg/day a crossing at phase 0.9 leaves the window's opening sample
    /// 11.7 degrees short, which the old guard (6 degrees at max_orb 1) refused.
    #[test]
    fn a_moon_crossing_late_in_a_one_day_window_is_found() {
        let crossing_day = 30.9;
        let natal = angle::normalize_degrees(13.0 * crossing_day);
        let config = TransitSearchConfig {
            natal_positions: vec![("Natal".into(), natal)],
            start_jd: BASE_JD + 30.0,
            end_jd: BASE_JD + 31.0,
            transiting_bodies: vec![("Moon".into(), 1)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        assert_eq!(events.len(), 1, "expected the one conjunction: {events:?}");
        assert!(
            (events[0].exact_jd - (BASE_JD + crossing_day)).abs() < 1e-6,
            "exact_jd {} vs {}",
            events[0].exact_jd,
            BASE_JD + crossing_day
        );
    }

    /// For the square the antipode of one crossing is the other crossing: the
    /// +/-180 branch cut of the search at natal + 90 sits at natal + 270, which
    /// is itself a genuine square. Without a real branch-cut rejection each
    /// square would be reported twice.
    #[test]
    fn a_square_is_reported_once_per_crossing() {
        let config = TransitSearchConfig {
            natal_positions: vec![("Natal".into(), 0.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 360.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Square".into(), 90.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &linear_longitude);
        let times: Vec<f64> = events.iter().map(|e| e.exact_jd - BASE_JD).collect();
        assert_eq!(
            times.len(),
            2,
            "one square at day 90 and one at 270: {times:?}"
        );
        assert!((times[0] - 90.0).abs() < 1e-6, "{times:?}");
        assert!((times[1] - 270.0).abs() < 1e-6, "{times:?}");
    }

    /// Internal audit finding: `applying` was `curr_f.abs() < prev_f.abs()` on the
    /// window's two grid samples. For a window holding the crossing that records
    /// only whether the crossing is in the window's second half, so the same
    /// physical event read `true` or `false` by grid phase.
    ///
    /// The flag is the state at the exact moment: the orb is closing into it, so
    /// every crossing reads `applying`, whichever way the body moves and wherever
    /// in the window it lands. The old code read `false` for the early phases of
    /// a direct body and the late phases of a retrograde one.
    #[test]
    fn applying_does_not_depend_on_where_the_crossing_falls_in_the_window() {
        for speed in [1.0, 13.0, -1.0, -13.0] {
            for phase in [0.1, 0.3, 0.7, 0.9] {
                let crossing_day = 30.0 + phase;
                let natal = angle::normalize_degrees(speed * crossing_day);
                let get_lon =
                    move |_: usize, jd: f64| Some(angle::normalize_degrees(speed * (jd - BASE_JD)));
                let config = TransitSearchConfig {
                    natal_positions: vec![("Natal".into(), natal)],
                    start_jd: BASE_JD + 30.0,
                    end_jd: BASE_JD + 31.0,
                    transiting_bodies: vec![("Body".into(), 0)],
                    aspect_types: vec![("Conjunction".into(), 0.0)],
                    max_orb: 1.0,
                    step_size: 1.0,
                };
                let events = search_transits(&config, &get_lon);
                assert_eq!(
                    events.len(),
                    1,
                    "speed {speed}, phase {phase}: expected one event, got {events:?}"
                );
                assert!(
                    events[0].applying,
                    "speed {speed}, phase {phase}: the orb closes into the exact moment, \
                     so the flag must read applying"
                );
            }
        }
    }

    /// Internal audit finding: when the longitude at a bisection midpoint put
    /// the aspect function at exactly zero, `f_low * f_mid < 0.0` was false, so
    /// the bracket moved to `[t_mid, t_high]`, which holds no sign change, and the
    /// search ran on to the upper end of the window instead of returning the
    /// midpoint.
    ///
    /// A Sun at 1 deg/day against a natal point at 30.5 over the window
    /// `[30, 31]` is exactly zero at the first midpoint. The 30.25 and 30.75
    /// natal points reach the exact zero at the second.
    #[test]
    fn bisection_returns_a_midpoint_that_is_exactly_the_aspect() {
        for (speed, natal_day) in [
            (1.0, 30.5),
            (1.0, 30.25),
            (1.0, 30.75),
            (-1.0, 30.5),
            (-1.0, 30.25),
            (-1.0, 30.75),
        ] {
            let natal = angle::normalize_degrees(speed * natal_day);
            let get_lon =
                move |_: usize, jd: f64| Some(angle::normalize_degrees(speed * (jd - BASE_JD)));
            let exact = bisect_transit(BASE_JD + 30.0, BASE_JD + 31.0, natal, 0.0, 0, &get_lon, 50)
                .expect("the callback never fails");
            assert!(
                (exact - (BASE_JD + natal_day)).abs() < 1e-8,
                "speed {speed}, natal at day {natal_day}: bisection returned day {}",
                exact - BASE_JD
            );

            // The whole search lands on the same day.
            let config = TransitSearchConfig {
                natal_positions: vec![("Natal".into(), natal)],
                start_jd: BASE_JD + 30.0,
                end_jd: BASE_JD + 31.0,
                transiting_bodies: vec![("Sun".into(), 0)],
                aspect_types: vec![("Conjunction".into(), 0.0)],
                max_orb: 1.0,
                step_size: 1.0,
            };
            let events = search_transits(&config, &get_lon);
            assert_eq!(
                events.len(),
                1,
                "speed {speed}, day {natal_day}: {events:?}"
            );
            assert!(
                (events[0].exact_jd - (BASE_JD + natal_day)).abs() < 1e-8,
                "speed {speed}, natal at day {natal_day}: the event is on day {}",
                events[0].exact_jd - BASE_JD
            );
        }
    }

    #[test]
    fn callback_returning_none_is_handled() {
        let config = TransitSearchConfig {
            natal_positions: vec![("NatalPoint".into(), 30.0)],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 60.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![("Conjunction".into(), 0.0)],
            max_orb: 1.0,
            step_size: 1.0,
        };
        let events = search_transits(&config, &|_, _| None);
        assert!(events.is_empty(), "Should handle None gracefully");
    }

    // -- Solar / Lunar return tests -----------------------------------------

    #[test]
    fn solar_return_linear() {
        let natal_lon = 280.0;
        // Sun at 1 deg/day reaches 280 at day 280. Search near there.
        let start_jd = BASE_JD + 280.0;
        let result = solar_return(natal_lon, start_jd, &sun_longitude);
        assert!(result.is_some(), "Should find solar return");
        let return_jd = result.unwrap();
        assert!(
            (return_jd - (BASE_JD + 280.0)).abs() < 0.01,
            "Expected near day 280, got offset {}",
            return_jd - BASE_JD
        );
    }

    #[test]
    fn lunar_return_within_cycle() {
        let natal_lon = 90.0;
        // Moon at 13 deg/day reaches 90 at day ~6.92.
        let result = lunar_return(natal_lon, BASE_JD, &moon_longitude);
        assert!(result.is_some(), "Should find lunar return");
        let return_jd = result.unwrap();
        let expected = BASE_JD + 90.0 / 13.0;
        assert!(
            (return_jd - expected).abs() < 0.1,
            "Expected near day {:.2}, got offset {:.2}",
            90.0 / 13.0,
            return_jd - BASE_JD
        );
    }

    /// Internal audit finding: `longitude_crosses` flagged a sign flip of
    /// `target - lon` across 180 as well as across 0/360, so the body passing the
    /// ANTIPODE of the target counted as a return.
    #[test]
    fn a_lunar_return_is_the_natal_longitude_not_its_opposite() {
        // The Moon at 100 deg, 13.2 deg/day, natal Moon at 90 deg. It passes 270
        // (opposite the natal Moon) after (270 - 100) / 13.2 = 12.88 days, and
        // reaches 90 again after (360 + 90 - 100) / 13.2 = 26.52 days.
        let start = BASE_JD;
        let moon = move |t: f64| Some(angle::normalize_degrees(100.0 + 13.2 * (t - start)));
        let got = lunar_return(90.0, start, &moon).expect("the Moon returns within 30 days");
        let want = start + 350.0 / 13.2;
        assert!(
            (got - want).abs() < 1e-6,
            "lunar return at day {:.4}, expected day {:.4} (the opposition is day {:.4})",
            got - start,
            want - start,
            170.0 / 13.2
        );
        let landed = moon(got).unwrap();
        assert!(
            (landed - 90.0).abs() < 1e-6,
            "Moon is at {landed} at the return"
        );
    }

    #[test]
    fn longitude_crosses_the_target_and_not_its_antipode() {
        // Direct motion through the target, and the wrap through 0/360.
        assert!(longitude_crosses(80.0, 100.0, 90.0));
        assert!(longitude_crosses(350.0, 10.0, 0.0));
        // Retrograde motion through the target.
        assert!(longitude_crosses(100.0, 80.0, 90.0));
        assert!(longitude_crosses(10.0, 350.0, 0.0));
        // Arriving on, and leaving from, the target exactly.
        assert!(longitude_crosses(80.0, 90.0, 90.0));
        assert!(longitude_crosses(90.0, 100.0, 90.0));
        // The antipode of a target at 90 is 270, in either direction.
        assert!(!longitude_crosses(263.0, 276.0, 90.0));
        assert!(!longitude_crosses(276.0, 263.0, 90.0));
        // And of a target at 0 it is 180.
        assert!(!longitude_crosses(170.0, 190.0, 0.0));
        // Nowhere near either.
        assert!(!longitude_crosses(10.0, 20.0, 90.0));
    }

    /// Internal audit finding: `find_return` never checked that the window held
    /// the target, so with no sign change the bisection collapsed onto one end
    /// of the window and `Some(end)` came back as a solar return.
    #[test]
    fn a_solar_return_whose_search_start_is_several_days_off_is_none() {
        let natal_lon = 280.0; // the Sun reaches it at day 280
        for days_off in [3.0, 5.0, -3.0, -5.0, 2.5, -2.5] {
            let start_jd = BASE_JD + 280.0 + days_off;
            assert_eq!(
                solar_return(natal_lon, start_jd, &sun_longitude),
                None,
                "search start {days_off} days off, the +/-1 day window holds no return"
            );
        }
    }

    #[test]
    fn a_solar_return_inside_the_window_is_still_found_and_exact() {
        let natal_lon = 280.0;
        for days_off in [-0.9, -0.5, -0.1, 0.1, 0.5, 0.9] {
            let start_jd = BASE_JD + 280.0 + days_off;
            let got = solar_return(natal_lon, start_jd, &sun_longitude)
                .unwrap_or_else(|| panic!("{days_off} days off: no return found"));
            assert!(
                (got - (BASE_JD + 280.0)).abs() < 1e-8,
                "{days_off} days off: return at {} instead of {}",
                got - BASE_JD,
                280.0
            );
        }
    }

    /// A body standing exactly on the target at the window's opening sample.
    #[test]
    fn a_return_at_the_window_start_is_that_instant() {
        let got = solar_return(280.0, BASE_JD + 281.0, &sun_longitude);
        assert_eq!(got, Some(BASE_JD + 280.0), "window opens on the return");
    }

    #[test]
    fn lunar_return_none_callback() {
        let result = lunar_return(90.0, BASE_JD, &|_| None);
        assert!(result.is_none(), "Should return None on callback failure");
    }

    #[test]
    fn longitude_crosses_basic() {
        assert!(longitude_crosses(350.0, 10.0, 0.0));
        assert!(!longitude_crosses(10.0, 20.0, 0.0));
    }

    #[test]
    fn coarse_scan_cached_across_natal_and_aspect() {
        // `AtomicUsize` rather than `Cell`: `search_transits` now takes its
        // callback as `+ Sync`, and a `&Cell` is not shareable across threads,
        // so a counting closure that captures one is not a legal argument. The
        // total is read only after the call returns, so `Relaxed` is the
        // correct ordering — same conversion, and same reasoning, as the
        // `search_muhurta` memoisation test in `vedaksha-vedic`.
        use core::sync::atomic::{AtomicUsize, Ordering};

        let calls = AtomicUsize::new(0);
        let get_lon = |_idx: usize, jd: f64| -> Option<f64> {
            calls.fetch_add(1, Ordering::Relaxed);
            Some((jd - BASE_JD).rem_euclid(360.0)) // 1°/day linear sweep
        };

        let config = TransitSearchConfig {
            natal_positions: vec![
                ("N1".into(), 10.0),
                ("N2".into(), 40.0),
                ("N3".into(), 70.0),
                ("N4".into(), 130.0),
                ("N5".into(), 200.0),
            ],
            start_jd: BASE_JD,
            end_jd: BASE_JD + 365.0,
            transiting_bodies: vec![("Sun".into(), 0)],
            aspect_types: vec![
                ("Conjunction".into(), 0.0),
                ("Sextile".into(), 60.0),
                ("Square".into(), 90.0),
                ("Trine".into(), 120.0),
            ],
            max_orb: 1.0,
            step_size: 1.0,
        };

        let events = search_transits(&config, &get_lon);
        assert!(!events.is_empty(), "should detect crossings");

        // The 366-point coarse grid is evaluated once for the body, not once
        // per (natal × aspect × directed-angle). Uncached that would be
        // ~366 × 5 × 4 × 1.5 ≈ 11k longitude calls; cached it is the grid plus
        // bisection refinement on the detected crossings.
        let total = calls.load(Ordering::Relaxed);
        assert!(
            total < 3000,
            "search_transits made {total} longitude calls; coarse scan should be \
             cached across natal/aspect (uncached ≈ 11000)"
        );
    }
}
