// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Gochara — planetary transit interpretation against a natal reference point.
//!
//! Returns the geometric transit picture only. School-specific exemption
//! rules (Sun/Moon mutual, Jupiter/Mercury, Saturn/Rahu, etc.) are applied
//! by the caller via [`apply_vedha_exemptions`] or downstream.
//!
//! Source: Phaladeepika ch. 26 (Gochara), whose favourable places and vedha
//! places agree with Muhurta Chintamani ch. 4. Through v10 this module cited
//! BPHS ch. 29, which is the chapter on bhava padas and carries no vedha table.

use serde::{Deserialize, Serialize};

use crate::graha::Graha;

/// Selectable vedha pair table.
///
/// Different classical sources record slightly different vedha pairs. Pick
/// the table that matches the school the caller is interpreting against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VedhaTable {
    /// The vedha places of Phaladeepika ch. 26, which Muhurta Chintamani
    /// ch. 4 gives in the same order. Named `Bphs29` through v10, after a
    /// chapter that does not carry this table.
    Phaladeepika26,
}

/// Reference point Gochara is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GocharaReference {
    /// Read transits from the natal Moon's sign (most common).
    Chandra,
    /// Read transits from the natal Lagna (ascendant) sign.
    Lagna,
}

/// Classical favourable / unfavourable verdict from Phaladeepika ch. 26.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GocharaEffect {
    /// Listed as favourable for this graha at this house from the reference.
    Favourable,
    /// Not listed as favourable; classical reading is unfavourable.
    Unfavourable,
}

/// Per-graha gochara result for a single transit moment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrahaGochara {
    /// The transiting graha.
    pub graha: Graha,
    /// Sign index (0–11) the graha currently occupies.
    pub transit_rashi: u8,
    /// Sign index (0–11) of the natal reference point.
    pub natal_reference_rashi: u8,
    /// House from the reference (1–12).
    pub house_from_natal: u8,
    /// Classical verdict per Phaladeepika ch. 26.
    pub classical_effect: GocharaEffect,
    /// Other grahas currently in the corresponding vedha house, before any
    /// school-specific exemption filter is applied. Empty when the
    /// transiting graha is in an unfavourable house (vedha is only
    /// classically defined against favourable transits).
    pub vedha_candidates: Vec<Graha>,
    /// Optional Bhinna Ashtakavarga bindu count for this graha at this
    /// transit sign (0–8). [`compute_gochara`] never sets it: the bindu tables
    /// are built from the **natal** chart, which this function is not given.
    /// A caller holding one attaches it from a precomputed
    /// [`crate::ashtakavarga::AshtakavargaTable`].
    ///
    /// Skipped when absent rather than serialised as `null`. Through v7.1.1
    /// the MCP surface emitted `"ashtakavarga_score": null` on every entry of
    /// every response, with no input that could ever make it anything else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ashtakavarga_score: Option<u8>,
}

/// Sidereal sign index (0–11) for each of the seven Gochara grahas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitPositions {
    pub sun: u8,
    pub moon: u8,
    pub mars: u8,
    pub mercury: u8,
    pub jupiter: u8,
    pub venus: u8,
    pub saturn: u8,
}

// Phaladeepika ch. 26: favourable house numbers (1-indexed) per graha.
// Anything not listed here is unfavourable.
const FAVOURABLE_HOUSES: [(Graha, &[u8]); 7] = [
    (Graha::Sun, &[3, 6, 10, 11]),
    (Graha::Moon, &[1, 3, 6, 7, 10, 11]),
    (Graha::Mars, &[3, 6, 11]),
    (Graha::Mercury, &[2, 4, 6, 8, 10, 11]),
    (Graha::Jupiter, &[2, 5, 7, 9, 11]),
    (Graha::Venus, &[1, 2, 3, 4, 5, 8, 9, 11, 12]),
    (Graha::Saturn, &[3, 6, 11]),
];

// Phaladeepika ch. 26: vedha (obstruction) pair table, in agreement with
// Muhurta Chintamani ch. 4.
// (favourable_house_for_graha, vedha_house): when another graha occupies
// the vedha house, the favourable transit is obstructed.
//
// The texts give each graha's favourable places and its vedha places as two
// lists read in step. Venus's favourable list runs ...8, 9, 12, 11 (12 before
// 11) against vedha places ...5, 11, 6, 3, so the 12th is obstructed from the
// 6th and the 11th from the 3rd. Through v10 the favourable column was sorted
// ascending without carrying the vedha column, which swapped these two.
const PHALADEEPIKA26_VEDHA: [(Graha, &[(u8, u8)]); 7] = [
    (Graha::Sun, &[(3, 9), (6, 12), (10, 4), (11, 5)]),
    (
        Graha::Moon,
        &[(1, 5), (3, 9), (6, 12), (7, 2), (10, 4), (11, 8)],
    ),
    (Graha::Mars, &[(3, 12), (6, 9), (11, 5)]),
    (
        Graha::Mercury,
        &[(2, 5), (4, 3), (6, 9), (8, 1), (10, 8), (11, 12)],
    ),
    (Graha::Jupiter, &[(2, 12), (5, 4), (7, 3), (9, 10), (11, 8)]),
    (
        Graha::Venus,
        &[
            (1, 8),
            (2, 7),
            (3, 1),
            (4, 10),
            (5, 9),
            (8, 5),
            (9, 11),
            (11, 3),
            (12, 6),
        ],
    ),
    (Graha::Saturn, &[(3, 12), (6, 9), (11, 5)]),
];

#[inline]
fn house_from(reference_sign: u8, transit_sign: u8) -> u8 {
    let h = (i16::from(transit_sign) - i16::from(reference_sign)).rem_euclid(12) + 1;
    // h is in [1, 12] by construction.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let h = h as u8;
    h
}

#[inline]
fn favourable_houses_for(graha: Graha) -> &'static [u8] {
    for (g, list) in FAVOURABLE_HOUSES {
        if g == graha {
            return list;
        }
    }
    &[]
}

#[inline]
fn vedha_pairs_for(graha: Graha, table: VedhaTable) -> &'static [(u8, u8)] {
    match table {
        VedhaTable::Phaladeepika26 => {
            for (g, pairs) in PHALADEEPIKA26_VEDHA {
                if g == graha {
                    return pairs;
                }
            }
            &[]
        }
    }
}

#[inline]
fn lookup_vedha_house(graha: Graha, transit_house: u8, table: VedhaTable) -> Option<u8> {
    for &(fav, vedha) in vedha_pairs_for(graha, table) {
        if fav == transit_house {
            return Some(vedha);
        }
    }
    None
}

/// All seven grahas in canonical Gochara order.
const GOCHARA_GRAHAS: [Graha; 7] = [
    Graha::Sun,
    Graha::Moon,
    Graha::Mars,
    Graha::Mercury,
    Graha::Jupiter,
    Graha::Venus,
    Graha::Saturn,
];

#[inline]
fn transit_sign_of(graha: Graha, t: TransitPositions) -> Option<u8> {
    match graha {
        Graha::Sun => Some(t.sun),
        Graha::Moon => Some(t.moon),
        Graha::Mars => Some(t.mars),
        Graha::Mercury => Some(t.mercury),
        Graha::Jupiter => Some(t.jupiter),
        Graha::Venus => Some(t.venus),
        Graha::Saturn => Some(t.saturn),
        Graha::Rahu | Graha::Ketu => None,
    }
}

/// Compute Gochara (transit interpretation) for all seven grahas against a
/// natal reference sign.
///
/// Returns the geometric picture only — classical favourable/unfavourable
/// verdicts and raw vedha candidates. School-specific exemption rules are
/// the caller's responsibility (see [`apply_vedha_exemptions`]).
///
/// Rahu and Ketu are never returned: the favourable-place and vedha tables
/// this follows list the seven grahas only.
///
/// Source: Phaladeepika ch. 26.
#[must_use]
pub fn compute_gochara(
    transits: &TransitPositions,
    natal_reference_sign: u8,
    vedha_table: VedhaTable,
) -> Vec<GrahaGochara> {
    let mut out = Vec::with_capacity(7);

    for graha in GOCHARA_GRAHAS {
        let Some(transit_sign) = transit_sign_of(graha, *transits) else {
            continue;
        };

        let house = house_from(natal_reference_sign, transit_sign);
        let favourable = favourable_houses_for(graha).contains(&house);
        let classical_effect = if favourable {
            GocharaEffect::Favourable
        } else {
            GocharaEffect::Unfavourable
        };

        // Vedha is classically defined only against favourable transits.
        // For unfavourable transits we leave the candidate list empty.
        let mut vedha_candidates: Vec<Graha> = Vec::new();
        if favourable && let Some(vedha_house) = lookup_vedha_house(graha, house, vedha_table) {
            let target_sign_i =
                (i16::from(natal_reference_sign) + i16::from(vedha_house) - 1).rem_euclid(12);
            // target_sign_i is in [0, 11] by construction.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let target_sign = target_sign_i as u8;
            for other in GOCHARA_GRAHAS {
                if other == graha {
                    continue;
                }
                if let Some(other_sign) = transit_sign_of(other, *transits)
                    && other_sign == target_sign
                {
                    vedha_candidates.push(other);
                }
            }
        }

        out.push(GrahaGochara {
            graha,
            transit_rashi: transit_sign,
            natal_reference_rashi: natal_reference_sign,
            house_from_natal: house,
            classical_effect,
            vedha_candidates,
            ashtakavarga_score: None,
        });
    }

    out
}

/// Classical school exemption profile applied on top of the raw vedha
/// candidate list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchoolProfile {
    /// No exemptions — return raw geometry.
    Geometry,
    /// Parashari convention: Sun and Moon do not vedha each other; Jupiter
    /// and Mercury do not vedha each other; Saturn and Rahu do not vedha
    /// each other (Rahu is not iterated as a graha here, included for
    /// completeness when callers extend the model).
    Parashari,
}

/// Strip school-specific exemption pairs from a `vedha_candidates` list.
///
/// Mutates a single [`GrahaGochara`] entry in place. Apply per-entry across
/// the result of [`compute_gochara`] when ready to interpret.
pub fn apply_vedha_exemptions(entry: &mut GrahaGochara, school: SchoolProfile) {
    match school {
        SchoolProfile::Geometry => {}
        SchoolProfile::Parashari => {
            entry.vedha_candidates.retain(|other| {
                !matches!(
                    (entry.graha, *other),
                    (Graha::Sun, Graha::Moon)
                        | (Graha::Moon, Graha::Sun)
                        | (Graha::Jupiter, Graha::Mercury)
                        | (Graha::Mercury, Graha::Jupiter)
                )
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_transits() -> TransitPositions {
        // Arbitrary positions; chosen to exercise vedha lookup.
        TransitPositions {
            sun: 0,     // Aries
            moon: 4,    // Leo
            mars: 2,    // Gemini
            mercury: 6, // Libra
            jupiter: 8, // Sagittarius
            venus: 10,  // Aquarius
            saturn: 6,  // Libra
        }
    }

    #[test]
    fn house_from_wraps_correctly() {
        assert_eq!(house_from(0, 0), 1);
        assert_eq!(house_from(0, 11), 12);
        assert_eq!(house_from(11, 0), 2);
        assert_eq!(house_from(5, 5), 1);
    }

    #[test]
    fn returns_seven_entries_excluding_nodes() {
        let g = compute_gochara(&sample_transits(), 0, VedhaTable::Phaladeepika26);
        assert_eq!(g.len(), 7);
        for entry in &g {
            assert!(matches!(
                entry.graha,
                Graha::Sun
                    | Graha::Moon
                    | Graha::Mars
                    | Graha::Mercury
                    | Graha::Jupiter
                    | Graha::Venus
                    | Graha::Saturn
            ));
        }
    }

    #[test]
    fn sun_in_third_house_is_favourable() {
        // Reference at sign 0, Sun at sign 2 → 3rd house from natal.
        let mut t = sample_transits();
        t.sun = 2;
        let g = compute_gochara(&t, 0, VedhaTable::Phaladeepika26);
        let sun = g.iter().find(|e| e.graha == Graha::Sun).unwrap();
        assert_eq!(sun.house_from_natal, 3);
        assert_eq!(sun.classical_effect, GocharaEffect::Favourable);
    }

    #[test]
    fn sun_in_first_house_is_unfavourable() {
        // Sun at the reference sign → 1st house, not in [3,6,10,11].
        let mut t = sample_transits();
        t.sun = 0;
        let g = compute_gochara(&t, 0, VedhaTable::Phaladeepika26);
        let sun = g.iter().find(|e| e.graha == Graha::Sun).unwrap();
        assert_eq!(sun.house_from_natal, 1);
        assert_eq!(sun.classical_effect, GocharaEffect::Unfavourable);
        assert_eq!(sun.vedha_candidates, Vec::<Graha>::new());
    }

    #[test]
    fn vedha_only_attached_to_favourable_transits() {
        let g = compute_gochara(&sample_transits(), 0, VedhaTable::Phaladeepika26);
        for entry in &g {
            if entry.classical_effect == GocharaEffect::Unfavourable {
                assert!(
                    entry.vedha_candidates.is_empty(),
                    "unfavourable transit must not carry vedha candidates"
                );
            }
        }
    }

    #[test]
    fn sun_third_house_with_planet_in_ninth_records_vedha() {
        // Phaladeepika ch. 26: Sun favourable 3 ↔ vedha 9.
        // Reference sign 0, Sun in 3rd (sign 2), Saturn in 9th (sign 8).
        let mut t = sample_transits();
        t.sun = 2;
        t.saturn = 8;
        // Make sure no other planet sits in sign 8.
        t.moon = 1;
        t.mars = 3;
        t.mercury = 4;
        t.jupiter = 5;
        t.venus = 10;
        let g = compute_gochara(&t, 0, VedhaTable::Phaladeepika26);
        let sun = g.iter().find(|e| e.graha == Graha::Sun).unwrap();
        assert_eq!(sun.classical_effect, GocharaEffect::Favourable);
        assert_eq!(sun.vedha_candidates, vec![Graha::Saturn]);
    }

    #[test]
    fn parashari_exemption_drops_sun_moon_mutual_vedha() {
        // Construct: Moon transiting 1st house from natal (favourable, vedha 5),
        // Sun transiting 5th house from natal — geometric vedha pair.
        // Reference sign 0, Moon in sign 0 (1st), Sun in sign 4 (5th).
        let t = TransitPositions {
            sun: 4,
            moon: 0,
            mars: 1,
            mercury: 2,
            jupiter: 3,
            venus: 5,
            saturn: 6,
        };
        let mut g = compute_gochara(&t, 0, VedhaTable::Phaladeepika26);
        let moon = g.iter().find(|e| e.graha == Graha::Moon).unwrap();
        assert_eq!(moon.house_from_natal, 1);
        assert!(moon.vedha_candidates.contains(&Graha::Sun));

        // Parashari profile must strip Sun from Moon's vedha candidates.
        for entry in g.iter_mut() {
            apply_vedha_exemptions(entry, SchoolProfile::Parashari);
        }
        let moon = g.iter().find(|e| e.graha == Graha::Moon).unwrap();
        assert!(!moon.vedha_candidates.contains(&Graha::Sun));
    }

    #[test]
    fn vedha_candidate_count_never_exceeds_six() {
        // Mathematical invariant: at most 6 other grahas can be in any one
        // sign at the same time.
        let g = compute_gochara(&sample_transits(), 7, VedhaTable::Phaladeepika26);
        for entry in &g {
            assert!(entry.vedha_candidates.len() <= 6);
        }
    }

    #[test]
    fn favourable_house_table_is_well_formed() {
        for (_, list) in FAVOURABLE_HOUSES {
            for &h in list {
                assert!((1..=12).contains(&h));
            }
        }
    }

    #[test]
    fn vedha_table_is_well_formed() {
        for (_, pairs) in PHALADEEPIKA26_VEDHA {
            for &(fav, vedha) in pairs {
                assert!((1..=12).contains(&fav));
                assert!((1..=12).contains(&vedha));
                assert_ne!(fav, vedha, "favourable house cannot be its own vedha");
            }
        }
    }

    #[test]
    fn vedha_pairs_only_reference_favourable_houses() {
        // Every vedha entry's `fav` must appear in the favourable list for
        // that graha — vedha is defined only against favourable transits.
        for (graha, pairs) in PHALADEEPIKA26_VEDHA {
            let favs = favourable_houses_for(graha);
            for &(fav, _) in pairs {
                assert!(
                    favs.contains(&fav),
                    "{graha:?}: vedha for non-favourable house {fav}"
                );
            }
        }
    }

    #[test]
    fn lagna_reference_works_same_geometry() {
        // Reference enum is selected by caller; compute_gochara takes the
        // sign index directly. Verify that switching reference sign
        // shifts the house numbering by the expected amount.
        let t = sample_transits();
        let from_aries = compute_gochara(&t, 0, VedhaTable::Phaladeepika26);
        let from_taurus = compute_gochara(&t, 1, VedhaTable::Phaladeepika26);
        for (a, b) in from_aries.iter().zip(from_taurus.iter()) {
            assert_eq!(a.graha, b.graha);
            // Moving reference forward by 1 sign decrements the house from
            // natal by 1 (mod 12).
            let expected = ((a.house_from_natal as i16 - 2).rem_euclid(12) + 1) as u8;
            assert_eq!(b.house_from_natal, expected);
        }
    }

    /// Venus's vedha row in full, read off Phaladeepika ch. 26 (and Muhurta
    /// Chintamani ch. 4): favourable 1/2/3/4/5/8/9/12/11 against vedha
    /// 8/7/1/10/9/5/11/6/3, read in step.
    #[test]
    fn venus_vedha_row_follows_the_text() {
        let expected: [(u8, u8); 9] = [
            (1, 8),
            (2, 7),
            (3, 1),
            (4, 10),
            (5, 9),
            (8, 5),
            (9, 11),
            (12, 6),
            (11, 3),
        ];
        let row = vedha_pairs_for(Graha::Venus, VedhaTable::Phaladeepika26);
        assert_eq!(row.len(), expected.len());
        for (fav, vedha) in expected {
            assert_eq!(
                lookup_vedha_house(Graha::Venus, fav, VedhaTable::Phaladeepika26),
                Some(vedha),
                "Venus favourable {fav} must be obstructed from the {vedha}th"
            );
        }
    }

    /// The same rule through the public entry point: Venus in the 11th with
    /// a graha in the 3rd is obstructed, and a graha in the 6th is not.
    #[test]
    fn venus_eleventh_is_obstructed_from_the_third_not_the_sixth() {
        // Reference sign 0. Venus in sign 10 (11th), Mars in sign 2 (3rd),
        // Saturn in sign 5 (6th); nobody else in either sign.
        let t = TransitPositions {
            sun: 0,
            moon: 1,
            mars: 2,
            mercury: 3,
            jupiter: 4,
            venus: 10,
            saturn: 5,
        };
        let g = compute_gochara(&t, 0, VedhaTable::Phaladeepika26);
        let venus = g.iter().find(|e| e.graha == Graha::Venus).unwrap();
        assert_eq!(venus.house_from_natal, 11);
        assert_eq!(venus.classical_effect, GocharaEffect::Favourable);
        assert_eq!(venus.vedha_candidates, vec![Graha::Mars]);

        // Venus in the 12th (sign 11) is obstructed from the 6th: Saturn.
        let t12 = TransitPositions { venus: 11, ..t };
        let g = compute_gochara(&t12, 0, VedhaTable::Phaladeepika26);
        let venus = g.iter().find(|e| e.graha == Graha::Venus).unwrap();
        assert_eq!(venus.house_from_natal, 12);
        assert_eq!(venus.vedha_candidates, vec![Graha::Saturn]);
    }
}
