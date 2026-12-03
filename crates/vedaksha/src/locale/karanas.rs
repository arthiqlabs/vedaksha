// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Localized karana (half-tithi) names.
//!
//! Index mapping (0-based, 0–10):
//!  0  Bava         4  Garaja       8  Shakuni
//!  1  Balava       5  Vanija       9  Chatushpada
//!  2  Kaulava      6  Vishti      10  Naga
//!  3  Taitila      7  Kimstughna
//!
//! The first 7 (Bava–Vishti) are "chara" (movable) karanas that repeat.
//! The last 4 (Kimstughna–Naga) are "sthira" (fixed) karanas.
//!
//! Sources: BPHS, Surya Siddhanta.

use super::Language;

/// Number of unique karanas.
pub const KARANA_COUNT: usize = 11;

/// Get the localized name of a karana.
///
/// # Panics
///
/// Panics in debug builds if `index >= KARANA_COUNT`.
#[must_use]
pub fn karana_name(index: usize, lang: Language) -> &'static str {
    match lang {
        Language::English => KARANAS_EN[index],
        Language::Hindi => KARANAS_HI[index],
        Language::Sanskrit => KARANAS_SA[index],
        Language::Tamil => KARANAS_TA[index],
        Language::Telugu => KARANAS_TE[index],
        Language::Kannada => KARANAS_KN[index],
        Language::Bengali => KARANAS_BN[index],
    }
}

static KARANAS_EN: &[&str] = &[
    "Bava",
    "Balava",
    "Kaulava",
    "Taitila",
    "Garaja",
    "Vanija",
    "Vishti",
    "Kimstughna",
    "Shakuni",
    "Chatushpada",
    "Naga",
];

static KARANAS_HI: &[&str] = &[
    "बव",
    "बालव",
    "कौलव",
    "तैतिल",
    "गरज",
    "वणिज",
    "विष्टि",
    "किंस्तुघ्न",
    "शकुनि",
    "चतुष्पद",
    "नाग",
];

/// Sanskrit names in Devanagari script.
static KARANAS_SA: &[&str] = &[
    "बवः",
    "बालवः",
    "कौलवः",
    "तैतिलः",
    "गरः",
    "वणिज्",
    "विष्टिः",
    "किंस्तुघ्नः",
    "शकुनिः",
    "चतुष्पात्",
    "नागः",
];

static KARANAS_TA: &[&str] = &[
    "பவம்",
    "பாலவம்",
    "கௌலவம்",
    "தைதிலம்",
    "கரசம்",
    "வணிசம்",
    "விஷ்டி",
    "கிம்ஸ்துக்னம்",
    "சகுனி",
    "சதுஷ்பதம்",
    "நாகம்",
];

static KARANAS_TE: &[&str] = &[
    "బవ",
    "బాలవ",
    "కౌలవ",
    "తైతిల",
    "గరజ",
    "వణిజ",
    "విష్టి",
    "కింస్తుఘ్న",
    "శకుని",
    "చతుష్పద",
    "నాగ",
];

static KARANAS_KN: &[&str] = &[
    "ಬವ",
    "ಬಾಲವ",
    "ಕೌಲವ",
    "ತೈತಿಲ",
    "ಗರಜ",
    "ವಣಿಜ",
    "ವಿಷ್ಟಿ",
    "ಕಿಂಸ್ತುಘ್ನ",
    "ಶಕುನಿ",
    "ಚತುಷ್ಪದ",
    "ನಾಗ",
];

static KARANAS_BN: &[&str] = &[
    "বব",
    "বালব",
    "কৌলব",
    "তৈতিল",
    "গরজ",
    "বণিজ",
    "বিষ্টি",
    "কিংস্তুঘ্ন",
    "শকুনি",
    "চতুষ্পদ",
    "নাগ",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry, in `Language::ALL` order, one row per language.
    const EXPECTED: [[&str; 11]; 7] = [
        // English
        [
            "Bava",
            "Balava",
            "Kaulava",
            "Taitila",
            "Garaja",
            "Vanija",
            "Vishti",
            "Kimstughna",
            "Shakuni",
            "Chatushpada",
            "Naga",
        ],
        // Hindi
        [
            "बव",
            "बालव",
            "कौलव",
            "तैतिल",
            "गरज",
            "वणिज",
            "विष्टि",
            "किंस्तुघ्न",
            "शकुनि",
            "चतुष्पद",
            "नाग",
        ],
        // Sanskrit
        [
            "बवः",
            "बालवः",
            "कौलवः",
            "तैतिलः",
            "गरः",
            "वणिज्",
            "विष्टिः",
            "किंस्तुघ्नः",
            "शकुनिः",
            "चतुष्पात्",
            "नागः",
        ],
        // Tamil
        [
            "பவம்",
            "பாலவம்",
            "கௌலவம்",
            "தைதிலம்",
            "கரசம்",
            "வணிசம்",
            "விஷ்டி",
            "கிம்ஸ்துக்னம்",
            "சகுனி",
            "சதுஷ்பதம்",
            "நாகம்",
        ],
        // Telugu
        [
            "బవ",
            "బాలవ",
            "కౌలవ",
            "తైతిల",
            "గరజ",
            "వణిజ",
            "విష్టి",
            "కింస్తుఘ్న",
            "శకుని",
            "చతుష్పద",
            "నాగ",
        ],
        // Kannada
        [
            "ಬವ",
            "ಬಾಲವ",
            "ಕೌಲವ",
            "ತೈತಿಲ",
            "ಗರಜ",
            "ವಣಿಜ",
            "ವಿಷ್ಟಿ",
            "ಕಿಂಸ್ತುಘ್ನ",
            "ಶಕುನಿ",
            "ಚತುಷ್ಪದ",
            "ನಾಗ",
        ],
        // Bengali
        [
            "বব",
            "বালব",
            "কৌলব",
            "তৈতিল",
            "গরজ",
            "বণিজ",
            "বিষ্টি",
            "কিংস্তুঘ্ন",
            "শকুনি",
            "চতুষ্পদ",
            "নাগ",
        ],
    ];

    /// Every table has exactly 11 entries and every index of every language
    /// returns the pinned string, so a rotated or shifted table fails here.
    #[test]
    fn every_index_of_every_language_is_pinned() {
        for (len, lang) in [
            (KARANAS_EN.len(), "English"),
            (KARANAS_HI.len(), "Hindi"),
            (KARANAS_SA.len(), "Sanskrit"),
            (KARANAS_TA.len(), "Tamil"),
            (KARANAS_TE.len(), "Telugu"),
            (KARANAS_KN.len(), "Kannada"),
            (KARANAS_BN.len(), "Bengali"),
        ] {
            assert_eq!(len, KARANA_COUNT, "{lang} table length");
        }
        assert_eq!(Language::ALL.len(), EXPECTED.len());
        for (row, lang) in EXPECTED.iter().zip(Language::ALL) {
            for (i, want) in row.iter().enumerate() {
                assert_eq!(karana_name(i, *lang), *want, "{lang:?} index {i}");
            }
        }
    }

    /// Each Sanskrit entry is the Hindi term at the same index with a
    /// nominative ending, so the two tables cannot drift apart by position.
    #[test]
    fn sanskrit_entry_is_the_hindi_term_at_the_same_index() {
        for i in 0..KARANA_COUNT {
            // Sanskrit keeps its own stem for these three (garah, vanij,
            // chatushpat); the rest are the Hindi term plus an ending.
            if matches!(i, 4 | 5 | 9) {
                continue;
            }
            let hi = karana_name(i, Language::Hindi);
            let sa = karana_name(i, Language::Sanskrit);
            assert!(
                super::super::sanskrit_is_hindi_term_inflected(sa, hi),
                "index {i}: Sanskrit {sa} is not Hindi {hi} with a nominative ending"
            );
        }
    }
}
