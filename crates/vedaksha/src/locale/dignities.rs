// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Localized planetary dignity names.
//!
//! Index mapping (0-based):
//!  0  Domicile   — planet in its own sign (svakshetra)
//!  1  Exaltation — planet in its sign of exaltation (ucca)
//!  2  Detriment  — planet opposite its domicile (nicabhanga opposite)
//!  3  Fall       — planet in its sign of debilitation (nica)
//!  4  Peregrine  — planet in a neutral/unaffiliated sign
//!
//! Sources: BPHS Ch. 3; Ptolemy "Tetrabiblos" I.17-20.

use super::Language;

/// Number of dignity categories.
pub const DIGNITY_COUNT: usize = 5;

/// Get the localized name of a dignity category.
///
/// # Panics
///
/// Panics in debug builds if `index >= DIGNITY_COUNT`.
#[must_use]
pub fn dignity_name(index: usize, lang: Language) -> &'static str {
    match lang {
        Language::English => DIGNITIES_EN[index],
        Language::Hindi => DIGNITIES_HI[index],
        Language::Sanskrit => DIGNITIES_SA[index],
        Language::Tamil => DIGNITIES_TA[index],
        Language::Telugu => DIGNITIES_TE[index],
        Language::Kannada => DIGNITIES_KN[index],
        Language::Bengali => DIGNITIES_BN[index],
    }
}

static DIGNITIES_EN: &[&str] = &["Domicile", "Exaltation", "Detriment", "Fall", "Peregrine"];

static DIGNITIES_HI: &[&str] = &["स्वक्षेत्र", "उच्च", "शत्रुक्षेत्र", "नीच", "सामान्य"];

/// Sanskrit names in Devanagari script.
static DIGNITIES_SA: &[&str] = &["स्वक्षेत्रम्", "उच्चम्", "शत्रुक्षेत्रम्", "नीचम्", "सामान्यम्"];

static DIGNITIES_TA: &[&str] = &["சொந்த வீடு", "உச்சம்", "பகை வீடு", "நீசம்", "சாமான்யம்"];

static DIGNITIES_TE: &[&str] = &["స్వక్షేత్రం", "ఉచ్చం", "శత్రుక్షేత్రం", "నీచం", "సాధారణం"];

static DIGNITIES_KN: &[&str] = &["ಸ್ವಕ್ಷೇತ್ರ", "ಉಚ್ಚ", "ಶತ್ರುಕ್ಷೇತ್ರ", "ನೀಚ", "ಸಾಮಾನ್ಯ"];

static DIGNITIES_BN: &[&str] = &["স্বক্ষেত্র", "উচ্চ", "শত্রুক্ষেত্র", "নীচ", "সাধারণ"];

#[cfg(test)]
mod tests {
    use super::Language;
    use super::*;

    #[test]
    fn dignity_count_is_five() {
        assert_eq!(DIGNITY_COUNT, 5);
    }

    #[test]
    fn domicile_english() {
        assert_eq!(dignity_name(0, Language::English), "Domicile");
    }

    #[test]
    fn exaltation_hindi() {
        assert_eq!(dignity_name(1, Language::Hindi), "उच्च");
    }

    #[test]
    fn fall_sanskrit() {
        assert_eq!(dignity_name(3, Language::Sanskrit), "नीचम्");
    }

    #[test]
    fn all_languages_all_dignities_non_empty() {
        for lang in Language::ALL {
            for i in 0..DIGNITY_COUNT {
                let name = dignity_name(i, *lang);
                assert!(
                    !name.is_empty(),
                    "Empty dignity name: lang={:?}, index={i}",
                    lang
                );
            }
        }
    }

    /// Every entry, in `Language::ALL` order, one row per language.
    const EXPECTED: [[&str; 5]; 7] = [
        // English
        ["Domicile", "Exaltation", "Detriment", "Fall", "Peregrine"],
        // Hindi
        ["स्वक्षेत्र", "उच्च", "शत्रुक्षेत्र", "नीच", "सामान्य"],
        // Sanskrit
        ["स्वक्षेत्रम्", "उच्चम्", "शत्रुक्षेत्रम्", "नीचम्", "सामान्यम्"],
        // Tamil
        ["சொந்த வீடு", "உச்சம்", "பகை வீடு", "நீசம்", "சாமான்யம்"],
        // Telugu
        ["స్వక్షేత్రం", "ఉచ్చం", "శత్రుక్షేత్రం", "నీచం", "సాధారణం"],
        // Kannada
        ["ಸ್ವಕ್ಷೇತ್ರ", "ಉಚ್ಚ", "ಶತ್ರುಕ್ಷೇತ್ರ", "ನೀಚ", "ಸಾಮಾನ್ಯ"],
        // Bengali
        ["স্বক্ষেত্র", "উচ্চ", "শত্রুক্ষেত্র", "নীচ", "সাধারণ"],
    ];

    /// Every table has exactly 5 entries and every index of every language
    /// returns the pinned string, so a rotated or shifted table fails here.
    #[test]
    fn every_index_of_every_language_is_pinned() {
        for (len, lang) in [
            (DIGNITIES_EN.len(), "English"),
            (DIGNITIES_HI.len(), "Hindi"),
            (DIGNITIES_SA.len(), "Sanskrit"),
            (DIGNITIES_TA.len(), "Tamil"),
            (DIGNITIES_TE.len(), "Telugu"),
            (DIGNITIES_KN.len(), "Kannada"),
            (DIGNITIES_BN.len(), "Bengali"),
        ] {
            assert_eq!(len, DIGNITY_COUNT, "{lang} table length");
        }
        assert_eq!(Language::ALL.len(), EXPECTED.len());
        for (row, lang) in EXPECTED.iter().zip(Language::ALL) {
            for (i, want) in row.iter().enumerate() {
                assert_eq!(dignity_name(i, *lang), *want, "{lang:?} index {i}");
            }
        }
    }

    /// Each Sanskrit entry is the Hindi term at the same index with a
    /// nominative ending, so the two tables cannot drift apart by position.
    #[test]
    fn sanskrit_entry_is_the_hindi_term_at_the_same_index() {
        for i in 0..DIGNITY_COUNT {
            let hi = dignity_name(i, Language::Hindi);
            let sa = dignity_name(i, Language::Sanskrit);
            assert!(
                super::super::sanskrit_is_hindi_term_inflected(sa, hi),
                "index {i}: Sanskrit {sa} is not Hindi {hi} with a nominative ending"
            );
        }
    }
}
