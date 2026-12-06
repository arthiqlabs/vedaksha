// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! # vedaksha-wasm
//!
//! WASM bindings for Vedaksha, enabling browser-based astronomical
//! and astrological computation.

use wasm_bindgen::prelude::*;

mod dasha;

/// Compute a Vedic dasha (planetary period) tree, any of the eight systems.
///
/// # Arguments
/// * `input_json` — JSON object with the arguments of the MCP `compute_dasha`
///   tool, key for key: `birth_jd` (required; **UT1**, not TT or TDB — dasha
///   computation is ephemeris-free, so the epoch is carried through rather than
///   converted and every returned `start_jd`/`end_jd` is on this same UT1
///   scale), `system` (`Vimshottari` by default, `Ashtottari`, `Yogini`,
///   `Chara`, `Narayana`, `Sthira`, `NiryanaShoola`, `Maheshwara`), and, by
///   system, `moon_longitude` (Vimshottari, Ashtottari, Yogini), `lagna_sign`
///   with `graha_signs` (Chara, Narayana), `lagna_sign` with `graha_longitudes`
///   (Sthira, NiryanaShoola, Maheshwara), `levels` (1 to 5, default 3),
///   `rounds` or `until` (Yogini), `antardashas` (Chara) and `karaka_scheme`
///   (Sthira, Maheshwara).
///
/// # Returns
/// JSON string with the dasha tree, the payload of the MCP tool for the same
/// arguments: its envelope depends on `system`.
///
/// # Errors
/// Errors, in the words of the MCP tool, if `input_json` is malformed, if a
/// field is missing, out of range or does not apply to the system (including
/// `levels` outside 1 to 5, which is no longer clamped), or if a Yogini request
/// would carry more than 50,000 periods.
#[wasm_bindgen]
pub fn compute_dasha(input_json: &str) -> Result<String, JsError> {
    dasha::compute_dasha_inner(input_json).map_err(|e| JsError::new(&e))
}

/// Get the nakshatra and pada for a sidereal longitude.
///
/// # Arguments
/// * `sidereal_longitude` — Sidereal longitude in degrees [0, 360)
///
/// # Returns
/// JSON string with nakshatra name, index, pada, dasha lord.
///
/// # Errors
/// Errors if the result cannot be serialised to JSON.
#[wasm_bindgen]
pub fn get_nakshatra(sidereal_longitude: f64) -> Result<String, JsError> {
    let nak = vedaksha_vedic::nakshatra::Nakshatra::from_longitude(sidereal_longitude);
    let pada = vedaksha_vedic::nakshatra::Nakshatra::pada_from_longitude(sidereal_longitude);
    let lord = nak.dasha_lord();

    let result = serde_json::json!({
        "nakshatra": nak.name(),
        "index": nak.index(),
        "pada": pada,
        "dasha_lord": format!("{lord:?}"),
        "start_longitude": nak.start_longitude(),
        "end_longitude": nak.end_longitude(),
    });

    serde_json::to_string(&result).map_err(|e| JsError::new(&e.to_string()))
}

/// Compute the varga (divisional chart) sign for a longitude.
///
/// # Arguments
/// * `longitude` — Sidereal longitude in degrees
/// * `varga` — Varga name: "Rashi", "Navamsha", "Dashamsha", etc.
///
/// # Returns
/// Sign index (0-11) in the divisional chart.
///
/// # Errors
/// Errors if `varga` is not a recognised division code (`D1`, `D9`, `D60`, ...).
#[wasm_bindgen]
pub fn compute_varga(longitude: f64, varga: &str) -> Result<u8, JsError> {
    let varga_type = parse_varga_type(varga)?;
    Ok(vedaksha_vedic::varga::varga_sign(longitude, varga_type))
}

/// Compute house cusps — **in the TROPICAL frame**.
///
/// # Frame — read this before pairing the result with anything sidereal
///
/// Every longitude this function returns (`cusps`, `asc`, `mc`) is a
/// **tropical** ecliptic longitude, measured from the equinox of date. No
/// ayanamsha is applied anywhere in the house computation, which takes only
/// `ramc`, `latitude` and `obliquity` and never sees a date or an ayanamsha
/// system.
///
/// That matters because the neighbouring exports are sidereal:
/// [`compute_varga`] and [`get_nakshatra`] both document their input as a
/// sidereal longitude, and [`compute_chart`] returns a sidereal chart by
/// default. Dropping these cusps into that chart mixes two frames, and the
/// error is large and quiet: with Lahiri at ~24.2° the planets sit 24.2/30 =
/// **0.807 of a house** away from a grid that was never rotated. That is not a
/// hypothetical — it is the defect `4b1bb58` fixed inside `compute_chart`,
/// where it put 77.4% of placements (669 of 864 measured across 9 house
/// systems × 4 charts × 24 positions) in the wrong house.
///
/// To use these cusps sidereally, rotate them yourself: subtract the ayanamsha
/// from each returned longitude, via [`get_mean_ayanamsha`] or
/// [`mean_tropical_to_sidereal`], using the SAME ayanamsha system as the planets.
/// If you want a sidereal chart with its cusps already in frame, call
/// [`compute_chart`] instead of assembling one from this primitive.
///
/// # Arguments
/// * `ramc` — Right Ascension of MC in degrees
/// * `latitude` — Geographic latitude in degrees
/// * `obliquity` — Obliquity of the ecliptic in degrees
/// * `system` — House system: "Placidus", "Equal", "WholeSign", etc.
///
/// # Returns
/// JSON string with 12 tropical cusp longitudes, ASC, MC.
///
/// # Errors
/// Errors if `system` is not a recognised house system, if `ramc` is not a
/// finite number in [0, 360), if `latitude` is not a finite number in
/// [-90, +90], if `obliquity` is not a finite number in [0, 90), or if the
/// cusps cannot be serialised to JSON.
#[wasm_bindgen]
pub fn compute_houses(
    ramc: f64,
    latitude: f64,
    obliquity: f64,
    system: &str,
) -> Result<String, JsError> {
    compute_houses_inner(ramc, latitude, obliquity, system).map_err(|e| JsError::new(&e))
}

fn compute_houses_inner(
    ramc: f64,
    latitude: f64,
    obliquity: f64,
    system: &str,
) -> Result<String, String> {
    let house_system =
        house_system_from_str(system).map_err(|_| format!("Unknown house system: {system}"))?;
    check_ramc(ramc)?;
    check_latitude(latitude)?;
    check_obliquity(obliquity)?;
    let cusps = vedaksha_astro::houses::compute_houses(ramc, latitude, obliquity, house_system);

    let result = serde_json::json!({
        "cusps": cusps.cusps,
        "asc": cusps.asc,
        "mc": cusps.mc,
        "system": format!("{:?}", cusps.system),
        "polar_fallback": cusps.polar_fallback,
    });

    serde_json::to_string(&result).map_err(|e| e.to_string())
}

/// Find aspects between a set of planetary positions.
///
/// # Arguments
/// * `positions_json` — JSON array of {longitude: number, speed: number}
/// * `major_only` — If true, only check major (Ptolemaic) aspects
///
/// # Returns
/// JSON string with array of detected aspects.
///
/// # Errors
/// Errors if `positions_json` is not valid JSON, or if the result cannot be
/// serialised. A position object missing `longitude` or `speed` is read as 0.0
/// rather than rejected.
#[wasm_bindgen]
pub fn find_aspects(positions_json: &str, major_only: bool) -> Result<String, JsError> {
    let raw_positions: Vec<serde_json::Value> = serde_json::from_str(positions_json)
        .map_err(|e| JsError::new(&format!("Invalid positions JSON: {e}")))?;

    let positions: Vec<vedaksha_astro::aspects::BodyPosition> = raw_positions
        .iter()
        .map(|v| vedaksha_astro::aspects::BodyPosition {
            longitude: v["longitude"].as_f64().unwrap_or(0.0),
            speed: v["speed"].as_f64().unwrap_or(0.0),
        })
        .collect();

    let aspect_types = if major_only {
        vedaksha_astro::aspects::AspectType::MAJOR
    } else {
        vedaksha_astro::aspects::AspectType::ALL
    };

    let aspects = vedaksha_astro::aspects::find_aspects(&positions, aspect_types, 1.0);

    let result: Vec<serde_json::Value> = aspects
        .iter()
        .map(|a| {
            serde_json::json!({
                "body1": a.body1_index,
                "body2": a.body2_index,
                "type": format!("{:?}", a.aspect_type),
                "orb": a.orb,
                "applying": a.motion == vedaksha_astro::aspects::AspectMotion::Applying,
                "strength": a.strength,
            })
        })
        .collect();

    serde_json::to_string(&result).map_err(|e| JsError::new(&e.to_string()))
}

/// Convert tropical longitude to sidereal.
///
/// Uses the **mean** ayanamsha: nutation in longitude is not included, matching
/// [`vedaksha_astro::sidereal::mean_tropical_to_sidereal`]'s own contract. This is a
/// distinct, standalone conversion utility, not the chart-building path — it is
/// unaffected by `compute_natal_chart`/`compute_vargas` now reporting the true
/// (mean + nutation) ayanamsha in their `true_ayanamsha_value` output field.
///
/// # Arguments
/// * `tropical_longitude` — Tropical longitude in degrees
/// * `ayanamsha` — sidereal system: "IndianOfficial" (alias "Lahiri"),
/// "FaganBradley", "Krishnamurti", "Raman", "SuryaSiddhanta", "Yukteshwar",
/// "RevatiPaksha", "PushyaPaksha", "TrueChitra", "ChandraHari",
/// "GalacticCenter0Sag", or "Tropical"
/// * `jd` — Julian Day for computation
///
/// # Errors
/// Errors if `ayanamsha` is not a recognised system name.
#[wasm_bindgen]
pub fn mean_tropical_to_sidereal(
    tropical_longitude: f64,
    ayanamsha: &str,
    jd: f64,
) -> Result<f64, JsError> {
    let system = parse_ayanamsha(ayanamsha)?;
    Ok(vedaksha_astro::sidereal::mean_tropical_to_sidereal(
        tropical_longitude,
        system,
        jd,
    ))
}

/// Get the ayanamsha value in degrees for a given date.
///
/// Returns the **mean** ayanamsha: nutation in longitude is never included. Add
/// it yourself for the true ayanamsha, which is what most published daily tables
/// print and what a comparison will otherwise silently be against — the two
/// differ by up to ~17 arcseconds.
///
/// `ayanamsha` is a system name; pass `"Tropical"` for zero. Names retired in
/// the primary-source re-derivation are refused with an explanation rather than
/// falling back to a default.
///
/// # Errors
/// Errors if `ayanamsha` is not a recognised system name.
#[wasm_bindgen]
pub fn get_mean_ayanamsha(ayanamsha: &str, jd: f64) -> Result<f64, JsError> {
    let system = parse_ayanamsha(ayanamsha)?;
    Ok(vedaksha_astro::sidereal::mean_ayanamsha_value(system, jd))
}

/// Get the zodiac sign for a longitude.
///
/// # Returns
/// JSON with sign name and index.
#[wasm_bindgen]
pub fn get_sign(longitude: f64) -> String {
    let sign = vedaksha_astro::dignity::sign_of(longitude);
    serde_json::json!({
        "name": sign.name(),
        "index": sign as u8,
    })
    .to_string()
}

/// Get localized name for a planet.
///
/// # Errors
/// Errors if `language` is not a supported locale code, or if `index` is 9 or
/// more.
#[wasm_bindgen]
pub fn planet_name(index: usize, language: &str) -> Result<String, JsError> {
    planet_name_inner(index, language).map_err(|e| JsError::new(&e))
}

fn planet_name_inner(index: usize, language: &str) -> Result<String, String> {
    let lang = language_from_str(language).map_err(|_| format!("Unknown language: {language}"))?;
    check_index("planet", index, vedaksha::locale::planets::PLANET_COUNT)?;
    Ok(vedaksha::locale::planets::planet_name(index, lang).to_string())
}

/// Get localized name for a zodiac sign.
///
/// # Errors
/// Errors if `language` is not a supported locale code, or if `index` is 12 or
/// more.
#[wasm_bindgen]
pub fn sign_name(index: usize, language: &str) -> Result<String, JsError> {
    sign_name_inner(index, language).map_err(|e| JsError::new(&e))
}

fn sign_name_inner(index: usize, language: &str) -> Result<String, String> {
    let lang = language_from_str(language).map_err(|_| format!("Unknown language: {language}"))?;
    check_index("sign", index, vedaksha::locale::signs::SIGN_COUNT)?;
    Ok(vedaksha::locale::signs::sign_name(index, lang).to_string())
}

/// Get localized name for a nakshatra.
///
/// # Errors
/// Errors if `language` is not a supported locale code, or if `index` is 27 or
/// more.
#[wasm_bindgen]
pub fn nakshatra_name(index: usize, language: &str) -> Result<String, JsError> {
    nakshatra_name_inner(index, language).map_err(|e| JsError::new(&e))
}

fn nakshatra_name_inner(index: usize, language: &str) -> Result<String, String> {
    let lang = language_from_str(language).map_err(|_| format!("Unknown language: {language}"))?;
    check_index(
        "nakshatra",
        index,
        vedaksha::locale::nakshatras::NAKSHATRA_COUNT,
    )?;
    Ok(vedaksha::locale::nakshatras::nakshatra_name(index, lang).to_string())
}

// --- Natal chart ---

/// Input for natal chart computation.
#[derive(serde::Deserialize)]
struct NatalChartInput {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    #[serde(default)]
    second: u32,
    latitude: f64,
    longitude: f64,
    #[serde(default = "default_ayanamsha")]
    ayanamsha: String,
    #[serde(default = "default_house_system")]
    house_system: String,
    #[serde(default)]
    bodies: Vec<String>,
}

/// The default ayanamsha for this surface: the Indian official system.
fn default_ayanamsha() -> String {
    vedaksha_astro::sidereal::Ayanamsha::IndianOfficial
        .key()
        .to_string()
}
fn default_house_system() -> String {
    "Placidus".to_string()
}

fn default_bodies() -> Vec<String> {
    vec![
        "Sun", "Moon", "Mercury", "Venus", "Mars", "Jupiter", "Saturn", "MeanNode", "TrueNode",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn body_from_name(name: &str) -> Option<vedaksha_ephem_core::bodies::Body> {
    use vedaksha_ephem_core::bodies::Body;
    match name.to_lowercase().as_str() {
        "sun" => Some(Body::Sun),
        "moon" => Some(Body::Moon),
        "mercury" => Some(Body::Mercury),
        "venus" => Some(Body::Venus),
        "mars" => Some(Body::Mars),
        "jupiter" => Some(Body::Jupiter),
        "saturn" => Some(Body::Saturn),
        "uranus" => Some(Body::Uranus),
        "neptune" => Some(Body::Neptune),
        "meannode" | "mean_node" | "rahu" => Some(Body::MeanNode),
        "truenode" | "true_node" => Some(Body::TrueNode),
        "truenodeosculating" | "true_node_osculating" | "osculating_node" => {
            Some(Body::TrueNodeOsculating)
        }
        "meansouthnode" | "mean_south_node" | "ketu" => Some(Body::MeanSouthNode),
        "truesouthnode" | "true_south_node" => Some(Body::TrueSouthNode),
        "truesouthnodeosculating" | "true_south_node_osculating" | "osculating_south_node" => {
            Some(Body::TrueSouthNodeOsculating)
        }
        _ => None,
    }
}

/// Cast a sidereal chart for `body_names` at `jd` (UT1) and a place, and the
/// true ayanamsha it took off, in degrees. The one routine behind
/// `compute_natal_chart` and `compute_shadbala`, so the two cannot disagree on
/// a position, a cusp or a house.
fn cast_chart(
    jd: f64,
    latitude: f64,
    longitude: f64,
    ayanamsha_system: vedaksha_astro::sidereal::Ayanamsha,
    house_system: vedaksha_astro::houses::HouseSystem,
    body_names: &[String],
) -> Result<(vedaksha_astro::chart::ComputedChart, f64), String> {
    use vedaksha_ephem_core::analytical::AnalyticalProvider;
    use vedaksha_ephem_core::coordinates;
    use vedaksha_ephem_core::nutation;
    use vedaksha_ephem_core::obliquity;
    use vedaksha_ephem_core::sidereal_time;

    let provider = AnalyticalProvider;

    // Compute positions via the batch API: one shared memoizing provider so
    // the ELP/MPP02 lunar series pulled into every planet's light-time
    // correction is evaluated once per timestamp instead of once per body.
    // Output is bit-identical to per-body computation.
    let bodies: Vec<vedaksha_ephem_core::bodies::Body> = body_names
        .iter()
        .map(|name| body_from_name(name).ok_or_else(|| format!("Unknown body: {name}")))
        .collect::<Result<_, _>>()?;
    let results = coordinates::apparent_positions(&provider, &bodies, jd);
    let mut planet_data: Vec<(String, f64, f64, f64, f64)> = Vec::with_capacity(body_names.len());
    for (name, (_body, res)) in body_names.iter().zip(results.iter()) {
        let pos = res
            .as_ref()
            .map_err(|e| format!("Failed to compute {name}: {e}"))?;
        planet_data.push((
            name.clone(),
            pos.ecliptic.longitude.to_degrees(),
            pos.ecliptic.latitude.to_degrees(),
            pos.ecliptic.distance,
            pos.longitude_speed,
        ));
    }

    // Sidereal time -> RAMC.
    //
    // Two time scales, deliberately: nutation and obliquity are dynamical and
    // take TT, while sidereal time is the Earth's *rotation* and takes UT1
    // (`jd`). Passing `jd_tt` as the rotational argument — which this did
    // until the UT-vs-TT fix — adds ΔT worth of rotation instead of removing
    // it: 0.289° (17.3′) at today's ΔT ≈ 69 s, straight onto the ascendant,
    // the MC and all twelve cusps. Must stay identical to the MCP path
    // (`vedaksha-mcp/src/server.rs`); `mcp_surface_parity` enforces it.
    let jd_tt = vedaksha_ephem_core::delta_t::ut1_to_tt(jd);
    let (dpsi, deps) = nutation::nutation(jd_tt);
    let eps_true = obliquity::true_obliquity(jd_tt, deps);
    let geo_lon_rad = longitude * core::f64::consts::PI / 180.0;
    let last = sidereal_time::local_sidereal_time(jd, geo_lon_rad, dpsi, eps_true);
    let ramc_deg = last * 180.0 / core::f64::consts::PI;

    // Obliquity in degrees: the TRUE obliquity, the one the RAMC above was
    // built with. `compute_houses` takes the obliquity of the apparent equinox
    // of date; the mean one would leave the nutation in obliquity (up to about
    // 9 arcsec) in every cusp.
    let obliquity_deg = eps_true * 180.0 / core::f64::consts::PI;

    // Chart config
    let config = vedaksha_astro::chart::ChartConfig {
        house_system,
        ayanamsha: Some(ayanamsha_system),
        rulership_scheme: vedaksha_astro::dignity::RulershipScheme::Traditional,
        aspect_types: vedaksha_astro::aspects::AspectType::MAJOR.to_vec(),
        orb_factor: 1.0,
    };

    // Compute chart
    let chart = vedaksha_astro::chart::compute_chart(
        &planet_data,
        ramc_deg,
        latitude,
        obliquity_deg,
        jd,
        &config,
    );

    // Uses the TRUE ayanamsha so this field always equals the rotation
    // `compute_chart` actually performed (see `sidereal::true_ayanamsha_value`).
    // Must stay identical to the MCP path (`vedaksha-mcp/src/server.rs`);
    // `mcp_surface_parity` enforces it.
    let ayanamsha_value = vedaksha_astro::sidereal::true_ayanamsha_value(ayanamsha_system, jd);

    Ok((chart, ayanamsha_value))
}

fn compute_natal_chart_inner(input: NatalChartInput) -> Result<String, String> {
    use vedaksha_ephem_core::analytical::AnalyticalProvider;
    use vedaksha_ephem_core::jpl::EphemerisProvider;
    use vedaksha_ephem_core::julian;

    // Parse config
    let ayanamsha_system = {
        use core::str::FromStr as _;
        vedaksha_astro::sidereal::Ayanamsha::from_str(&input.ayanamsha)
            .map_err(|e| e.to_string())?
    };
    let house_system = house_system_from_str(&input.house_system)
        .map_err(|_| format!("Unknown house system: {}", input.house_system))?;

    // Calendar to JD (UTC)
    check_calendar(
        input.year,
        input.month,
        input.day,
        input.hour,
        input.minute,
        input.second,
    )?;
    let day_fraction = input.day as f64
        + input.hour as f64 / 24.0
        + input.minute as f64 / 1440.0
        + input.second as f64 / 86400.0;
    let jd = julian::calendar_to_jd(input.year, input.month, day_fraction);

    // Range check
    let provider = AnalyticalProvider;
    let (jd_min, jd_max) = provider.time_range();
    if jd < jd_min || jd > jd_max {
        return Err(format!(
            "Date out of range: JD {jd:.1} outside [{jd_min:.0}, {jd_max:.0}]"
        ));
    }

    check_latitude(input.latitude)?;
    check_longitude(input.longitude)?;

    // Resolve bodies
    let body_names = if input.bodies.is_empty() {
        default_bodies()
    } else {
        input.bodies
    };

    let (chart, ayanamsha_value) = cast_chart(
        jd,
        input.latitude,
        input.longitude,
        ayanamsha_system,
        house_system,
        &body_names,
    )?;

    // Serialize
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

    serde_json::to_string(&output).map_err(|e| e.to_string())
}

/// Compute a complete natal chart from birth data.
///
/// # Arguments
/// * `config_json` — JSON string with birth data and optional configuration.
///
/// Required: `year`, `month`, `day`, `hour`, `minute`, `latitude`, `longitude`
/// Optional: `second` (0), `ayanamsha` ("IndianOfficial"), `house_system` ("Placidus"),
///           `bodies` (default 9 Jyotish graha + nodes)
///
/// Input datetime is **UTC** — a civil clock reading, not TT and not TDB.
/// It is used directly as the UT1 rotational argument for sidereal time (and
/// hence the ascendant, the MC and all twelve house cusps), and converted to
/// TT internally for the dynamical terms (planetary positions, nutation,
/// obliquity). UTC stands in for UT1 here: leap seconds hold |UT1 − UTC| ≤
/// 0.9 s, worth 360.98564736629 °/day × 0.9 s / 86400 s = 0.0038° (13.5″) of
/// RAMC — two orders below the 0.289° a TT/TDB argument would cost.
///
/// # Returns
/// JSON string with planets, houses, aspects, ayanamsha value, Julian Day.
///
/// # Errors
/// Errors if `config_json` is not valid JSON, if it carries a Julian Day, latitude
/// or longitude outside the supported range, if the ephemeris cannot be
/// evaluated for the instant, or if the chart cannot be serialised.
#[wasm_bindgen]
pub fn compute_natal_chart(config_json: &str) -> Result<String, JsError> {
    let input: NatalChartInput = serde_json::from_str(config_json)
        .map_err(|e| JsError::new(&format!("Invalid input JSON: {e}")))?;
    compute_natal_chart_inner(input).map_err(|e| JsError::new(&e))
}

// --- Helper parsers ---
//
// Each parser has an inner `_inner` variant returning `Result<T, &'static str>`
// (native-compatible, no JsError construction), and a public wrapper that
// converts the error to `JsError` for wasm-bindgen callers.
//
// Tests exercise the inner functions directly so they can run on native targets
// without triggering wasm-bindgen's "non-wasm targets" panic.

fn house_system_from_str(s: &str) -> Result<vedaksha_astro::houses::HouseSystem, &'static str> {
    match s.to_lowercase().as_str() {
        "placidus" => Ok(vedaksha_astro::houses::HouseSystem::Placidus),
        "koch" => Ok(vedaksha_astro::houses::HouseSystem::Koch),
        "equal" => Ok(vedaksha_astro::houses::HouseSystem::Equal),
        "wholesign" | "whole_sign" => Ok(vedaksha_astro::houses::HouseSystem::WholeSign),
        "campanus" => Ok(vedaksha_astro::houses::HouseSystem::Campanus),
        "regiomontanus" => Ok(vedaksha_astro::houses::HouseSystem::Regiomontanus),
        "porphyry" => Ok(vedaksha_astro::houses::HouseSystem::Porphyry),
        "morinus" => Ok(vedaksha_astro::houses::HouseSystem::Morinus),
        "alcabitius" => Ok(vedaksha_astro::houses::HouseSystem::Alcabitius),
        "sripathi" => Ok(vedaksha_astro::houses::HouseSystem::Sripathi),
        _ => Err("unknown house system"),
    }
}

/// Latitude in degrees. The message is the MCP `compute_shadbala` tool's, so
/// every surface refuses the same input in the same words.
fn check_latitude(latitude: f64) -> Result<(), String> {
    if !latitude.is_finite() || !(-90.0..=90.0).contains(&latitude) {
        return Err(format!(
            "Latitude {latitude} is outside valid range [-90, +90]"
        ));
    }
    Ok(())
}

/// Longitude in degrees, east positive (same wording as [`check_latitude`]).
fn check_longitude(longitude: f64) -> Result<(), String> {
    if !longitude.is_finite() || !(-180.0..=180.0).contains(&longitude) {
        return Err(format!(
            "Longitude {longitude} is outside valid range [-180, +180]"
        ));
    }
    Ok(())
}

/// Right ascension of the MC in degrees, [0, 360) as the engine documents it.
fn check_ramc(ramc: f64) -> Result<(), String> {
    if !ramc.is_finite() || !(0.0..360.0).contains(&ramc) {
        return Err(format!("RAMC {ramc} is outside valid range [0, 360)"));
    }
    Ok(())
}

/// Obliquity of the ecliptic in degrees. The house formulas take its tangent
/// and cosine, which are undefined from 90 degrees up; the real value is near
/// 23.4.
fn check_obliquity(obliquity: f64) -> Result<(), String> {
    if !obliquity.is_finite() || !(0.0..90.0).contains(&obliquity) {
        return Err(format!(
            "Obliquity {obliquity} is outside valid range [0, 90)"
        ));
    }
    Ok(())
}

/// A table index below `count`. The locale tables index directly, so an
/// index past the end would trap the wasm module instead of returning an error.
fn check_index(kind: &str, index: usize, count: usize) -> Result<(), String> {
    if index >= count {
        return Err(format!(
            "{kind} index {index} is outside valid range [0, {}]",
            count - 1
        ));
    }
    Ok(())
}

/// Whether `year`-`month`-`day` falls in a leap year of the calendar that
/// `julian::calendar_to_jd` applies: Julian (every fourth year) before
/// 1582-10-15, Gregorian (century years only when divisible by 400) from it.
fn is_leap_year(year: i32, month: u32, day: u32) -> bool {
    if (year, month, day) < (1582, 10, 15) {
        year.rem_euclid(4) == 0
    } else {
        (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
    }
}

/// Reject a calendar field that is not a real civil date and clock reading, so
/// a typo cannot be folded into a different instant by `calendar_to_jd`.
fn check_calendar(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> Result<(), String> {
    if !(1..=12).contains(&month) {
        return Err(format!("Invalid month {month}: must be 1 to 12"));
    }
    let days_in_month = match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year, month, 29) => 29,
        2 => 28,
        _ => 31,
    };
    if !(1..=days_in_month).contains(&day) {
        return Err(format!(
            "Invalid day {day} for {year}-{month:02}: must be 1 to {days_in_month}"
        ));
    }
    if year == 1582 && month == 10 && (5..=14).contains(&day) {
        return Err(format!(
            "Invalid day {day} for 1582-10: the Gregorian reform dropped 1582-10-05 to 1582-10-14"
        ));
    }
    if hour > 23 {
        return Err(format!("Invalid hour {hour}: must be 0 to 23"));
    }
    if minute > 59 {
        return Err(format!("Invalid minute {minute}: must be 0 to 59"));
    }
    if second > 59 {
        return Err(format!("Invalid second {second}: must be 0 to 59"));
    }
    Ok(())
}

/// Parse an ayanamsha name.
///
/// This delegates to the engine's own parser rather than keeping a second list.
/// A name that Vedaksha 5 accepted but that no longer names a system produces
/// the engine's disposition message — what happened to it and what to use
/// instead — rather than a bare "unknown", and never falls back to a default.
fn parse_ayanamsha(s: &str) -> Result<vedaksha_astro::sidereal::Ayanamsha, JsError> {
    use core::str::FromStr as _;
    vedaksha_astro::sidereal::Ayanamsha::from_str(s).map_err(|e| JsError::new(&e.to_string()))
}

/// Parse a varga name. The engine's own [`core::str::FromStr`] is the single
/// table, so every one of its 16 variants is reachable from this surface.
fn varga_type_from_str(s: &str) -> Result<vedaksha_vedic::varga::VargaType, String> {
    use core::str::FromStr as _;
    vedaksha_vedic::varga::VargaType::from_str(s).map_err(|_| format!("Unknown varga: {s}"))
}

fn parse_varga_type(s: &str) -> Result<vedaksha_vedic::varga::VargaType, JsError> {
    varga_type_from_str(s).map_err(|e| JsError::new(&e))
}

fn language_from_str(s: &str) -> Result<vedaksha::locale::Language, &'static str> {
    match s.to_lowercase().as_str() {
        "en" | "english" => Ok(vedaksha::locale::Language::English),
        "hi" | "hindi" => Ok(vedaksha::locale::Language::Hindi),
        "sa" | "sanskrit" => Ok(vedaksha::locale::Language::Sanskrit),
        "ta" | "tamil" => Ok(vedaksha::locale::Language::Tamil),
        "te" | "telugu" => Ok(vedaksha::locale::Language::Telugu),
        "kn" | "kannada" => Ok(vedaksha::locale::Language::Kannada),
        "bn" | "bengali" => Ok(vedaksha::locale::Language::Bengali),
        _ => Err("unknown language"),
    }
}

fn compute_karakas_inner(positions_json: &str, scheme: &str) -> Result<String, String> {
    use vedaksha_vedic::karaka::{KarakaInput, KarakaScheme};

    let pos: serde_json::Value =
        serde_json::from_str(positions_json).map_err(|e| format!("invalid positions JSON: {e}"))?;

    let get = |key: &str| -> Result<f64, String> {
        pos.get(key)
            .and_then(|v| v.as_f64())
            .ok_or_else(|| format!("missing or invalid field '{key}'"))
    };

    let karaka_scheme = match scheme {
        "8" => KarakaScheme::Eight,
        "7" | "" => KarakaScheme::Seven,
        other => return Err(format!("unknown scheme '{other}'; use '7' or '8'")),
    };

    let rahu = if karaka_scheme == KarakaScheme::Eight {
        Some(get("Rahu")?)
    } else {
        pos.get("Rahu").and_then(|v| v.as_f64())
    };

    let input = KarakaInput {
        sun: get("Sun")?,
        moon: get("Moon")?,
        mars: get("Mars")?,
        mercury: get("Mercury")?,
        jupiter: get("Jupiter")?,
        venus: get("Venus")?,
        saturn: get("Saturn")?,
        rahu,
        scheme: karaka_scheme,
    };

    let assignments = vedaksha_vedic::karaka::compute_karakas(&input);
    serde_json::to_string(&assignments).map_err(|e| e.to_string())
}

/// Compute Jaimini Chara Karaka assignments from sidereal planet longitudes.
///
/// # Arguments
/// * `positions_json` — JSON object with keys `"Sun"`, `"Moon"`, `"Mars"`,
///   `"Mercury"`, `"Jupiter"`, `"Venus"`, `"Saturn"`, and optionally `"Rahu"`.
///   All values are sidereal longitudes in degrees [0, 360).
/// * `scheme` — `"7"` (default, Sun–Saturn) or `"8"` (adds Rahu + Pitrikaraka).
///
/// # Returns
/// JSON array of `{ "planet": "...", "karaka": "...", "degrees_in_sign": f64 }`.
///
/// # Errors
/// Errors if `positions_json` is not valid JSON, if `scheme` is neither `"7"` nor
/// `"8"`, or if the result cannot be serialised.
#[wasm_bindgen]
pub fn compute_karakas(positions_json: &str, scheme: &str) -> Result<String, JsError> {
    compute_karakas_inner(positions_json, scheme).map_err(|e| JsError::new(&e))
}

fn compute_combustion_inner(positions_json: &str, retro_json: &str) -> Result<String, String> {
    use vedaksha_vedic::combustion::{CombustionState, combustion_state};
    use vedaksha_vedic::graha::Graha;

    let pos: serde_json::Value =
        serde_json::from_str(positions_json).map_err(|e| format!("invalid positions JSON: {e}"))?;
    let retro: serde_json::Value =
        serde_json::from_str(retro_json).map_err(|e| format!("invalid retro JSON: {e}"))?;

    let get_lon = |key: &str| -> Result<f64, String> {
        pos.get(key)
            .and_then(|v| v.as_f64())
            .ok_or_else(|| format!("missing or invalid field '{key}'"))
    };
    let get_bool =
        |key: &str| -> bool { retro.get(key).and_then(|v| v.as_bool()).unwrap_or(false) };

    let sun = get_lon("sun")?;
    let moon_lon = get_lon("moon")?;
    let mars_lon = get_lon("mars")?;
    let mercury_lon = get_lon("mercury")?;
    let jupiter_lon = get_lon("jupiter")?;
    let venus_lon = get_lon("venus")?;
    let saturn_lon = get_lon("saturn")?;

    let mars_retro = get_bool("mars");
    let mercury_retro = get_bool("mercury");
    let jupiter_retro = get_bool("jupiter");
    let venus_retro = get_bool("venus");
    let saturn_retro = get_bool("saturn");

    let sep = |lon: f64| -> f64 {
        let diff = (lon - sun).abs() % 360.0;
        if diff > 180.0 { 360.0 - diff } else { diff }
    };

    let entries: &[(Graha, f64, bool, &str)] = &[
        (Graha::Moon, moon_lon, false, "Moon"),
        (Graha::Mars, mars_lon, mars_retro, "Mars"),
        (Graha::Mercury, mercury_lon, mercury_retro, "Mercury"),
        (Graha::Jupiter, jupiter_lon, jupiter_retro, "Jupiter"),
        (Graha::Venus, venus_lon, venus_retro, "Venus"),
        (Graha::Saturn, saturn_lon, saturn_retro, "Saturn"),
    ];

    let results: Vec<serde_json::Value> = entries
        .iter()
        .map(|(planet, lon, retro_flag, name)| {
            let state = combustion_state(*planet, *lon, sun, *retro_flag);
            let state_str = match state {
                CombustionState::None => "None",
                CombustionState::Combust => "Combust",
                CombustionState::DeeplyCombust => "DeeplyCombust",
            };
            serde_json::json!({
                "planet": name,
                "state": state_str,
                "degrees_from_sun": sep(*lon),
            })
        })
        .collect();

    serde_json::to_string(&results).map_err(|e| e.to_string())
}

/// Compute combustion state for the 6 combustible planets relative to the Sun.
///
/// # Arguments
/// * `positions_json` — JSON object with lowercase keys: `"sun"`, `"moon"`, `"mars"`,
///   `"mercury"`, `"jupiter"`, `"venus"`, `"saturn"`. Values are sidereal longitudes [0, 360).
/// * `retro_json` — JSON object with boolean keys `"mars"`, `"mercury"`, `"jupiter"`,
///   `"venus"`, `"saturn"`. Absent keys default to `false`.
///
/// # Returns
/// JSON array of `{ "planet", "state", "degrees_from_sun" }` for the 6 combustible planets.
///
/// # Errors
/// Errors if either JSON argument is malformed, or if the result cannot be
/// serialised.
#[wasm_bindgen]
pub fn compute_combustion(positions_json: &str, retro_json: &str) -> Result<String, JsError> {
    compute_combustion_inner(positions_json, retro_json).map_err(|e| JsError::new(&e))
}

/// The input of [`compute_shadbala`]: the arguments of the MCP
/// `compute_shadbala` tool, key for key.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShadbalaInput {
    julian_day: f64,
    latitude: f64,
    longitude: f64,
    ayanamsha: String,
    #[serde(default)]
    house_system: Option<String>,
    #[serde(default)]
    elevation_m: f64,
    #[serde(default)]
    tz_offset_minutes: i32,
}

/// Why `Tropical` is refused: the words of the MCP tool's refusal
/// (`vedaksha_mcp::tools::compute_shadbala::TROPICAL_REFUSED`); a unit test
/// holds the two together.
const SHADBALA_TROPICAL_REFUSED: &str = "Shadbala is defined on sidereal positions (the signs, \
    houses and vargas it reads are those of the sidereal zodiac), so a tropical ayanamsha \
    gives no Shadbala; pass one of the sidereal systems, for example IndianOfficial";

fn compute_shadbala_inner(input_json: &str) -> Result<String, String> {
    use vedaksha_vedic::shadbala::ShadbalaOptions;
    use vedaksha_vedic::shadbala_chart::{
        ChartShadbalaRequest, RAHU_BODY_NAME, shadbala_for_chart,
    };

    // Every refusal below is the MCP `compute_shadbala` tool's, in its words
    // and in its order (argument shape, the tropical ayanamsha, the Julian
    // Day, latitude, longitude, elevation, clock offset, the house system,
    // then the ayanamsha name), so one input is refused alike on both
    // surfaces; `refuses_what_the_mcp_tool_refuses_in_its_words` holds it.
    // Through a `Value`, as the MCP server reads its arguments, so a serde
    // error carries no line and column the other surface has not got.
    let value: serde_json::Value =
        serde_json::from_str(input_json).map_err(|e| format!("invalid JSON: {e}"))?;
    let input: ShadbalaInput =
        serde_json::from_value(value).map_err(|e| format!("Invalid parameter 'arguments': {e}"))?;

    let parsed_ayanamsha = {
        use core::str::FromStr as _;
        vedaksha_astro::sidereal::Ayanamsha::from_str(&input.ayanamsha)
    };
    if matches!(
        parsed_ayanamsha,
        Ok(vedaksha_astro::sidereal::Ayanamsha::Tropical)
    ) {
        return Err(format!(
            "Invalid parameter 'ayanamsha': {SHADBALA_TROPICAL_REFUSED}"
        ));
    }
    let (jd_min, jd_max) = (dasha::JD_MIN, dasha::JD_MAX);
    if !input.julian_day.is_finite() || !(jd_min..=jd_max).contains(&input.julian_day) {
        return Err(format!(
            "Julian Day {} is outside valid range [{jd_min}, {jd_max}]",
            input.julian_day
        ));
    }
    check_latitude(input.latitude)?;
    check_longitude(input.longitude)?;
    if !input.elevation_m.is_finite() || !(-500.0..=9000.0).contains(&input.elevation_m) {
        return Err(
            "Invalid parameter 'elevation_m': must be a finite number of metres above \
             sea level between -500 (below the Dead Sea shore) and 9000 (above Everest)"
                .to_string(),
        );
    }
    if !(-720..=840).contains(&input.tz_offset_minutes) {
        return Err(
            "Invalid parameter 'tz_offset_minutes': must be between -720 and 840 \
             (UTC-12:00 to UTC+14:00)"
                .to_string(),
        );
    }
    let house_system = match input.house_system.as_deref() {
        Some(name) => house_system_from_str(name)
            .map_err(|_| format!("Invalid parameter 'house_system': Unknown: {name}"))?,
        None => vedaksha_astro::houses::HouseSystem::Placidus,
    };
    let ayanamsha = parsed_ayanamsha.map_err(|e| format!("Invalid parameter 'ayanamsha': {e}"))?;

    // The seven grahas and the mean node (Rahu), cast as `compute_natal_chart`
    // casts them: the chart is the same routine.
    let bodies: Vec<String> = [
        "Sun",
        "Moon",
        "Mercury",
        "Venus",
        "Mars",
        "Jupiter",
        "Saturn",
        RAHU_BODY_NAME,
    ]
    .iter()
    .map(|name| (*name).to_string())
    .collect();
    let (chart, ayanamsha_value) = cast_chart(
        input.julian_day,
        input.latitude,
        input.longitude,
        ayanamsha,
        house_system,
        &bodies,
    )?;

    // Defaults throughout: the verses' own readings (see
    // `vedaksha_vedic::shadbala`). Must stay identical to the MCP path
    // (`vedaksha-mcp/src/server.rs`); `mcp_surface_parity` enforces it.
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
    .map_err(|e| format!("Computation failed: {e}"))?;

    let output = serde_json::json!({
        "julian_day": input.julian_day,
        "true_ayanamsha_value": ayanamsha_value,
        "house_system": format!("{:?}", chart.houses.system),
        "polar_fallback": chart.houses.polar_fallback,
        "moment": result.moment,
        "cusps": result.cusps,
        "planets": result.planets,
    });
    serde_json::to_string(&output).map_err(|e| e.to_string())
}

/// Compute the complete six-fold Shadbala of the seven grahas for a birth
/// moment and place (BPHS chapter 27, with Ishta and Kashta Phala from
/// chapter 28), in virupas.
///
/// # Arguments
/// * `input_json` — JSON object with the arguments of the MCP
///   `compute_shadbala` tool, key for key: `julian_day` (UT1), `latitude`,
///   `longitude` (east positive) and `ayanamsha` (all required; a sidereal
///   system, `Tropical` is refused), and optional
///   `house_system` (default `"Placidus"`), `elevation_m` (default 0) and
///   `tz_offset_minutes` (default 0).
///
/// # Returns
/// JSON object: `julian_day`, `true_ayanamsha_value`, `house_system`, `moment`
/// (the sunrise that begins the Hindu day, the sunset, the next sunrise, the
/// day label and the local apparent time), `cusps` (the four angular cusps
/// Dig Bala is measured from) and `planets`, seven objects Sun to Saturn with
/// every part — `sthana`, `dig_bala`, `kala`, `cheshta_bala`,
/// `naisargika_bala`, `drik_bala`, `total`, `ishta_phala`, `kashta_phala` —
/// and the graha's `motion` state. See `vedaksha_vedic::shadbala` for each
/// rule.
///
/// # Errors
/// Errors if `input_json` is malformed or carries a field the tool does not
/// have (including the earlier `planets` array), if a coordinate, elevation or
/// clock offset is out of range, if the ayanamsha or house system is not
/// known or the ayanamsha is `Tropical` (Shadbala is defined on sidereal
/// positions), or if the Sun does not both rise and set at the place (the polar day
/// or night, which has no Hindu day to divide).
#[wasm_bindgen]
pub fn compute_shadbala(input_json: &str) -> Result<String, JsError> {
    compute_shadbala_inner(input_json).map_err(|e| JsError::new(&e))
}

fn compute_ashtakavarga_inner(input_json: &str) -> Result<String, String> {
    use vedaksha_vedic::ashtakavarga::{
        BhinnaAshtakavargaInput, bhinna_ashtakavarga, sarvashtakavarga,
    };

    let v: serde_json::Value =
        serde_json::from_str(input_json).map_err(|e| format!("invalid JSON: {e}"))?;

    let get_sign = |key: &str| -> Result<u8, String> {
        let n = v
            .get(key)
            .and_then(|x| x.as_u64())
            .ok_or_else(|| format!("missing or invalid field '{key}'"))?;
        if n > 11 {
            return Err(format!("'{key}' must be 0–11, got {n}"));
        }
        Ok(n as u8)
    };

    let input = BhinnaAshtakavargaInput {
        sun: get_sign("sun")?,
        moon: get_sign("moon")?,
        mars: get_sign("mars")?,
        mercury: get_sign("mercury")?,
        jupiter: get_sign("jupiter")?,
        venus: get_sign("venus")?,
        saturn: get_sign("saturn")?,
        lagna: get_sign("lagna")?,
    };

    let tables = bhinna_ashtakavarga(&input);
    let sarva = sarvashtakavarga(&tables);

    serde_json::to_string(&serde_json::json!({
        "tables": tables,
        "sarvashtakavarga": sarva,
    }))
    .map_err(|e| e.to_string())
}

/// Compute Bhinna Ashtakavarga and Sarvashtakavarga from sign positions.
///
/// # Arguments
/// * `input_json` — JSON object with integer sign-index fields: `"sun"`, `"moon"`, `"mars"`,
///   `"mercury"`, `"jupiter"`, `"venus"`, `"saturn"`, `"lagna"`. Values 0–11.
///
/// # Returns
/// JSON object: `{ "tables": [...], "sarvashtakavarga": [u8; 12] }`.
///
/// # Errors
/// Errors if `input_json` is malformed, if any sign index is outside 0..=11, or if
/// the result cannot be serialised.
#[wasm_bindgen]
pub fn compute_ashtakavarga(input_json: &str) -> Result<String, JsError> {
    compute_ashtakavarga_inner(input_json).map_err(|e| JsError::new(&e))
}

fn compute_gochara_inner(input_json: &str) -> Result<String, String> {
    use vedaksha_vedic::gochara::{
        SchoolProfile, TransitPositions, VedhaTable, apply_vedha_exemptions, compute_gochara,
    };

    let v: serde_json::Value =
        serde_json::from_str(input_json).map_err(|e| format!("invalid JSON: {e}"))?;

    let get_sign = |key: &str| -> Result<u8, String> {
        let n = v
            .get(key)
            .and_then(|x| x.as_u64())
            .ok_or_else(|| format!("missing or invalid field '{key}'"))?;
        if n > 11 {
            return Err(format!("'{key}' must be 0–11, got {n}"));
        }
        Ok(n as u8)
    };

    let transits = TransitPositions {
        sun: get_sign("sun")?,
        moon: get_sign("moon")?,
        mars: get_sign("mars")?,
        mercury: get_sign("mercury")?,
        jupiter: get_sign("jupiter")?,
        venus: get_sign("venus")?,
        saturn: get_sign("saturn")?,
    };
    let natal_reference_sign = get_sign("natal_reference_sign")?;

    let table = match v
        .get("vedha_table")
        .and_then(|x| x.as_str())
        .unwrap_or("Phaladeepika26")
    {
        "Phaladeepika26" => VedhaTable::Phaladeepika26,
        other => return Err(format!("unknown vedha_table '{other}'")),
    };
    let school = match v
        .get("school")
        .and_then(|x| x.as_str())
        .unwrap_or("Geometry")
    {
        "Geometry" => SchoolProfile::Geometry,
        "Parashari" => SchoolProfile::Parashari,
        other => return Err(format!("unknown school '{other}'")),
    };

    let mut entries = compute_gochara(&transits, natal_reference_sign, table);
    for entry in entries.iter_mut() {
        apply_vedha_exemptions(entry, school);
    }

    serde_json::to_string(&serde_json::json!({ "entries": entries })).map_err(|e| e.to_string())
}

/// Compute Gochara (transit interpretation) per Phaladeepika ch. 26.
///
/// # Arguments
/// * `input_json` — JSON object with integer sign-index fields for the seven
///   transiting grahas (`"sun"`, `"moon"`, …, `"saturn"`), `"natal_reference_sign"`
///   (0–11), and optional `"vedha_table"` ("Phaladeepika26") and `"school"` ("Geometry"
///   or "Parashari").
///
/// # Returns
/// JSON object: `{ "entries": [GrahaGochara, …] }` for the seven non-nodal grahas.
///
/// # Errors
/// Errors if `input_json` is malformed, if any sign index is outside 0..=11, if
/// `school` or `vedha_table` is unrecognised, or if the result cannot be
/// serialised.
#[wasm_bindgen]
pub fn compute_gochara(input_json: &str) -> Result<String, JsError> {
    compute_gochara_inner(input_json).map_err(|e| JsError::new(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests use the inner `_from_str` helpers which return `Result<T, &'static str>`
    // and are safe to call on native targets (no JsError construction).

    #[test]
    fn parse_house_systems() {
        assert!(house_system_from_str("placidus").is_ok());
        assert!(house_system_from_str("koch").is_ok());
        assert!(house_system_from_str("equal").is_ok());
        assert!(house_system_from_str("wholesign").is_ok());
        assert!(house_system_from_str("whole_sign").is_ok());
        assert!(house_system_from_str("campanus").is_ok());
        assert!(house_system_from_str("regiomontanus").is_ok());
        assert!(house_system_from_str("porphyry").is_ok());
        assert!(house_system_from_str("morinus").is_ok());
        assert!(house_system_from_str("alcabitius").is_ok());
        assert!(house_system_from_str("sripathi").is_ok());
    }

    #[test]
    fn parse_ayanamshas() {
        // Every system the engine has must be reachable from this surface. The
        // previous version of this test accepted five hand-listed names while
        // the engine had far more, which is how the two lists drifted apart.
        for system in vedaksha_astro::sidereal::Ayanamsha::ALL {
            assert_eq!(
                parse_ayanamsha(system.key()).ok(),
                Some(*system),
                "{} is not reachable from the wasm surface",
                system.key()
            );
        }
        assert!(
            parse_ayanamsha("lahiri").is_ok(),
            "the v5 alias must keep working"
        );
        assert!(parse_ayanamsha("fagan_bradley").is_ok());
    }

    #[test]
    fn a_removed_ayanamsha_name_is_refused_with_its_disposition() {
        // The wasm surface must not silently fall back to its serde default when
        // a caller passes a name Vedaksha 5 had and this engine does not. Driven
        // through `compute_natal_chart_inner` rather than `parse_ayanamsha`,
        // because that is where a fallback would actually happen — and because
        // `JsError` cannot be formatted outside a wasm host, so its Debug
        // output is not available to assert on here.
        for removed in [
            "BabylonianKuglerStar1",
            "TrueMula",
            "Aryabhata",
            "Hipparchos",
            "LahiriVp285",
        ] {
            let input = NatalChartInput {
                year: 2000,
                month: 1,
                day: 1,
                hour: 12,
                minute: 0,
                second: 0,
                latitude: 28.0,
                longitude: 77.0,
                ayanamsha: removed.to_string(),
                house_system: "Placidus".to_string(),
                bodies: vec!["Sun".into()],
            };
            let err = compute_natal_chart_inner(input)
                .err()
                .unwrap_or_else(|| panic!("{removed} must not silently resolve to a system"));
            assert!(
                err.contains(removed),
                "the error for {removed} should name it, got: {err}"
            );
            assert!(
                err.len() > removed.len() + 32,
                "the error for {removed} should say what happened to it, got: {err}"
            );
        }
    }

    #[test]
    fn parse_varga_types() {
        assert!(varga_type_from_str("rashi").is_ok());
        assert!(varga_type_from_str("d1").is_ok());
        assert!(varga_type_from_str("d-1").is_ok());
        assert!(varga_type_from_str("hora").is_ok());
        assert!(varga_type_from_str("d2").is_ok());
        assert!(varga_type_from_str("drekkana").is_ok());
        assert!(varga_type_from_str("d3").is_ok());
        assert!(varga_type_from_str("navamsha").is_ok());
        assert!(varga_type_from_str("d9").is_ok());
        assert!(varga_type_from_str("dashamsha").is_ok());
        assert!(varga_type_from_str("d10").is_ok());
        assert!(varga_type_from_str("dwadashamsha").is_ok());
        assert!(varga_type_from_str("d12").is_ok());
        assert!(varga_type_from_str("shashtiamsha").is_ok());
        assert!(varga_type_from_str("d60").is_ok());
    }

    /// Every one of the engine's 16 vargas must be reachable from this surface
    /// by name, `dN` and `d-N`. The wasm table once held seven of them and
    /// refused the other nine that the MCP tool accepted.
    #[test]
    fn every_varga_is_accepted_by_compute_varga_in_all_three_forms() {
        use vedaksha_vedic::varga::{VargaType, varga_sign};
        let lon = 123.456;
        for v in VargaType::ALL {
            let n = v.division();
            let name = format!("{v:?}");
            for form in [
                name.clone(),
                name.to_lowercase(),
                format!("d{n}"),
                format!("D-{n}"),
            ] {
                assert_eq!(
                    varga_type_from_str(&form),
                    Ok(v),
                    "compute_varga must accept {form:?} for {v:?}"
                );
                assert!(
                    compute_varga(lon, &form).is_ok_and(|sign| sign == varga_sign(lon, v)),
                    "compute_varga({form:?}) must return the {v:?} sign"
                );
            }
        }
        assert_eq!(
            varga_type_from_str("d5"),
            Err("Unknown varga: d5".to_string())
        );
    }

    #[test]
    fn parse_languages() {
        assert!(language_from_str("en").is_ok());
        assert!(language_from_str("english").is_ok());
        assert!(language_from_str("hi").is_ok());
        assert!(language_from_str("hindi").is_ok());
        assert!(language_from_str("sa").is_ok());
        assert!(language_from_str("sanskrit").is_ok());
        assert!(language_from_str("ta").is_ok());
        assert!(language_from_str("tamil").is_ok());
        assert!(language_from_str("te").is_ok());
        assert!(language_from_str("telugu").is_ok());
        assert!(language_from_str("kn").is_ok());
        assert!(language_from_str("kannada").is_ok());
        assert!(language_from_str("bn").is_ok());
        assert!(language_from_str("bengali").is_ok());
    }

    #[test]
    fn compute_natal_chart_inner_known_chart() {
        let input = NatalChartInput {
            year: 2000,
            month: 1,
            day: 1,
            hour: 12,
            minute: 0,
            second: 0,
            latitude: 28.6139,
            longitude: 77.209,
            ayanamsha: "Lahiri".to_string(),
            house_system: "Placidus".to_string(),
            bodies: vec![
                "Sun".into(),
                "Moon".into(),
                "Mercury".into(),
                "Venus".into(),
                "Mars".into(),
                "Jupiter".into(),
                "Saturn".into(),
                "MeanNode".into(),
                "TrueNode".into(),
            ],
        };
        let result = compute_natal_chart_inner(input);
        assert!(result.is_ok(), "Failed: {:?}", result.err());

        let output: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert!(output["planets"].is_array());
        assert!(output["houses"].is_object());
        assert!(output["aspects"].is_array());
        assert!(output["julian_day"].is_number());
        assert!(output["true_ayanamsha_value"].is_number());

        let planets = output["planets"].as_array().unwrap();
        assert_eq!(planets.len(), 9);

        let asc = output["houses"]["asc"].as_f64().unwrap();
        assert!(asc > 0.0 && asc < 360.0, "ASC out of range: {asc}");

        // Compare the served ayanamsha against the engine's own value for the
        // same system at the same instant, rather than against a hardcoded
        // number. What this test exists to catch is the plumbing dropping or
        // mangling the value — not the value being one particular constant,
        // which is a question for the derivation and its fixture.
        let jd = output["julian_day"].as_f64().unwrap();
        let ayan = output["true_ayanamsha_value"].as_f64().unwrap();
        let reference = vedaksha_astro::sidereal::true_ayanamsha_value(
            vedaksha_astro::sidereal::Ayanamsha::IndianOfficial,
            jd,
        );
        assert!(
            (ayan - reference).abs() < 1e-6,
            "served ayanamsha {ayan}° != engine reference {reference}° at jd {jd}"
        );
        // Degeneracy guard: a near-zero ayanamsha would make the sidereal
        // assertions elsewhere in this suite vacuous.
        assert!(
            reference > 20.0,
            "reference ayanamsha {reference}° is degenerate — a sidereal chart \
             could not be distinguished from a tropical one"
        );
    }

    /// A **served** sidereal request must produce a **sidereal** chart —
    /// the `vedaksha-wasm` twin of
    /// `vedaksha-mcp/tests/invariants.rs::served_sidereal_request_yields_a_sidereal_chart`.
    ///
    /// This surface exposes exactly the same chart path as the MCP handler
    /// (`compute_chart` fed a UT1 RAMC and a `ChartConfig`), so it inherits
    /// the same gap: nothing checked that the caller's `ayanamsha` string
    /// reached the config. `compute_natal_chart_inner_known_chart` above looks
    /// like it covers this and does not — `true_ayanamsha_value` is serialised from
    /// `ayanamsha_system` directly, on a separate line from the `ChartConfig`,
    /// so forcing `ayanamsha: Some(Ayanamsha::Tropical)` into the config
    /// leaves that assertion reading a healthy sidereal offset while every longitude
    /// in the chart is tropical.
    ///
    /// # The property
    ///
    /// Two charts at the same instant, observer and house system, differing
    /// only in the `ayanamsha` field:
    ///
    /// ```text
    /// sidereal_x = normalize(tropical_x − true_ayanamsha_value(Lahiri, jd))
    /// ```
    ///
    /// for `asc`, `mc`, all twelve cusps and every planet longitude. No
    /// external oracle — the right-hand side comes from the same public
    /// `true_ayanamsha_value` a caller would use, and the identity is the
    /// definition of a sidereal frame.
    ///
    /// # Derivation
    ///
    /// 2000-01-01 00:00 UTC is `calendar_to_jd(2000, 1, 1.0)` = 2451544.5, so
    /// this is the same instant and observer as the MCP twin and must produce
    /// the same numbers:
    ///
    /// - `true_ayanamsha_value(Lahiri, 2451544.5)` = <ayanamsha>°
    /// - tropical `asc` = 255.288134034110612°, sidereal `asc` = 231.434931337870211°
    /// - tropical − <ayanamsha> = sidereal
    ///
    /// Tolerance 1e-9° is a floating-point allowance: the observed residual is
    /// below 1e-13°, and the failure it must catch is the full ayanamsha.
    ///
    /// # Mutation, measured
    ///
    /// Forcing `ayanamsha: Some(vedaksha_astro::sidereal::Ayanamsha::Tropical)`
    /// into the `ChartConfig` collapses the measured offset from
    /// <ayanamsha>° to 0° and fails this test on `asc`, `mc`, all twelve
    /// cusps and every planet — while `compute_natal_chart_inner_known_chart`
    /// stays green.
    #[test]
    fn served_sidereal_request_yields_a_sidereal_chart() {
        use vedaksha_astro::sidereal::{Ayanamsha, true_ayanamsha_value};
        use vedaksha_math::angle::normalize_degrees;

        let served = |ayanamsha: &str| -> serde_json::Value {
            let input = NatalChartInput {
                year: 2000,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
                latitude: 28.6139,
                longitude: 77.209,
                ayanamsha: ayanamsha.to_string(),
                house_system: "Placidus".to_string(),
                bodies: default_bodies(),
            };
            let json = compute_natal_chart_inner(input)
                .unwrap_or_else(|e| panic!("compute_natal_chart_inner({ayanamsha}) failed: {e}"));
            serde_json::from_str(&json).unwrap()
        };

        let trop = served("Tropical");
        let sid = served("Lahiri");

        let jd = trop["julian_day"].as_f64().expect("julian_day missing");
        assert!(
            (jd - 2_451_544.5).abs() < 1e-9,
            "expected calendar_to_jd(2000, 1, 1.0) = 2451544.5, got {jd}"
        );
        assert!(
            (sid["julian_day"].as_f64().unwrap() - jd).abs() < 1e-9,
            "the two charts must be at the same instant"
        );

        // Guard: a degenerate ayanamsha makes every assertion below vacuous.
        let ayan = true_ayanamsha_value(Ayanamsha::IndianOfficial, jd);
        assert!(
            ayan > 20.0,
            "true_ayanamsha_value(Lahiri, {jd}) = {ayan}°, expected the full Lahiri offset. With a \
             near-zero ayanamsha this test cannot tell a sidereal chart from a \
             tropical one."
        );

        // Signed shortest separation, so the 0°/360° wrap cannot mask a
        // failure or manufacture one.
        let sep = |a: f64, b: f64| -> f64 {
            let d = normalize_degrees(a - b);
            if d > 180.0 { d - 360.0 } else { d }
        };
        const TOL: f64 = 1e-9;

        let mut angles: Vec<(String, f64, f64)> = vec![
            (
                "asc".to_string(),
                trop["houses"]["asc"].as_f64().expect("houses.asc missing"),
                sid["houses"]["asc"].as_f64().expect("houses.asc missing"),
            ),
            (
                "mc".to_string(),
                trop["houses"]["mc"].as_f64().expect("houses.mc missing"),
                sid["houses"]["mc"].as_f64().expect("houses.mc missing"),
            ),
        ];
        for i in 0..12 {
            angles.push((
                format!("cusp {}", i + 1),
                trop["houses"]["cusps"][i]
                    .as_f64()
                    .unwrap_or_else(|| panic!("houses.cusps[{i}] missing")),
                sid["houses"]["cusps"][i]
                    .as_f64()
                    .unwrap_or_else(|| panic!("houses.cusps[{i}] missing")),
            ));
        }

        for (label, t, s) in &angles {
            let offset = sep(*t, *s);
            assert!(
                (offset - ayan).abs() < TOL,
                "served {label}: tropical {t}°, sidereal {s}° — offset {offset}°, \
                 expected the ayanamsha {ayan}° (±{TOL}). An offset of 0° means \
                 the requested ayanamsha never reached the ChartConfig and the \
                 caller was served a tropical chart under a sidereal label."
            );
        }

        let tp = trop["planets"].as_array().expect("planets missing");
        let sp = sid["planets"].as_array().expect("planets missing");
        assert_eq!(tp.len(), sp.len());
        assert_eq!(tp.len(), 9, "expected the 9 default Jyotish bodies");
        for (t, s) in tp.iter().zip(sp.iter()) {
            let name = t["name"].as_str().unwrap_or("<unnamed>");
            let (tl, sl) = (
                t["longitude"].as_f64().expect("planet longitude missing"),
                s["longitude"].as_f64().expect("planet longitude missing"),
            );
            let offset = sep(tl, sl);
            assert!(
                (offset - ayan).abs() < TOL,
                "served planet {name}: tropical {tl}°, sidereal {sl}° — offset \
                 {offset}°, expected the ayanamsha {ayan}° (±{TOL})"
            );
            assert_eq!(
                t["house"], s["house"],
                "served planet {name} changed house between frames — a uniform \
                 rotation of the zodiac cannot move a planet between houses"
            );
        }

        // Secondary, deliberately last: the frame the chart *reports*. Weaker
        // than the arithmetic above, so it runs only after the numbers have
        // already proved the frame.
        assert_eq!(
            trop["config_summary"].as_str().unwrap(),
            "Houses: Placidus, Zodiac: Tropical, Rulership: Traditional"
        );
        assert_eq!(
            sid["config_summary"].as_str().unwrap(),
            "Houses: Placidus, Zodiac: IndianOfficial, Rulership: Traditional",
            "the served chart reports a frame other than the one requested"
        );
    }

    #[test]
    fn compute_natal_chart_inner_defaults() {
        let input = NatalChartInput {
            year: 1990,
            month: 6,
            day: 15,
            hour: 10,
            minute: 30,
            second: 0,
            latitude: 51.5074,
            longitude: -0.1278,
            ayanamsha: "Lahiri".to_string(),
            house_system: "Placidus".to_string(),
            bodies: vec![],
        };
        let result = compute_natal_chart_inner(input);
        assert!(result.is_ok());
        let output: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert_eq!(output["planets"].as_array().unwrap().len(), 9);
    }

    #[test]
    fn compute_natal_chart_inner_error_cases() {
        let input = NatalChartInput {
            year: 2000,
            month: 1,
            day: 1,
            hour: 12,
            minute: 0,
            second: 0,
            latitude: 28.0,
            longitude: 77.0,
            ayanamsha: "FooBar".to_string(),
            house_system: "Placidus".to_string(),
            bodies: vec!["Sun".into()],
        };
        assert!(compute_natal_chart_inner(input).is_err());

        let input = NatalChartInput {
            year: 2000,
            month: 1,
            day: 1,
            hour: 12,
            minute: 0,
            second: 0,
            latitude: 28.0,
            longitude: 77.0,
            ayanamsha: "Lahiri".to_string(),
            house_system: "Topocentric".to_string(),
            bodies: vec!["Sun".into()],
        };
        assert!(compute_natal_chart_inner(input).is_err());
    }

    #[test]
    fn unknown_house_system_errors() {
        assert!(house_system_from_str("geocentric").is_err());
        assert!(house_system_from_str("").is_err());
        assert!(house_system_from_str("topocentric").is_err());
    }

    #[test]
    fn unknown_language_errors() {
        assert!(language_from_str("fr").is_err());
        assert!(language_from_str("").is_err());
        assert!(language_from_str("japanese").is_err());
    }

    mod shadbala_tests {
        use super::*;

        const INPUT: &str = r#"{
            "julian_day": 2461338.0, "latitude": 13.08, "longitude": 80.27,
            "ayanamsha": "IndianOfficial", "tz_offset_minutes": 330
        }"#;

        #[test]
        fn compute_shadbala_serves_seven_grahas_with_every_part() {
            let out: serde_json::Value =
                serde_json::from_str(&compute_shadbala_inner(INPUT).unwrap()).unwrap();
            let planets = out["planets"].as_array().unwrap();
            assert_eq!(planets.len(), 7);
            assert_eq!(planets[0]["planet"], "Sun");
            assert_eq!(planets[6]["planet"], "Saturn");
            for p in planets {
                let f = |v: &serde_json::Value| v.as_f64().unwrap();
                let sthana: f64 = ["uccha", "saptavargaja", "ojhayugma", "kendradi", "drekkana"]
                    .iter()
                    .map(|k| f(&p["sthana"][*k]))
                    .sum();
                let kala: f64 = [
                    "nathonnata",
                    "paksha",
                    "tribhaga",
                    "abda",
                    "masa",
                    "vara",
                    "hora",
                    "ayana",
                    "yuddha",
                ]
                .iter()
                .map(|k| f(&p["kala"][*k]))
                .sum();
                assert!((f(&p["sthana"]["total"]) - sthana).abs() < 1e-9);
                assert!((f(&p["kala"]["total"]) - kala).abs() < 1e-9);
                let total = sthana
                    + f(&p["dig_bala"])
                    + kala
                    + f(&p["cheshta_bala"])
                    + f(&p["naisargika_bala"])
                    + f(&p["drik_bala"]);
                assert!((f(&p["total"]) - total).abs() < 1e-9, "{}", p["planet"]);
                assert!(p["motion"]["state"].is_string());
                let (ishta, kashta) = (f(&p["ishta_phala"]), f(&p["kashta_phala"]));
                assert!((ishta + kashta - 60.0).abs() < 1e-9);
            }
            assert!(out["moment"]["jd_sunrise"].as_f64().unwrap() < 2_461_338.0);
        }

        /// The refusal a `tools/call` response carries, if any. Since 11.1.0
        /// a tool that refuses answers with a result marked `isError` whose
        /// text is the error as JSON; a JSON-RPC `error` would mean the call
        /// never reached the tool, which none of these tests expect.
        fn tool_refusal(response: &serde_json::Value) -> Option<serde_json::Value> {
            assert!(response["error"].is_null(), "protocol error: {response}");
            if response["result"]["isError"] != true {
                return None;
            }
            let text = response["result"]["content"][0]["text"].as_str().unwrap();
            Some(serde_json::from_str(text).unwrap())
        }

        /// Shadbala is defined on sidereal positions: `Tropical` (under either
        /// spelling) is refused in the MCP tool's words, and every sidereal
        /// system is not.
        #[test]
        fn compute_shadbala_refuses_the_tropical_ayanamsha_as_the_mcp_tool_does() {
            for name in ["Tropical", "tropical", "None"] {
                let mut a: serde_json::Value = serde_json::from_str(INPUT).unwrap();
                a["ayanamsha"] = name.into();
                let wasm = compute_shadbala_inner(&a.to_string()).unwrap_err();

                let server = vedaksha_mcp::server::McpServer::new();
                let request = serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": "compute_shadbala", "arguments": a }
                });
                let response: serde_json::Value =
                    serde_json::from_str(&server.handle_request(&request.to_string())).unwrap();
                let refusal = tool_refusal(&response).expect("MCP accepted Tropical");
                assert_eq!(refusal["error_code"], "INVALID_PARAMETER");
                assert_eq!(
                    refusal["message"].as_str().unwrap(),
                    wasm,
                    "{name}: the surfaces refuse in different words"
                );
                assert!(wasm.contains("sidereal"), "{wasm}");
            }
            assert!(compute_shadbala_inner(INPUT).is_ok());
        }

        /// One input, both surfaces: the same verdict, and for a refusal the
        /// same words. Several inputs are wrong twice over, so the order of
        /// the checks is held as well as each message.
        #[test]
        fn refuses_what_the_mcp_tool_refuses_in_its_words() {
            let server = vedaksha_mcp::server::McpServer::new();
            let with = |pairs: &[(&str, serde_json::Value)]| {
                let mut a: serde_json::Value = serde_json::from_str(INPUT).unwrap();
                for (k, v) in pairs {
                    if v.is_null() {
                        a.as_object_mut().unwrap().remove(*k);
                    } else {
                        a[*k] = v.clone();
                    }
                }
                a
            };
            let cases: Vec<serde_json::Value> = vec![
                with(&[]),
                with(&[("ayanamsha", "Tropical".into()), ("latitude", 95.0.into())]),
                with(&[("ayanamsha", "Nonsense".into()), ("latitude", 95.0.into())]),
                with(&[("ayanamsha", "Nonsense".into())]),
                with(&[
                    ("ayanamsha", "Nonsense".into()),
                    ("house_system", "X".into()),
                ]),
                with(&[("house_system", "X".into())]),
                with(&[("house_system", "whole_sign".into())]),
                with(&[("latitude", 95.0.into()), ("longitude", 200.0.into())]),
                with(&[("longitude", 200.0.into())]),
                with(&[("julian_day", 1.0.into()), ("latitude", 95.0.into())]),
                with(&[("elevation_m", 9001.0.into())]),
                with(&[
                    ("elevation_m", 9001.0.into()),
                    ("tz_offset_minutes", 900.into()),
                ]),
                with(&[("tz_offset_minutes", 900.into())]),
                with(&[("latitude", 89.9.into())]),
                with(&[("latitude", serde_json::Value::Null)]),
                with(&[("planets", serde_json::json!([]))]),
                with(&[("latitude", "north".into())]),
            ];
            let mut refusals = 0;
            for a in cases {
                let wasm = compute_shadbala_inner(&a.to_string());
                let request = serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": "compute_shadbala", "arguments": a }
                });
                let response: serde_json::Value =
                    serde_json::from_str(&server.handle_request(&request.to_string())).unwrap();
                let refusal = tool_refusal(&response);
                match wasm {
                    Ok(_) => assert!(refusal.is_none(), "{a}: MCP refused {response}"),
                    Err(e) => {
                        refusals += 1;
                        let refusal = refusal.unwrap_or_else(|| panic!("{a}: MCP accepted"));
                        assert_eq!(
                            refusal["message"].as_str(),
                            Some(e.as_str()),
                            "{a}: the surfaces refuse differently"
                        );
                    }
                }
            }
            assert!(refusals >= 14, "only {refusals} refusals exercised");
        }

        #[test]
        fn compute_shadbala_accepts_the_julian_days_the_mcp_tool_accepts() {
            // The analytical provider spans far wider than the tool's range,
            // so a day just outside it is where the two surfaces could part.
            let server = vedaksha_mcp::server::McpServer::new();
            for jd in [
                dasha::JD_MIN - 1.0,
                dasha::JD_MIN,
                dasha::JD_MAX,
                dasha::JD_MAX + 1.0,
            ] {
                let mut a: serde_json::Value = serde_json::from_str(INPUT).unwrap();
                a["julian_day"] = jd.into();
                let wasm = compute_shadbala_inner(&a.to_string());
                let request = serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": "compute_shadbala", "arguments": a }
                });
                let response: serde_json::Value =
                    serde_json::from_str(&server.handle_request(&request.to_string())).unwrap();
                let refusal = tool_refusal(&response);
                match wasm {
                    Ok(_) => assert!(refusal.is_none(), "{jd}: MCP refused {response}"),
                    Err(e) => {
                        let refusal = refusal.unwrap_or_else(|| panic!("{jd}: MCP accepted"));
                        assert_eq!(refusal["error_code"], "DATE_OUT_OF_RANGE");
                        assert_eq!(refusal["message"].as_str().unwrap(), e, "{jd}");
                    }
                }
            }
            let mut a: serde_json::Value = serde_json::from_str(INPUT).unwrap();
            a["julian_day"] = (dasha::JD_MIN - 1.0).into();
            assert!(compute_shadbala_inner(&a.to_string()).is_err());
        }

        #[test]
        fn compute_shadbala_refuses_the_earlier_shape_and_bad_input() {
            // The earlier planets-and-flags input.
            let old = r#"{"planets": [], "is_daytime": true}"#;
            let e = compute_shadbala_inner(old).unwrap_err();
            assert!(e.contains("unknown field"), "{e}");
            let with = |k: &str, v: serde_json::Value| {
                let mut a: serde_json::Value = serde_json::from_str(INPUT).unwrap();
                a[k] = v;
                compute_shadbala_inner(&a.to_string()).unwrap_err()
            };
            assert!(with("latitude", 95.0.into()).contains("Latitude"));
            assert!(with("longitude", 181.0.into()).contains("Longitude"));
            assert!(with("elevation_m", 1e9.into()).contains("elevation_m"));
            assert!(with("tz_offset_minutes", 900.into()).contains("tz_offset_minutes"));
            assert!(with("julian_day", 1.0.into()).contains("Julian Day"));
            assert!(with("house_system", "Nonsense".into()).contains("Nonsense"));
            assert!(with("ayanamsha", "NoSuchSystem".into()).contains("NoSuchSystem"));
            // The ayanamsha is required.
            let missing = r#"{"julian_day": 2461338.0, "latitude": 13.08, "longitude": 80.27}"#;
            assert!(
                compute_shadbala_inner(missing)
                    .unwrap_err()
                    .contains("ayanamsha")
            );
            // The polar day: no sunset, no Hindu day.
            let polar = r#"{"julian_day": 2459016.0, "latitude": 78.22, "longitude": 15.65,
                            "ayanamsha": "IndianOfficial"}"#;
            assert!(compute_shadbala_inner(polar).unwrap_err().contains("polar"));
        }
    }
}

#[cfg(test)]
mod karaka_tests {
    #[test]
    fn compute_karakas_7_scheme_returns_json_array() {
        let positions = r#"{"Sun":25.0,"Moon":20.0,"Mars":15.0,"Mercury":10.0,"Jupiter":5.0,"Venus":2.0,"Saturn":1.0}"#;
        let result = super::compute_karakas_inner(positions, "7").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert!(parsed.is_array());
        let arr = parsed.as_array().unwrap();
        assert_eq!(arr.len(), 7);
        assert_eq!(arr[0]["karaka"].as_str().unwrap(), "Atmakaraka");
        assert_eq!(arr[0]["planet"].as_str().unwrap(), "Sun");
    }

    #[test]
    fn compute_karakas_8_scheme_returns_eight_items() {
        let positions = r#"{"Sun":25.0,"Moon":20.0,"Mars":15.0,"Mercury":10.0,"Jupiter":5.0,"Venus":2.0,"Saturn":1.0,"Rahu":310.0}"#;
        let result = super::compute_karakas_inner(positions, "8").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 8);
    }

    #[test]
    fn compute_karakas_rejects_missing_planet() {
        // Moon is missing
        let positions =
            r#"{"Sun":25.0,"Mars":15.0,"Mercury":10.0,"Jupiter":5.0,"Venus":2.0,"Saturn":1.0}"#;
        assert!(super::compute_karakas_inner(positions, "7").is_err());
    }
}

/// Compute the panchanga — the five limbs of the Vedic almanac — for an instant.
///
/// # Arguments
/// * `jd` — Julian Day (UT) of the instant
/// * `sun` — Sun's sidereal longitude in degrees [0, 360)
/// * `moon` — Moon's sidereal longitude in degrees [0, 360)
/// * `latitude` — Observer latitude in degrees [-90, 90]. Required — the vara
///   is reckoned from local sunrise, so it depends on the observer, not `jd`
///   alone.
/// * `longitude` — Observer longitude in degrees [-180, 180], east positive
/// * `elevation_m` — Observer elevation above sea level in metres, in
///   [−500, 9000] (default the caller's own 0.0 for sea level). Lowers the
///   horizon by the dip and so moves sunrise — at 3650 m (Lhasa) 9.2 minutes
///   earlier, measured — which can change the vara itself, not merely refine
///   the Kalam windows.
/// * `tz_offset_minutes` — Offset of the observer's civil clock from UT, in
///   minutes, in [−720, 840] (UTC−12:00 to UTC+14:00); used only to name the
///   vara's weekday
///
/// # Returns
/// JSON string with tithi, vara (weekday reckoned from local sunrise, with
/// its lord and the Rahu and Gulika Kalam windows as Julian Days),
/// nakshatra, yoga and karana.
///
/// `vara.from_sunrise` reports HOW the weekday was reckoned. `true` means it
/// came from an actual local sunrise — the Vedic definition. `false` means no
/// sunrise exists to reckon from (the polar day or polar night, above about
/// ±66.5° latitude, or an ephemeris the engine could not evaluate) and the
/// value is the observer's local **civil** weekday, emitted as a documented
/// fallback. Those are different quantities, and a caller presenting a vara at
/// high latitude must check this flag: an unflagged civil weekday is exactly
/// the defect the sunrise reckoning exists to fix.
///
/// `vara.rahu_kalam == null` is NOT the same signal. The Kalam windows are
/// also null when a sunrise WAS found but the following sunset was not, where
/// `from_sunrise` is still `true`.
///
/// The key is spelled and positioned identically in `vedaksha-mcp`'s
/// `compute_panchanga`; the two surfaces are compared by exact JSON equality.
///
/// # Errors
/// Returns [`JsError`] when a longitude is outside [0, 360), `jd` is not
/// finite, an observer coordinate is out of range or non-finite,
/// `elevation_m` is outside [−500, 9000], or `tz_offset_minutes` is outside
/// [−720, 840].
#[wasm_bindgen]
pub fn compute_panchanga(
    jd: f64,
    sun: f64,
    moon: f64,
    latitude: f64,
    longitude: f64,
    elevation_m: f64,
    tz_offset_minutes: i32,
) -> Result<String, JsError> {
    compute_panchanga_inner(
        jd,
        sun,
        moon,
        latitude,
        longitude,
        elevation_m,
        tz_offset_minutes,
    )
    .map_err(|e| JsError::new(&e))
}

fn compute_panchanga_inner(
    jd: f64,
    sun: f64,
    moon: f64,
    latitude: f64,
    longitude: f64,
    elevation_m: f64,
    tz_offset_minutes: i32,
) -> Result<String, String> {
    use vedaksha_astro::riseset::sun_equatorial_deg;
    use vedaksha_ephem_core::analytical::AnalyticalProvider;
    use vedaksha_ephem_core::jpl::EphemerisProvider as _;
    use vedaksha_vedic::muhurta::{Paksha, Weekday, compute_tithi};
    use vedaksha_vedic::nakshatra::Nakshatra;
    use vedaksha_vedic::panchanga::{compute_karana, compute_panchanga_yoga};

    // Range-checked, not merely finite, to match the MCP surface's
    // `validation::validate_jd`. Without this the two surfaces disagree on the
    // same input: MCP rejects an out-of-range Julian Day outright, while here
    // the ephemeris returns `DateOutOfRange`, `sun_equatorial_deg` swallows it
    // to `None`, and the vara silently falls back to the local civil weekday —
    // reported as `from_sunrise: false`, which would then mean either "polar
    // day or night" or "this date is outside the ephemeris", two very different
    // things a caller cannot tell apart.
    let (jd_min, jd_max) = AnalyticalProvider.time_range();
    if !jd.is_finite() || jd < jd_min || jd > jd_max {
        return Err(format!(
            "jd must be a finite Julian Day in [{jd_min:.1}, {jd_max:.1}]"
        ));
    }
    for (name, lon) in [("sun", sun), ("moon", moon)] {
        if !lon.is_finite() || !(0.0..360.0).contains(&lon) {
            return Err(format!("{name} must be a finite number in [0, 360)"));
        }
    }
    if !latitude.is_finite() || !(-90.0..=90.0).contains(&latitude) {
        return Err("latitude must be a finite number in [-90, 90]".to_string());
    }
    if !longitude.is_finite() || !(-180.0..=180.0).contains(&longitude) {
        return Err("longitude must be a finite number in [-180, 180]".to_string());
    }
    // Bounds, not just finiteness — and the SAME bounds `vedaksha-mcp`'s
    // `validation::validate_elevation_m` applies (−500 m, below the Dead Sea
    // shore, to 9000 m, above Everest). An absurd finite value such as 1e9
    // would otherwise be accepted and produce a horizon dip of −926°, a
    // sunrise search that can never find a crossing, reported as a
    // polar-style fallback rather than as the bad input it is.
    if !elevation_m.is_finite() || !(-500.0..=9000.0).contains(&elevation_m) {
        return Err(
            "elevation_m must be a finite number of metres above sea level in [-500, 9000]"
                .to_string(),
        );
    }
    // `tz_offset_minutes` is validated here against the same bound
    // `vedaksha-mcp`'s `compute_panchanga::validate` applies via
    // `validation::validate_tz_offset_minutes` (−720..=840): one engine, one
    // contract. (Until this fix, `vedaksha-mcp`'s `search_muhurta` called
    // that validator but `compute_panchanga` did not — so the wasm caller
    // and the MCP `compute_panchanga` caller disagreed; `search_muhurta`
    // was never the mismatched one.) Real UTC offsets run from −12:00
    // (Baker Island) to +14:00 (Kiribati's Line Islands); anything outside
    // that names no real observer's civil clock.
    if !(-720..=840).contains(&tz_offset_minutes) {
        return Err(
            "tz_offset_minutes must be between -720 and 840 (UTC-12:00 to UTC+14:00)".to_string(),
        );
    }

    let tithi = compute_tithi(moon, sun);
    // `AnalyticalProvider` as a plain local, matching the pattern used in
    // `vedaksha-mcp/src/server.rs::call_compute_panchanga`.
    let provider = AnalyticalProvider;
    let sun_eq = |j: f64| sun_equatorial_deg(&provider, j);
    // ONE sunrise scan for both the vara and the kalam windows — mirrors the
    // MCP handler exactly: `kalam_windows` returns the vara it derived
    // internally, so there is no second, separate `vara_at` call here
    // re-running the same day scan a second time.
    let reckoning = vedaksha_vedic::muhurta::kalam_windows(
        jd,
        latitude,
        longitude,
        elevation_m,
        tz_offset_minutes,
        &sun_eq,
    );
    let (weekday, kalams) = (reckoning.vara, reckoning.windows);
    let nakshatra = Nakshatra::from_longitude(moon);
    let pada = Nakshatra::pada_from_longitude(moon);
    let yoga = compute_panchanga_yoga(sun, moon);
    let karana = compute_karana(moon, sun);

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

    let out = serde_json::json!({
        "tithi": {
            "number": tithi.number,
            "name": tithi.name,
            "paksha": paksha,
            "lord": tithi.lord(),
        },
        "vara": {
            "weekday": weekday_name,
            // Mirrors `vedaksha-mcp`'s `call_compute_panchanga` key for key:
            // `true` = reckoned from an actual local sunrise (a vara),
            // `false` = the civil-weekday fallback of the polar day/night,
            // which is a different quantity. The Python conformance harness
            // compares the two surfaces' JSON by exact equality, so the
            // spelling and the position of this key must not drift.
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
    });
    serde_json::to_string(&out).map_err(|e| format!("serialization failed: {e}"))
}

/// Compute graded graha drishti (Vedic sign aspects) for the nine grahas.
///
/// # Arguments
/// * `positions_json` — JSON object of graha name to sidereal longitude, e.g.
///   `{"sun":10.0,"moon":100.0,...}`. All nine grahas are required.
///
/// # Returns
/// JSON array of aspects with aspecting/aspected sign, strength and house distance.
///
/// # Errors
/// Returns [`JsError`] when the JSON is malformed or a graha is missing or out of range.
#[wasm_bindgen]
pub fn compute_drishti(positions_json: &str) -> Result<String, JsError> {
    compute_drishti_inner(positions_json).map_err(|e| JsError::new(&e))
}

fn compute_drishti_inner(positions_json: &str) -> Result<String, String> {
    use vedaksha_vedic::drishti::{AspectStrength, VedicPlanet, find_vedic_aspects};

    let pos: serde_json::Value =
        serde_json::from_str(positions_json).map_err(|e| format!("invalid positions JSON: {e}"))?;

    let get_sign = |key: &str| -> Result<u8, String> {
        let lon = pos
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| format!("missing or invalid field '{key}'"))?;
        if !lon.is_finite() || !(0.0..360.0).contains(&lon) {
            return Err(format!("{key} must be a finite number in [0, 360)"));
        }
        Ok(vedaksha_astro::dignity::sign_index(lon))
    };

    let placements = [
        (VedicPlanet::Sun, get_sign("sun")?),
        (VedicPlanet::Moon, get_sign("moon")?),
        (VedicPlanet::Mars, get_sign("mars")?),
        (VedicPlanet::Mercury, get_sign("mercury")?),
        (VedicPlanet::Jupiter, get_sign("jupiter")?),
        (VedicPlanet::Venus, get_sign("venus")?),
        (VedicPlanet::Saturn, get_sign("saturn")?),
        (VedicPlanet::Rahu, get_sign("rahu")?),
        (VedicPlanet::Ketu, get_sign("ketu")?),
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

    serde_json::to_string(&aspects).map_err(|e| format!("serialization failed: {e}"))
}

/// Compute the whole-sign bhava (house) chart from an ascendant.
///
/// # Arguments
/// * `ascendant` — sidereal longitude of the ascendant in degrees [0, 360)
/// * `planets_json` — JSON object of graha name to sidereal longitude, or `"{}"`
///   to omit placements
///
/// # Returns
/// JSON string with the lagna sign, the twelve bhavas with their
/// kendra/trikona/dusthana/upachaya classification, and any placed grahas.
///
/// # Errors
/// Returns [`JsError`] when the JSON is malformed or a longitude is out of range.
#[wasm_bindgen]
pub fn compute_bhavas(ascendant: f64, planets_json: &str) -> Result<String, JsError> {
    compute_bhavas_inner(ascendant, planets_json).map_err(|e| JsError::new(&e))
}

fn compute_bhavas_inner(ascendant: f64, planets_json: &str) -> Result<String, String> {
    use vedaksha_vedic::bhava::{
        compute_bhavas, is_dusthana, is_kendra, is_trikona, is_upachaya, planet_bhava,
    };

    if !ascendant.is_finite() || !(0.0..360.0).contains(&ascendant) {
        return Err("ascendant must be a finite number in [0, 360)".to_string());
    }
    let supplied: serde_json::Value =
        serde_json::from_str(planets_json).map_err(|e| format!("invalid planets JSON: {e}"))?;
    let serde_json::Value::Object(supplied) = supplied else {
        return Err(
            "planets must be a JSON object mapping each graha name to its longitude".to_string(),
        );
    };

    let chart = compute_bhavas(ascendant);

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

    let mut placements = Vec::new();
    for (name, value) in &supplied {
        let lon = value
            .as_f64()
            .ok_or_else(|| format!("longitude for '{name}' must be a number"))?;
        if !lon.is_finite() || !(0.0..360.0).contains(&lon) {
            return Err(format!(
                "longitude for '{name}' must be a finite number in [0, 360)"
            ));
        }
        let sign = vedaksha_astro::dignity::sign_index(lon);
        placements.push(serde_json::json!({
            "planet": name,
            "sign": sign,
            "bhava": planet_bhava(sign, &chart),
        }));
    }

    let out = serde_json::json!({
        "lagna_sign": chart.lagna_sign,
        "houses": houses,
        "planets": placements,
    });
    serde_json::to_string(&out).map_err(|e| format!("serialization failed: {e}"))
}

/// Widest orb multiplier [`compute_synastry`] accepts.
///
/// Mirrors `vedaksha_mcp::tools::compute_synastry::MAX_ORB_FACTOR`, and is
/// derived the same way: at 5.0 the five major windows — half-widths 40°
/// (conjunction/trine/opposition), 35° (square) and 30° (sextile) — already
/// cover [0, 180] in full, so every pair aspects every pair and the answer
/// carries no information.
const MAX_SYNASTRY_ORB_FACTOR: f64 = 5.0;

/// Parse a `{"name": longitude}` map, rejecting non-finite or out-of-range
/// values. Returns the entries in sorted-name order, matching the MCP
/// surface's `BTreeMap` iteration.
fn parse_longitude_map(
    param: &str,
    json: &str,
) -> Result<std::collections::BTreeMap<String, f64>, String> {
    let map: std::collections::BTreeMap<String, f64> =
        serde_json::from_str(json).map_err(|e| format!("invalid {param} JSON: {e}"))?;
    if map.is_empty() {
        return Err(format!(
            "{param} must contain at least one graha name to longitude entry"
        ));
    }
    for (name, lon) in &map {
        if !lon.is_finite() || !(0.0..360.0).contains(lon) {
            return Err(format!(
                "longitude for '{name}' in {param} must be a finite number in [0, 360)"
            ));
        }
    }
    Ok(map)
}

/// Compute synastry — the aspects each graha in one chart makes to each graha
/// in another chart.
///
/// # Arguments
/// * `chart_a_json` — JSON object of graha name to sidereal longitude, e.g.
///   `{"Sun":10.0,"Moon":130.0}`
/// * `chart_b_json` — the same for the second chart; the names need not match
/// * `aspect_set` — `"major"` (five Ptolemaic aspects) or `"all"` (adds the
///   six minors)
/// * `orb_factor` — multiplier on the default Lilly orbs; must be greater than
///   0 and at most 5.0
///
/// # Returns
/// JSON array of aspects, each naming the graha on each side, the aspect type,
/// the orb in degrees and the strength (1.0 exact → 0.0 at the orb boundary).
///
/// # Errors
/// Returns [`JsError`] when either JSON is malformed, a chart is empty, a
/// longitude is out of range, `aspect_set` is unknown, or `orb_factor` is
/// outside its bounds.
#[wasm_bindgen]
pub fn compute_synastry(
    chart_a_json: &str,
    chart_b_json: &str,
    aspect_set: &str,
    orb_factor: f64,
) -> Result<String, JsError> {
    compute_synastry_inner(chart_a_json, chart_b_json, aspect_set, orb_factor)
        .map_err(|e| JsError::new(&e))
}

fn compute_synastry_inner(
    chart_a_json: &str,
    chart_b_json: &str,
    aspect_set: &str,
    orb_factor: f64,
) -> Result<String, String> {
    use vedaksha_astro::aspects::{AspectType, BodyPosition};
    use vedaksha_astro::synastry::find_synastry_aspects;

    let map_a = parse_longitude_map("chart_a", chart_a_json)?;
    let map_b = parse_longitude_map("chart_b", chart_b_json)?;

    let aspect_types: &'static [AspectType] = match aspect_set {
        "major" => AspectType::MAJOR,
        "all" => AspectType::ALL,
        other => {
            return Err(format!(
                "unknown aspect set '{other}'; expected 'major' or 'all'"
            ));
        }
    };

    if !orb_factor.is_finite() || orb_factor <= 0.0 || orb_factor > MAX_SYNASTRY_ORB_FACTOR {
        return Err(format!(
            "orb_factor must be a finite number greater than 0 and at most \
             {MAX_SYNASTRY_ORB_FACTOR}"
        ));
    }

    // Speed is never read by `find_synastry_aspects` — no applying/separating
    // determination is made for a cross-chart aspect — so 0.0 here is the
    // absence of a value, not an assumed one. Same as the MCP surface.
    let names_a: Vec<&str> = map_a.keys().map(String::as_str).collect();
    let names_b: Vec<&str> = map_b.keys().map(String::as_str).collect();
    let chart_a: Vec<BodyPosition> = map_a
        .values()
        .map(|&longitude| BodyPosition {
            longitude,
            speed: 0.0,
        })
        .collect();
    let chart_b: Vec<BodyPosition> = map_b
        .values()
        .map(|&longitude| BodyPosition {
            longitude,
            speed: 0.0,
        })
        .collect();

    let aspects: Vec<serde_json::Value> =
        find_synastry_aspects(&chart_a, &chart_b, aspect_types, orb_factor)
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

    serde_json::to_string(&aspects).map_err(|e| format!("serialization failed: {e}"))
}

/// One graha's position in a chart handed to [`compute_composite`].
#[derive(serde::Deserialize)]
struct CompositeBodyInput {
    longitude: f64,
    #[serde(default)]
    speed: f64,
}

fn parse_position_map(
    param: &str,
    json: &str,
) -> Result<std::collections::BTreeMap<String, CompositeBodyInput>, String> {
    let map: std::collections::BTreeMap<String, CompositeBodyInput> =
        serde_json::from_str(json).map_err(|e| format!("invalid {param} JSON: {e}"))?;
    if map.is_empty() {
        return Err(format!(
            "{param} must contain at least one graha name to position entry"
        ));
    }
    for (name, body) in &map {
        if !body.longitude.is_finite() || !(0.0..360.0).contains(&body.longitude) {
            return Err(format!(
                "longitude for '{name}' in {param} must be a finite number in [0, 360)"
            ));
        }
        if !body.speed.is_finite() {
            return Err(format!(
                "speed for '{name}' in {param} must be a finite number"
            ));
        }
    }
    Ok(map)
}

/// Compute the midpoint composite chart of two charts.
///
/// # Arguments
/// * `chart_a_json` — JSON object of graha name to `{"longitude": …,
///   "speed": …}`, e.g. `{"Sun":{"longitude":350.0,"speed":1.0}}`. `speed` is
///   optional and defaults to 0.
/// * `chart_b_json` — the same for the second chart; it must carry exactly the
///   same graha names, since each graha is paired with its namesake
///
/// # Returns
/// JSON array of composite positions, each with the graha name, the
/// shorter-arc midpoint longitude and the mean of the two speeds.
///
/// # Errors
/// Returns [`JsError`] when either JSON is malformed, a chart is empty, a
/// longitude or speed is out of range, or the two charts do not carry the same
/// graha names. The name check is what keeps the engine's equal-length
/// assertion unreachable.
#[wasm_bindgen]
pub fn compute_composite(chart_a_json: &str, chart_b_json: &str) -> Result<String, JsError> {
    compute_composite_inner(chart_a_json, chart_b_json).map_err(|e| JsError::new(&e))
}

fn compute_composite_inner(chart_a_json: &str, chart_b_json: &str) -> Result<String, String> {
    use vedaksha_astro::composite::compute_composite;

    let map_a = parse_position_map("chart_a", chart_a_json)?;
    let map_b = parse_position_map("chart_b", chart_b_json)?;

    let only_a: Vec<&str> = map_a
        .keys()
        .filter(|k| !map_b.contains_key(*k))
        .map(String::as_str)
        .collect();
    let only_b: Vec<&str> = map_b
        .keys()
        .filter(|k| !map_a.contains_key(*k))
        .map(String::as_str)
        .collect();
    if !only_a.is_empty() || !only_b.is_empty() {
        return Err(format!(
            "the two charts must carry the same graha names; \
             only in chart_a: [{}]; only in chart_b: [{}]",
            only_a.join(", "),
            only_b.join(", ")
        ));
    }

    // Same keys + sorted BTreeMap iteration ⇒ index i names the same graha on
    // both sides and all four slices are equal-length, which is what the
    // engine's `assert_eq!` on the lengths demands.
    let names: Vec<&str> = map_a.keys().map(String::as_str).collect();
    let lons_a: Vec<f64> = map_a.values().map(|b| b.longitude).collect();
    let lons_b: Vec<f64> = map_b.values().map(|b| b.longitude).collect();
    let speeds_a: Vec<f64> = map_a.values().map(|b| b.speed).collect();
    let speeds_b: Vec<f64> = map_b.values().map(|b| b.speed).collect();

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

    serde_json::to_string(&positions).map_err(|e| format!("serialization failed: {e}"))
}

#[cfg(test)]
mod synastry_composite_tests {
    use super::{compute_composite_inner, compute_synastry_inner};

    const EPS: f64 = 1e-9;

    #[test]
    fn synastry_finds_an_exact_trine_and_names_both_sides() {
        // A.Sun 10°, B.Moon 130° → separation 120.0°, which is the trine angle
        // exactly, so orb = 0 and strength = 1 - 0/8 = 1.0.
        let out =
            compute_synastry_inner(r#"{"Sun":10.0}"#, r#"{"Moon":130.0}"#, "major", 1.0).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 1, "exactly one major aspect: {v}");
        assert_eq!(arr[0]["chart_a_planet"], "Sun");
        assert_eq!(arr[0]["chart_b_planet"], "Moon");
        assert_eq!(arr[0]["aspect_type"], "Trine");
        assert!(arr[0]["orb"].as_f64().unwrap().abs() < EPS);
        assert!((arr[0]["strength"].as_f64().unwrap() - 1.0).abs() < EPS);
    }

    #[test]
    fn synastry_rejects_bad_input() {
        assert!(compute_synastry_inner("not json", "{}", "major", 1.0).is_err());
        assert!(compute_synastry_inner(r#"{"Sun":10.0}"#, "{}", "major", 1.0).is_err());
        assert!(
            compute_synastry_inner(r#"{"Sun":360.0}"#, r#"{"Moon":1.0}"#, "major", 1.0).is_err()
        );
        assert!(
            compute_synastry_inner(r#"{"Sun":10.0}"#, r#"{"Moon":1.0}"#, "ptolemaic", 1.0).is_err()
        );
        assert!(
            compute_synastry_inner(r#"{"Sun":10.0}"#, r#"{"Moon":1.0}"#, "major", 0.0).is_err()
        );
        assert!(
            compute_synastry_inner(r#"{"Sun":10.0}"#, r#"{"Moon":1.0}"#, "major", 5.001).is_err()
        );
    }

    #[test]
    fn composite_takes_the_shorter_arc_and_means_the_speeds() {
        // 350° and 10°: diff = normalize(10 - 350) = 20 ≤ 180, so the midpoint
        // is normalize(350 + 10) = 0.0. Speeds 1.0 and 2.0 → 1.5.
        let out = compute_composite_inner(
            r#"{"Sun":{"longitude":350.0,"speed":1.0}}"#,
            r#"{"Sun":{"longitude":10.0,"speed":2.0}}"#,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["planet"], "Sun");
        assert!(arr[0]["longitude"].as_f64().unwrap().abs() < EPS);
        assert!((arr[0]["speed"].as_f64().unwrap() - 1.5).abs() < EPS);
    }

    #[test]
    fn composite_rejects_mismatched_names_instead_of_panicking() {
        // Different lengths — the case that trips the engine's assert_eq!.
        let err = compute_composite_inner(
            r#"{"Sun":{"longitude":10.0},"Moon":{"longitude":100.0}}"#,
            r#"{"Sun":{"longitude":20.0}}"#,
        )
        .unwrap_err();
        assert!(err.contains("Moon"), "error must name the graha: {err}");

        // Equal lengths, different names — the engine's assert would have
        // passed and it would silently have paired Moon with Mars.
        let err = compute_composite_inner(
            r#"{"Sun":{"longitude":10.0},"Moon":{"longitude":100.0}}"#,
            r#"{"Sun":{"longitude":20.0},"Mars":{"longitude":200.0}}"#,
        )
        .unwrap_err();
        assert!(err.contains("Moon") && err.contains("Mars"), "got: {err}");
    }

    #[test]
    fn composite_speed_defaults_to_zero() {
        let out = compute_composite_inner(
            r#"{"Sun":{"longitude":10.0}}"#,
            r#"{"Sun":{"longitude":30.0}}"#,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!((v[0]["longitude"].as_f64().unwrap() - 20.0).abs() < EPS);
        assert!(v[0]["speed"].as_f64().unwrap().abs() < EPS);
    }
}

#[cfg(test)]
mod combustion_tests {
    use super::*;

    #[test]
    fn compute_combustion_moon_combust() {
        let pos = r#"{"sun":0.0,"moon":5.0,"mars":100.0,"mercury":200.0,"jupiter":300.0,"venus":50.0,"saturn":150.0}"#;
        let retro = r"{}";
        let result = compute_combustion_inner(pos, retro).unwrap();
        let arr: serde_json::Value = serde_json::from_str(&result).unwrap();
        let moon = &arr[0];
        assert_eq!(moon["planet"], "Moon");
        assert_eq!(moon["state"], "Combust");
    }

    #[test]
    fn compute_combustion_moon_not_combust() {
        let pos = r#"{"sun":0.0,"moon":20.0,"mars":100.0,"mercury":200.0,"jupiter":300.0,"venus":50.0,"saturn":150.0}"#;
        let retro = r"{}";
        let result = compute_combustion_inner(pos, retro).unwrap();
        let arr: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(arr[0]["state"], "None");
    }

    #[test]
    fn compute_combustion_missing_field_errors() {
        let pos = r#"{"sun":0.0}"#;
        let retro = r"{}";
        assert!(compute_combustion_inner(pos, retro).is_err());
    }
}

#[cfg(test)]
mod ashtakavarga_tests {
    use super::*;

    #[test]
    fn compute_ashtakavarga_canonical_sun_total() {
        let input = r#"{"sun":3,"moon":7,"mars":1,"mercury":10,"jupiter":5,"venus":8,"saturn":11,"lagna":0}"#;
        let result = compute_ashtakavarga_inner(input).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let sun_total = v["tables"][0]["total"].as_u64().unwrap();
        assert_eq!(sun_total, 48, "Sun total must be 48");
    }

    #[test]
    fn compute_ashtakavarga_sarva_grand_total() {
        // Grand total = 48+49+39+54+56+52+39 = 337
        let input = r#"{"sun":3,"moon":7,"mars":1,"mercury":10,"jupiter":5,"venus":8,"saturn":11,"lagna":0}"#;
        let result = compute_ashtakavarga_inner(input).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let sarva = v["sarvashtakavarga"].as_array().unwrap();
        let total: u64 = sarva.iter().map(|x| x.as_u64().unwrap_or(0)).sum();
        assert_eq!(total, 337);
    }

    #[test]
    fn compute_ashtakavarga_missing_field_errors() {
        let input = r#"{"sun":0}"#;
        assert!(compute_ashtakavarga_inner(input).is_err());
    }
}

#[cfg(test)]
mod gochara_tests {
    use super::*;

    #[test]
    fn compute_gochara_returns_seven_entries() {
        let input = r#"{
            "sun":0,"moon":4,"mars":2,"mercury":6,"jupiter":8,"venus":10,"saturn":6,
            "natal_reference_sign":0
        }"#;
        let result = compute_gochara_inner(input).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let entries = v["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 7);
    }

    #[test]
    fn compute_gochara_parashari_school_strips_sun_moon_vedha() {
        // Reference sign 0; Moon at sign 0 (1st house, vedha 5);
        // Sun at sign 4 (5th house) — geometric mutual vedha pair.
        let input = r#"{
            "sun":4,"moon":0,"mars":1,"mercury":2,"jupiter":3,"venus":5,"saturn":6,
            "natal_reference_sign":0,
            "school":"Parashari"
        }"#;
        let result = compute_gochara_inner(input).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let moon = v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["graha"] == "Moon")
            .unwrap();
        let candidates = moon["vedha_candidates"].as_array().unwrap();
        for c in candidates {
            assert_ne!(c.as_str().unwrap(), "Sun");
        }
    }

    #[test]
    fn compute_gochara_rejects_bad_sign() {
        let input = r#"{
            "sun":12,"moon":0,"mars":0,"mercury":0,"jupiter":0,"venus":0,"saturn":0,
            "natal_reference_sign":0
        }"#;
        assert!(compute_gochara_inner(input).is_err());
    }
}

#[cfg(test)]
mod panchanga_drishti_bhava_tests {
    use super::*;

    // Chennai coordinates (13.08N, 80.27E) matching the MCP `compute_panchanga`
    // test fixture at
    // `crates/vedaksha-mcp/src/tools/compute_panchanga.rs::valid_input`.
    // The `sun`/`moon` sidereal longitudes below (280.0, 223.3238) match
    // `compute_panchanga_inner_j2000_is_saturday`'s existing fixture.

    #[test]
    fn compute_panchanga_inner_j2000_is_saturday() {
        let out =
            compute_panchanga_inner(2_451_545.0, 280.0, 223.3238, 13.08, 80.27, 0.0, 330).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["vara"]["weekday"], "Saturday");
        assert_eq!(v["vara"]["lord"], "Saturn");
        assert_eq!(v["nakshatra"]["name"], "Anuradha");
        assert_eq!(v["tithi"]["paksha"], "Krishna");
        // Rahu/Gulika Kalam must be present as real time windows, not just
        // the slot number.
        assert!(v["vara"]["rahu_kalam"]["start_jd"].is_number());
        assert!(v["vara"]["rahu_kalam"]["end_jd"].is_number());
        assert!(v["vara"]["gulika_kalam"]["start_jd"].is_number());
        assert!(v["vara"]["gulika_kalam"]["end_jd"].is_number());
    }

    /// Pins the vara to a real sunrise-based derivation, not the naive
    /// UT-civil-day weekday — this is the MUTATION-CHECK for "revert vara to
    /// `ut_weekday_from_jd(jd)`".
    ///
    /// All figures below were confirmed by direct call to
    /// `compute_panchanga_inner` (release build; see the task-5 derivation
    /// run), not hand-derived — the same methodology
    /// `vedaksha-vedic::muhurta`'s own tests use (e.g.
    /// `kalam_windows_selects_the_elevation_aware_vara_not_the_sea_level_one`).
    ///
    /// At `jd = 2_451_545.5` (2000-01-02 00:00 UT), Chennai (13.08N, 80.27E),
    /// elevation 0, `tz_offset_minutes = 330` (IST):
    /// - `ut_weekday_from_jd(jd)` = Sunday (the naive UT-civil-day answer —
    ///   `jd`'s fractional part is exactly 0.5, i.e. UT midnight, so the
    ///   civil day has just turned over).
    /// - The real, sunrise-based vara is Saturday: local sunrise in Chennai
    ///   on 2000-01-01 (JD ≈ 2451544.542 UT, Rahu/Gulika Kalam anchored
    ///   there) has not yet been followed by the next sunrise at `jd`, so
    ///   the previous day's vara (Saturday) is still current — a real
    ///   sunrise-to-sunrise vara diverges from the naive civil-day one by
    ///   design.
    #[test]
    fn compute_panchanga_inner_vara_is_sunrise_based_not_ut_civil_day() {
        use vedaksha_vedic::muhurta::ut_weekday_from_jd;

        let jd = 2_451_545.5;
        let out = compute_panchanga_inner(jd, 280.0, 223.3238, 13.08, 80.27, 0.0, 330).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();

        assert_eq!(v["vara"]["weekday"], "Saturday");
        assert_eq!(v["vara"]["lord"], "Saturn");
        assert_eq!(v["vara"]["rahu_kalam_slot"], 3);
        assert_eq!(v["vara"]["gulika_kalam_slot"], 1);

        // The naive UT-civil-day answer at this instant is a DIFFERENT
        // weekday. A reverted `ut_weekday_from_jd(jd)` implementation would
        // report "Sunday" here, not "Saturday" — this assertion is the
        // mutation-check.
        assert_ne!(
            v["vara"]["weekday"].as_str().unwrap(),
            format!("{:?}", ut_weekday_from_jd(jd)),
            "the sunrise-based vara must differ from the naive UT-civil-day \
             weekday at this instant, or this test cannot distinguish a \
             correct implementation from one reverted to ut_weekday_from_jd"
        );

        // Window instants (epsilon 1e-6 days ≈ 0.09 s — wide enough to
        // absorb the ~1-2 ULP cross-compilation float noise observed
        // between this crate's and vedaksha-mcp's independently compiled
        // binaries for the same inputs (see task-5 report), tight enough
        // that a wrong eighth-slot (which differs by whole eighths of a
        // ~12h daytime, i.e. tens of minutes) still fails loudly.
        //
        // The four window instants below were re-measured in a release build
        // after the Sun's rise and set began to use the true obliquity rather
        // than a fixed one (internal audit). That moves sunrise and sunset, and
        // so every window anchored to them, by 0.06 to 0.14 s here: the old
        // pins differed from these by 0.73e-6 to 1.61e-6 days. The tolerance
        // above is unchanged.
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(
            v["vara"]["gulika_kalam"]["start_jd"].as_f64().unwrap(),
            2_451_544.542_328_162_6
        ));
        assert!(close(
            v["vara"]["gulika_kalam"]["end_jd"].as_f64().unwrap(),
            2_451_544.601_556_138_6
        ));
        assert!(close(
            v["vara"]["rahu_kalam"]["start_jd"].as_f64().unwrap(),
            2_451_544.660_784_114
        ));
        assert!(close(
            v["vara"]["rahu_kalam"]["end_jd"].as_f64().unwrap(),
            2_451_544.720_012_09
        ));
    }

    /// MUTATION-CHECK for "drop `tz_offset_minutes`" (e.g. hardcoding 0
    /// internally instead of threading the caller's value through to
    /// `kalam_windows`).
    ///
    /// At the same `jd`/observer as the test above, confirmed by direct
    /// call: `tz_offset_minutes = 330` (IST) names the vara "Saturday", but
    /// `tz_offset_minutes = -330` (a symmetric offset the OTHER way) names
    /// it "Friday" — a different weekday, different lord, and different
    /// Rahu/Gulika slots. A `0`-hardcoded implementation would report
    /// "Saturday" for BOTH calls (confirmed separately: `tz_offset_minutes
    /// = 0` also yields "Saturday" here), so this test would pass through
    /// that mutation only if it failed to check the `-330` case — which is
    /// exactly why both calls are asserted.
    #[test]
    fn compute_panchanga_inner_vara_depends_on_tz_offset_minutes() {
        let jd = 2_451_545.5;
        let plus = compute_panchanga_inner(jd, 280.0, 223.3238, 13.08, 80.27, 0.0, 330).unwrap();
        let minus = compute_panchanga_inner(jd, 280.0, 223.3238, 13.08, 80.27, 0.0, -330).unwrap();
        let vp: serde_json::Value = serde_json::from_str(&plus).unwrap();
        let vm: serde_json::Value = serde_json::from_str(&minus).unwrap();

        assert_eq!(vp["vara"]["weekday"], "Saturday");
        assert_eq!(vm["vara"]["weekday"], "Friday");
        assert_ne!(vp["vara"]["weekday"], vm["vara"]["weekday"]);
        assert_ne!(
            vp["vara"]["gulika_kalam_slot"],
            vm["vara"]["gulika_kalam_slot"]
        );
    }

    /// Polar case: at 85N in northern-hemisphere winter (JD 2_451_545.0 =
    /// 2000-01-01 12:00 UT), the sun does not rise, so `kalam_windows`
    /// returns `None` for the kalam pair. Confirmed by direct call: the
    /// vara still falls back to the local civil weekday ("Saturday", same
    /// as `ut_weekday_from_jd(2_451_545.0)` since `tz_offset_minutes = 0`
    /// here).
    ///
    /// This pins the MCP contract's null-vs-absent choice: `rahu_kalam` and
    /// `gulika_kalam` must be present keys holding JSON `null`, not omitted
    /// — `serde_json::Value` indexing (`v["vara"]["rahu_kalam"]`) cannot
    /// tell "null" from "missing" apart (both come back as `Value::Null`),
    /// so this test uses `.get()` on the `vara` object explicitly.
    #[test]
    fn compute_panchanga_inner_polar_case_kalam_is_present_null() {
        let out = compute_panchanga_inner(2_451_545.0, 280.0, 223.3238, 85.0, 0.0, 0.0, 0).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["vara"]["weekday"], "Saturday");

        let vara = v["vara"].as_object().unwrap();
        assert!(vara.contains_key("rahu_kalam"), "key must be present");
        assert!(vara.contains_key("gulika_kalam"), "key must be present");
        assert!(vara["rahu_kalam"].is_null());
        assert!(vara["gulika_kalam"].is_null());
    }

    /// FIX 1. `vara.from_sunrise` must be `true` wherever a sunrise actually
    /// bounds the vara. Same observer and instant as
    /// `compute_panchanga_inner_j2000_is_saturday` above, and the exact
    /// mirror of `vedaksha-mcp`'s
    /// `compute_panchanga_from_sunrise_is_true_at_a_mid_latitude` — the two
    /// surfaces are compared by exact JSON equality, so the key must exist,
    /// be spelled the same, and carry the same value on both.
    #[test]
    fn compute_panchanga_inner_from_sunrise_is_true_at_a_mid_latitude() {
        let out =
            compute_panchanga_inner(2_451_545.0, 280.0, 223.3238, 13.08, 80.27, 0.0, 330).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["vara"]["from_sunrise"], true);
        assert!(v["vara"]["rahu_kalam"]["start_jd"].is_number());
    }

    /// FIX 1, the case that matters. Above the Arctic Circle in local summer
    /// the Sun never sets and so never rises: the reported `weekday` is the
    /// observer's CIVIL weekday, a different quantity from a vara, and this
    /// flag is the only thing that says so. Emitting the fallback unflagged
    /// was the original UT-weekday defect surviving at high latitude.
    ///
    /// Ny-Ålesund (78.22 N, 15.65 E) at JD 2459016.0 = 2020-06-15 12:00 UT,
    /// midnight sun. Verified by direct call: `previous_rise` is `None`
    /// there. `tz_offset_minutes = 60` names the fallback Monday, and
    /// 2020-06-15 was a Monday.
    ///
    /// This is also the discriminating half of the pair: a flag hardcoded to
    /// `true` fails here, one hardcoded to `false` fails the mid-latitude
    /// test above.
    #[test]
    fn compute_panchanga_inner_from_sunrise_is_false_in_the_polar_summer() {
        let out = compute_panchanga_inner(2_459_016.0, 84.0, 200.0, 78.22, 15.65, 0.0, 60).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v["vara"]["from_sunrise"], false,
            "the midnight sun has no sunrise to reckon a vara from"
        );
        assert_eq!(v["vara"]["weekday"], "Monday", "the civil weekday fallback");

        // Present and boolean on this branch too — `serde_json` indexing
        // cannot tell an absent key from a null one.
        let vara = v["vara"].as_object().unwrap();
        assert!(vara.contains_key("from_sunrise"));
        assert!(vara["from_sunrise"].is_boolean());

        // And `rahu_kalam: null` is NOT the same signal — it is null here,
        // but it is also null in the sunrise-found/sunset-missing case where
        // `from_sunrise` is true, which is why the flag exists separately.
        assert!(vara["rahu_kalam"].is_null());
    }

    /// FIX 3. `tz_offset_minutes` is validated by `vedaksha-mcp`'s
    /// `compute_panchanga::validate` (`validation::validate_tz_offset_minutes`,
    /// −720..=840) and, until this fix, was not validated at all here: one
    /// engine, two contracts, with the wasm caller silently getting a wrong
    /// vara where the MCP `compute_panchanga` caller got an error. (MCP's
    /// `search_muhurta` called the same validator throughout; the gap was
    /// specific to `compute_panchanga`, on both surfaces at once until this
    /// fix.) The boundaries are the real extremes of civil time — UTC−12:00
    /// (Baker Island) and UTC+14:00 (Kiribati's Line Islands).
    #[test]
    fn compute_panchanga_inner_validates_tz_offset_minutes_like_the_mcp_surface() {
        let call =
            |tz: i32| compute_panchanga_inner(2_451_545.0, 280.0, 223.3238, 13.08, 80.27, 0.0, tz);
        assert!(call(-720).is_ok(), "UTC-12:00 is a real offset");
        assert!(call(840).is_ok(), "UTC+14:00 is a real offset");
        assert!(call(-721).is_err());
        assert!(call(841).is_err());
        assert!(call(100_000).is_err());
    }

    /// FIX 3. `elevation_m` was finiteness-checked only, on both surfaces. A
    /// finite but absurd 1e9 m yields a horizon dip of −0.0293·√1e9 = −926°,
    /// a "sunrise" the search can never find — reported as a polar-style
    /// fallback rather than as the bad input it is. Bounds mirror
    /// `vedaksha-mcp`'s `validation::ELEVATION_MIN_M`/`ELEVATION_MAX_M`:
    /// −500 m (below the −430 m Dead Sea shore, the lowest exposed land) to
    /// 9000 m (above Everest's 8848.86 m).
    #[test]
    fn compute_panchanga_inner_validates_elevation_range_like_the_mcp_surface() {
        let call =
            |e: f64| compute_panchanga_inner(2_451_545.0, 280.0, 223.3238, 13.08, 80.27, e, 330);
        assert!(call(-500.0).is_ok());
        assert!(call(0.0).is_ok());
        assert!(call(3650.0).is_ok(), "Lhasa is a real observer");
        assert!(call(9000.0).is_ok());
        assert!(call(-500.1).is_err());
        assert!(call(9000.1).is_err());
        assert!(call(1e9).is_err());
        assert!(call(f64::NAN).is_err());
    }

    #[test]
    fn compute_panchanga_inner_rejects_out_of_range() {
        assert!(compute_panchanga_inner(2_451_545.0, 360.0, 10.0, 13.08, 80.27, 0.0, 330).is_err());
        assert!(compute_panchanga_inner(f64::NAN, 10.0, 10.0, 13.08, 80.27, 0.0, 330).is_err());
        assert!(compute_panchanga_inner(2_451_545.0, 10.0, 10.0, 91.0, 80.27, 0.0, 330).is_err());
        assert!(compute_panchanga_inner(2_451_545.0, 10.0, 10.0, 13.08, 200.0, 0.0, 330).is_err());
        assert!(
            compute_panchanga_inner(2_451_545.0, 10.0, 10.0, 13.08, 80.27, f64::NAN, 330).is_err()
        );
    }

    #[test]
    fn compute_drishti_inner_seventh_is_opposite_sign() {
        let positions = r#"{"sun":5.0,"moon":35.0,"mars":65.0,"mercury":95.0,
            "jupiter":125.0,"venus":155.0,"saturn":185.0,"rahu":215.0,"ketu":35.0}"#;
        let out = compute_drishti_inner(positions).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let seventh = v
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["aspecting_planet"] == "Sun" && a["houses_away"] == 7)
            .expect("Sun casts a 7th aspect");
        // Sun at 5 deg is in Aries (0); the 7th is Libra (6).
        assert_eq!(seventh["aspected_sign"], 6);
        assert_eq!(seventh["strength"], "Full");
    }

    #[test]
    fn compute_drishti_inner_rejects_missing_graha() {
        assert!(compute_drishti_inner(r#"{"sun":5.0}"#).is_err());
    }

    #[test]
    fn compute_bhavas_inner_places_grahas() {
        let out = compute_bhavas_inner(95.0, r#"{"Mars":200.4}"#).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        // 95 deg is Cancer (3), so the lagna is Cancer and the 1st bhava is Cancer.
        assert_eq!(v["lagna_sign"], 3);
        assert_eq!(v["houses"][0]["sign"], 3);
        assert_eq!(v["houses"][0]["is_kendra"], true);
        // Mars at 200.4 deg is Libra (6); from a Cancer lagna that is the 4th.
        assert_eq!(v["planets"][0]["sign"], 6);
        assert_eq!(v["planets"][0]["bhava"], 4);
    }

    #[test]
    fn compute_bhavas_inner_rejects_bad_input() {
        assert!(compute_bhavas_inner(360.0, "{}").is_err());
        assert!(compute_bhavas_inner(10.0, "not json").is_err());
    }
}

#[cfg(test)]
mod input_validation_tests {
    use super::*;

    fn natal(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> NatalChartInput {
        NatalChartInput {
            year,
            month,
            day,
            hour,
            minute,
            second,
            latitude: 28.6139,
            longitude: 77.209,
            ayanamsha: "Lahiri".to_string(),
            house_system: "Placidus".to_string(),
            bodies: vec!["Sun".into()],
        }
    }

    #[test]
    fn compute_houses_refuses_a_non_finite_or_out_of_range_input() {
        let ok = compute_houses_inner(100.0, 28.6, 23.44, "Placidus").unwrap();
        let v: serde_json::Value = serde_json::from_str(&ok).unwrap();
        assert!(v["asc"].as_f64().is_some_and(f64::is_finite));

        for lat in [120.0, -90.5, f64::NAN, f64::INFINITY] {
            let err = compute_houses_inner(100.0, lat, 23.44, "Placidus").unwrap_err();
            assert_eq!(
                err,
                format!("Latitude {lat} is outside valid range [-90, +90]")
            );
        }
        for ramc in [360.0, -0.5, f64::NAN, f64::NEG_INFINITY] {
            let err = compute_houses_inner(ramc, 28.6, 23.44, "Placidus").unwrap_err();
            assert_eq!(err, format!("RAMC {ramc} is outside valid range [0, 360)"));
        }
        for eps in [90.0, -1.0, f64::NAN, f64::INFINITY] {
            let err = compute_houses_inner(100.0, 28.6, eps, "Placidus").unwrap_err();
            assert_eq!(
                err,
                format!("Obliquity {eps} is outside valid range [0, 90)")
            );
        }
        // The poles themselves are inside the documented range.
        assert!(compute_houses_inner(100.0, 90.0, 23.44, "Equal").is_ok());
    }

    #[test]
    fn compute_natal_chart_refuses_an_out_of_range_place() {
        for lat in [95.0, -91.0, f64::NAN, f64::INFINITY] {
            let mut input = natal(2000, 1, 1, 12, 0, 0);
            input.latitude = lat;
            let err = compute_natal_chart_inner(input).unwrap_err();
            assert_eq!(
                err,
                format!("Latitude {lat} is outside valid range [-90, +90]")
            );
        }
        for lon in [500.0, -180.5, f64::NAN, f64::NEG_INFINITY] {
            let mut input = natal(2000, 1, 1, 12, 0, 0);
            input.longitude = lon;
            let err = compute_natal_chart_inner(input).unwrap_err();
            assert_eq!(
                err,
                format!("Longitude {lon} is outside valid range [-180, +180]")
            );
        }
        assert!(compute_natal_chart_inner(natal(2000, 1, 1, 12, 0, 0)).is_ok());
    }

    #[test]
    fn compute_natal_chart_refuses_an_impossible_calendar_date() {
        for (y, mo, d, h, mi, s, want) in [
            (2000, 13, 1, 12, 0, 0, "Invalid month 13: must be 1 to 12"),
            (2000, 0, 1, 12, 0, 0, "Invalid month 0: must be 1 to 12"),
            (
                2000,
                1,
                0,
                12,
                0,
                0,
                "Invalid day 0 for 2000-01: must be 1 to 31",
            ),
            (
                2000,
                4,
                31,
                12,
                0,
                0,
                "Invalid day 31 for 2000-04: must be 1 to 30",
            ),
            (
                2000,
                1,
                45,
                99,
                0,
                0,
                "Invalid day 45 for 2000-01: must be 1 to 31",
            ),
            (
                2001,
                2,
                29,
                12,
                0,
                0,
                "Invalid day 29 for 2001-02: must be 1 to 28",
            ),
            (
                1900,
                2,
                29,
                12,
                0,
                0,
                "Invalid day 29 for 1900-02: must be 1 to 28",
            ),
            (
                2000,
                2,
                30,
                12,
                0,
                0,
                "Invalid day 30 for 2000-02: must be 1 to 29",
            ),
            (2000, 1, 1, 24, 0, 0, "Invalid hour 24: must be 0 to 23"),
            (2000, 1, 1, 12, 60, 0, "Invalid minute 60: must be 0 to 59"),
            (2000, 1, 1, 12, 0, 60, "Invalid second 60: must be 0 to 59"),
        ] {
            let err = compute_natal_chart_inner(natal(y, mo, d, h, mi, s)).unwrap_err();
            assert_eq!(err, want, "{y}-{mo}-{d} {h}:{mi}:{s}");
        }
    }

    #[test]
    fn calendar_check_follows_the_leap_rule_of_calendar_to_jd() {
        // Gregorian: 2000 and 2024 are leap years, 1900 and 2100 are not.
        for (year, leap) in [
            (2000, true),
            (2024, true),
            (1900, false),
            (2100, false),
            (2023, false),
        ] {
            assert_eq!(check_calendar(year, 2, 29, 0, 0, 0).is_ok(), leap, "{year}");
        }
        // Julian before 1582-10-15, the same cutover `calendar_to_jd` uses: every
        // fourth year is a leap year, so 1500 is and 1501 is not.
        assert!(check_calendar(1500, 2, 29, 0, 0, 0).is_ok());
        assert!(check_calendar(1501, 2, 29, 0, 0, 0).is_err());
        // The proleptic negative years follow the same four-year rule.
        assert!(check_calendar(-4, 2, 29, 0, 0, 0).is_ok());
        assert!(check_calendar(-3, 2, 29, 0, 0, 0).is_err());
        // The last valid values of every field.
        assert!(check_calendar(2000, 12, 31, 23, 59, 59).is_ok());
    }

    #[test]
    fn calendar_check_refuses_the_ten_days_the_gregorian_reform_dropped() {
        // 1582-10-04 (Julian) is followed by 1582-10-15 (Gregorian); the days
        // between never existed and `calendar_to_jd` would fold them silently.
        assert!(check_calendar(1582, 10, 4, 0, 0, 0).is_ok());
        for day in 5..=14 {
            assert!(
                check_calendar(1582, 10, day, 0, 0, 0).is_err(),
                "1582-10-{day}"
            );
        }
        assert!(check_calendar(1582, 10, 15, 0, 0, 0).is_ok());
        assert!(check_calendar(1583, 10, 10, 0, 0, 0).is_ok());
    }

    #[test]
    fn locale_name_wrappers_refuse_an_index_past_the_table() {
        assert!(sign_name_inner(11, "en").is_ok());
        assert_eq!(
            sign_name_inner(12, "en").unwrap_err(),
            "sign index 12 is outside valid range [0, 11]"
        );
        assert!(sign_name_inner(usize::MAX, "hi").is_err());
        assert!(nakshatra_name_inner(26, "en").is_ok());
        assert_eq!(
            nakshatra_name_inner(27, "en").unwrap_err(),
            "nakshatra index 27 is outside valid range [0, 26]"
        );
        assert!(planet_name_inner(8, "en").is_ok());
        assert_eq!(
            planet_name_inner(9, "en").unwrap_err(),
            "planet index 9 is outside valid range [0, 8]"
        );
        // A bad language is still reported as one.
        assert_eq!(
            sign_name_inner(0, "xx").unwrap_err(),
            "Unknown language: xx"
        );
    }

    #[test]
    fn compute_bhavas_refuses_planets_that_are_not_an_object() {
        for bad in [
            "[]",
            "5",
            "null",
            r#""Mars""#,
            r#"[{"name":"Mars","longitude":200.4}]"#,
        ] {
            let err = compute_bhavas_inner(95.0, bad).unwrap_err();
            assert_eq!(
                err, "planets must be a JSON object mapping each graha name to its longitude",
                "{bad}"
            );
        }
        assert!(compute_bhavas_inner(95.0, "{}").is_ok());
    }

    #[test]
    fn the_south_node_bodies_are_reachable_by_name_and_computed() {
        use vedaksha_ephem_core::bodies::Body;
        for (name, body) in [
            ("MeanSouthNode", Body::MeanSouthNode),
            ("mean_south_node", Body::MeanSouthNode),
            ("Ketu", Body::MeanSouthNode),
            ("TrueSouthNode", Body::TrueSouthNode),
            ("true_south_node", Body::TrueSouthNode),
            ("TrueSouthNodeOsculating", Body::TrueSouthNodeOsculating),
            ("true_south_node_osculating", Body::TrueSouthNodeOsculating),
            ("osculating_south_node", Body::TrueSouthNodeOsculating),
            ("Rahu", Body::MeanNode),
        ] {
            assert_eq!(body_from_name(name), Some(body), "{name}");
        }

        // The engine computes them: Ketu sits 180 degrees from Rahu.
        let mut input = natal(2000, 1, 1, 12, 0, 0);
        input.bodies = vec!["Rahu".into(), "Ketu".into()];
        let out = compute_natal_chart_inner(input).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let rahu = v["planets"][0]["longitude"].as_f64().unwrap();
        let ketu = v["planets"][1]["longitude"].as_f64().unwrap();
        let gap = (ketu - rahu).rem_euclid(360.0);
        assert!((gap - 180.0).abs() < 1e-9, "Ketu - Rahu = {gap}");
    }
}
