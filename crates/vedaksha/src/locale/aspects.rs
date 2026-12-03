// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Localized aspect type names.
//!
//! Index mapping (0-based):
//!  0  Conjunction (0°)
//!  1  Sextile (60°)
//!  2  Square (90°)
//!  3  Trine (120°)
//!  4  Opposition (180°)
//!  5  Semi-sextile (30°)
//!  6  Quincunx / Inconjunct (150°)
//!  7  Semi-square (45°)
//!  8  Sesquiquadrate (135°)
//!  9  Quintile (72°)
//! 10  Bi-quintile (144°)
//!
//! For Hindi/Sanskrit: the Sanskrit table is the Hindi term at each index with
//! a nominative ending (-ः masculine, -म् neuter). The angular names (the
//! षष्ठांश, चतुर्थांश, पञ्चमांश family) are built on अंश, and the Western
//! quincunx keeps its transliteration with no ending. The Vedic house-count
//! drishti names (सप्तमदृष्टि and the like) are not used here: they name a
//! house count, not an angle.

use super::Language;

/// Number of aspect types.
pub const ASPECT_COUNT: usize = 11;

/// Get the localized name of an aspect type.
///
/// # Panics
///
/// Panics in debug builds if `index >= ASPECT_COUNT`.
#[must_use]
pub fn aspect_name(index: usize, lang: Language) -> &'static str {
    match lang {
        Language::English => ASPECTS_EN[index],
        Language::Hindi => ASPECTS_HI[index],
        Language::Sanskrit => ASPECTS_SA[index],
        Language::Tamil => ASPECTS_TA[index],
        Language::Telugu => ASPECTS_TE[index],
        Language::Kannada => ASPECTS_KN[index],
        Language::Bengali => ASPECTS_BN[index],
    }
}

static ASPECTS_EN: &[&str] = &[
    "Conjunction",
    "Sextile",
    "Square",
    "Trine",
    "Opposition",
    "Semi-sextile",
    "Quincunx",
    "Semi-square",
    "Sesquiquadrate",
    "Quintile",
    "Bi-quintile",
];

static ASPECTS_HI: &[&str] = &[
    "युति",
    "षष्ठांश",
    "चतुर्थांश",
    "त्रिकोण",
    "विरोध",
    "अर्ध-षष्ठांश",
    "क्विन्कन्क्स",
    "अर्ध-चतुर्थांश",
    "सेस्कि-चतुर्थांश",
    "पंचमांश",
    "द्वि-पंचमांश",
];

/// Sanskrit names in Devanagari script.
static ASPECTS_SA: &[&str] = &[
    "युतिः",
    "षष्ठांशः",
    "चतुर्थांशः",
    "त्रिकोणम्",
    "विरोधः",
    "अर्ध-षष्ठांशः",
    "क्विन्कन्क्स",
    "अर्ध-चतुर्थांशः",
    "सेस्कि-चतुर्थांशः",
    "पञ्चमांशः",
    "द्वि-पञ्चमांशः",
];

static ASPECTS_TA: &[&str] = &[
    "சேர்க்கை",
    "ஷஷ்டி",
    "சதுரம்",
    "திரிகோணம்",
    "எதிர்ப்பு",
    "அர்த்த-ஷஷ்டி",
    "குயின்கன்க்ஸ்",
    "அர்த்த-சதுரம்",
    "செஸ்கிகுவாட்ரேட்",
    "குவிண்டைல்",
    "பை-குவிண்டைல்",
];

static ASPECTS_TE: &[&str] = &[
    "యుతి",
    "షష్ఠాంశ",
    "చతుర్థాంశ",
    "త్రికోణ",
    "విరోధ",
    "అర్థ-షష్ఠాంశ",
    "క్వింకన్క్స్",
    "అర్థ-చతుర్థాంశ",
    "సెస్కిక్వాడ్రేట్",
    "క్వింటైల్",
    "బై-క్వింటైల్",
];

static ASPECTS_KN: &[&str] = &[
    "ಯುತಿ",
    "ಷಷ್ಠಾಂಶ",
    "ಚತುರ್ಥಾಂಶ",
    "ತ್ರಿಕೋಣ",
    "ವಿರೋಧ",
    "ಅರ್ಧ-ಷಷ್ಠಾಂಶ",
    "ಕ್ವಿಂಕನ್ಕ್ಸ್",
    "ಅರ್ಧ-ಚತುರ್ಥಾಂಶ",
    "ಸೆಸ್ಕಿಕ್ವಾಡ್ರೇಟ್",
    "ಕ್ವಿಂಟೈಲ್",
    "ಬೈ-ಕ್ವಿಂಟೈಲ್",
];

static ASPECTS_BN: &[&str] = &[
    "যুতি",
    "ষষ্ঠাংশ",
    "চতুর্থাংশ",
    "ত্রিকোণ",
    "বিরোধ",
    "অর্ধ-ষষ্ঠাংশ",
    "কুইনকাংক্স",
    "অর্ধ-চতুর্থাংশ",
    "সেস্কিকুয়াড্রেট",
    "কুইনটাইল",
    "বাই-কুইনটাইল",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry, in `Language::ALL` order, one row per language.
    const EXPECTED: [[&str; 11]; 7] = [
        // English
        [
            "Conjunction",
            "Sextile",
            "Square",
            "Trine",
            "Opposition",
            "Semi-sextile",
            "Quincunx",
            "Semi-square",
            "Sesquiquadrate",
            "Quintile",
            "Bi-quintile",
        ],
        // Hindi
        [
            "युति",
            "षष्ठांश",
            "चतुर्थांश",
            "त्रिकोण",
            "विरोध",
            "अर्ध-षष्ठांश",
            "क्विन्कन्क्स",
            "अर्ध-चतुर्थांश",
            "सेस्कि-चतुर्थांश",
            "पंचमांश",
            "द्वि-पंचमांश",
        ],
        // Sanskrit
        [
            "युतिः",
            "षष्ठांशः",
            "चतुर्थांशः",
            "त्रिकोणम्",
            "विरोधः",
            "अर्ध-षष्ठांशः",
            "क्विन्कन्क्स",
            "अर्ध-चतुर्थांशः",
            "सेस्कि-चतुर्थांशः",
            "पञ्चमांशः",
            "द्वि-पञ्चमांशः",
        ],
        // Tamil
        [
            "சேர்க்கை",
            "ஷஷ்டி",
            "சதுரம்",
            "திரிகோணம்",
            "எதிர்ப்பு",
            "அர்த்த-ஷஷ்டி",
            "குயின்கன்க்ஸ்",
            "அர்த்த-சதுரம்",
            "செஸ்கிகுவாட்ரேட்",
            "குவிண்டைல்",
            "பை-குவிண்டைல்",
        ],
        // Telugu
        [
            "యుతి",
            "షష్ఠాంశ",
            "చతుర్థాంశ",
            "త్రికోణ",
            "విరోధ",
            "అర్థ-షష్ఠాంశ",
            "క్వింకన్క్స్",
            "అర్థ-చతుర్థాంశ",
            "సెస్కిక్వాడ్రేట్",
            "క్వింటైల్",
            "బై-క్వింటైల్",
        ],
        // Kannada
        [
            "ಯುತಿ",
            "ಷಷ್ಠಾಂಶ",
            "ಚತುರ್ಥಾಂಶ",
            "ತ್ರಿಕೋಣ",
            "ವಿರೋಧ",
            "ಅರ್ಧ-ಷಷ್ಠಾಂಶ",
            "ಕ್ವಿಂಕನ್ಕ್ಸ್",
            "ಅರ್ಧ-ಚತುರ್ಥಾಂಶ",
            "ಸೆಸ್ಕಿಕ್ವಾಡ್ರೇಟ್",
            "ಕ್ವಿಂಟೈಲ್",
            "ಬೈ-ಕ್ವಿಂಟೈಲ್",
        ],
        // Bengali
        [
            "যুতি",
            "ষষ্ঠাংশ",
            "চতুর্থাংশ",
            "ত্রিকোণ",
            "বিরোধ",
            "অর্ধ-ষষ্ঠাংশ",
            "কুইনকাংক্স",
            "অর্ধ-চতুর্থাংশ",
            "সেস্কিকুয়াড্রেট",
            "কুইনটাইল",
            "বাই-কুইনটাইল",
        ],
    ];

    /// Every table has exactly 11 entries and every index of every language
    /// returns the pinned string, so a rotated or shifted table fails here.
    #[test]
    fn every_index_of_every_language_is_pinned() {
        for (len, lang) in [
            (ASPECTS_EN.len(), "English"),
            (ASPECTS_HI.len(), "Hindi"),
            (ASPECTS_SA.len(), "Sanskrit"),
            (ASPECTS_TA.len(), "Tamil"),
            (ASPECTS_TE.len(), "Telugu"),
            (ASPECTS_KN.len(), "Kannada"),
            (ASPECTS_BN.len(), "Bengali"),
        ] {
            assert_eq!(len, ASPECT_COUNT, "{lang} table length");
        }
        assert_eq!(Language::ALL.len(), EXPECTED.len());
        for (row, lang) in EXPECTED.iter().zip(Language::ALL) {
            for (i, want) in row.iter().enumerate() {
                assert_eq!(aspect_name(i, *lang), *want, "{lang:?} index {i}");
            }
        }
    }

    /// Each Sanskrit entry is the Hindi term at the same index with a
    /// nominative ending, so the two tables cannot drift apart by position.
    #[test]
    fn sanskrit_entry_is_the_hindi_term_at_the_same_index() {
        for i in 0..ASPECT_COUNT {
            let hi = aspect_name(i, Language::Hindi);
            let sa = aspect_name(i, Language::Sanskrit);
            assert!(
                super::super::sanskrit_is_hindi_term_inflected(sa, hi),
                "index {i}: Sanskrit {sa} is not Hindi {hi} with a nominative ending"
            );
        }
    }
}
