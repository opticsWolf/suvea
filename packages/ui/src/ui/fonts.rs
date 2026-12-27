//! Bundled subsetted WOFF2 fonts (Latin, Latin-Ext for Turkish/French/etc.,
//! and Cyrillic for Russian) with zero network access.
//!
//! All eight font families are published under the SIL Open Font License 1.1;
//! the upstream copyright notices and full OFL 1.1 texts live beside the font
//! binaries in `packages/ui/assets/fonts/`.
//!
//! Cyrillic fallbacks are matched per style because Plus Jakarta Sans, DM Sans,
//! Fraunces, and Sora do not ship basic Cyrillic glyphs (`U+0400-045F`):
//! - Aurora:   Plus Jakarta Sans + Manrope
//! - Bloom:    DM Sans + Nunito Sans (body), Fraunces + Lora (headings)
//! - Midnight: Sora + Onest

use std::sync::OnceLock;

use base64::Engine;

const PLUS_JAKARTA_SANS_LATIN: &[u8] =
    include_bytes!("../../assets/fonts/plus-jakarta-sans-latin.woff2");
const PLUS_JAKARTA_SANS_LATIN_EXT: &[u8] =
    include_bytes!("../../assets/fonts/plus-jakarta-sans-latin-ext.woff2");
const DM_SANS_LATIN: &[u8] = include_bytes!("../../assets/fonts/dm-sans-latin.woff2");
const DM_SANS_LATIN_EXT: &[u8] = include_bytes!("../../assets/fonts/dm-sans-latin-ext.woff2");
const FRAUNCES_600_LATIN: &[u8] = include_bytes!("../../assets/fonts/fraunces-600-latin.woff2");
const FRAUNCES_600_LATIN_EXT: &[u8] =
    include_bytes!("../../assets/fonts/fraunces-600-latin-ext.woff2");
const SORA_LATIN: &[u8] = include_bytes!("../../assets/fonts/sora-latin.woff2");
const SORA_LATIN_EXT: &[u8] = include_bytes!("../../assets/fonts/sora-latin-ext.woff2");

const MANROPE_CYRILLIC: &[u8] = include_bytes!("../../assets/fonts/manrope-cyrillic.woff2");
const NUNITO_SANS_CYRILLIC: &[u8] = include_bytes!("../../assets/fonts/nunito-sans-cyrillic.woff2");
const LORA_600_CYRILLIC: &[u8] = include_bytes!("../../assets/fonts/lora-600-cyrillic.woff2");
const ONEST_CYRILLIC: &[u8] = include_bytes!("../../assets/fonts/onest-cyrillic.woff2");

const UNICODE_LATIN: &str = "U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD";
const UNICODE_LATIN_EXT: &str = "U+0100-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0304,U+0308,U+0329,U+1D00-1DBF,U+1E00-1E9F,U+1EF2-1EFF,U+2020,U+20A0-20AB,U+20AD-20C4,U+2113,U+2C60-2C7F,U+A720-A7FF";
const UNICODE_CYRILLIC: &str = "U+0301,U+0400-045F,U+0490-0491,U+04B0-04B1,U+2116";

/// Total raw byte size of all bundled WOFF2 font files.
#[allow(dead_code)]
pub const TOTAL_FONT_BYTES: usize = PLUS_JAKARTA_SANS_LATIN.len()
    + PLUS_JAKARTA_SANS_LATIN_EXT.len()
    + DM_SANS_LATIN.len()
    + DM_SANS_LATIN_EXT.len()
    + FRAUNCES_600_LATIN.len()
    + FRAUNCES_600_LATIN_EXT.len()
    + SORA_LATIN.len()
    + SORA_LATIN_EXT.len()
    + MANROPE_CYRILLIC.len()
    + NUNITO_SANS_CYRILLIC.len()
    + LORA_600_CYRILLIC.len()
    + ONEST_CYRILLIC.len();

/// Build the `@font-face` CSS once (cached for the lifetime of the process)
/// using `data:font/woff2;base64,...` URIs so desktop and mobile WebViews
/// render all three styles and all seven languages with zero network requests.
pub fn font_face_css() -> &'static str {
    static CSS: OnceLock<String> = OnceLock::new();
    CSS.get_or_init(|| {
        let enc = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let faces: [(&str, &str, &str, &[u8]); 12] = [
            ("Plus Jakarta Sans", "200 800", UNICODE_LATIN, PLUS_JAKARTA_SANS_LATIN),
            ("Plus Jakarta Sans", "200 800", UNICODE_LATIN_EXT, PLUS_JAKARTA_SANS_LATIN_EXT),
            ("Manrope", "200 800", UNICODE_CYRILLIC, MANROPE_CYRILLIC),
            ("DM Sans", "100 1000", UNICODE_LATIN, DM_SANS_LATIN),
            ("DM Sans", "100 1000", UNICODE_LATIN_EXT, DM_SANS_LATIN_EXT),
            ("Nunito Sans", "200 800", UNICODE_CYRILLIC, NUNITO_SANS_CYRILLIC),
            ("Fraunces", "600", UNICODE_LATIN, FRAUNCES_600_LATIN),
            ("Fraunces", "600", UNICODE_LATIN_EXT, FRAUNCES_600_LATIN_EXT),
            ("Lora", "600", UNICODE_CYRILLIC, LORA_600_CYRILLIC),
            ("Sora", "100 800", UNICODE_LATIN, SORA_LATIN),
            ("Sora", "100 800", UNICODE_LATIN_EXT, SORA_LATIN_EXT),
            ("Onest", "100 900", UNICODE_CYRILLIC, ONEST_CYRILLIC),
        ];
        faces
            .into_iter()
            .map(|(family, weight, range, bytes)| {
                format!(
                    "@font-face{{font-family:'{family}';font-style:normal;font-weight:{weight};font-display:swap;src:url(data:font/woff2;base64,{}) format('woff2');unicode-range:{range};}}",
                    enc(bytes)
                )
            })
            .collect::<String>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::ops::RangeInclusive;

    fn parse_ranges(spec: &str) -> Vec<RangeInclusive<u32>> {
        spec.split(',')
            .map(|part| {
                let hex = part.trim().strip_prefix("U+").expect("U+ prefix");
                if let Some((a, b)) = hex.split_once('-') {
                    u32::from_str_radix(a, 16).unwrap()..=u32::from_str_radix(b, 16).unwrap()
                } else {
                    let cp = u32::from_str_radix(hex, 16).unwrap();
                    cp..=cp
                }
            })
            .collect()
    }

    fn ranges_cover(ranges: &[RangeInclusive<u32>], c: char) -> bool {
        let cp = c as u32;
        ranges.iter().any(|r| r.contains(&cp))
    }

    #[test]
    fn bundled_fonts_are_valid_woff2_and_load_offline() {
        for bytes in [
            PLUS_JAKARTA_SANS_LATIN,
            PLUS_JAKARTA_SANS_LATIN_EXT,
            DM_SANS_LATIN,
            DM_SANS_LATIN_EXT,
            FRAUNCES_600_LATIN,
            FRAUNCES_600_LATIN_EXT,
            SORA_LATIN,
            SORA_LATIN_EXT,
            MANROPE_CYRILLIC,
            NUNITO_SANS_CYRILLIC,
            LORA_600_CYRILLIC,
            ONEST_CYRILLIC,
        ] {
            assert!(bytes.starts_with(b"wOF2"), "expected WOFF2 magic header");
        }
        let css = font_face_css();
        for family in [
            "'Plus Jakarta Sans'",
            "'Manrope'",
            "'DM Sans'",
            "'Nunito Sans'",
            "'Fraunces'",
            "'Lora'",
            "'Sora'",
            "'Onest'",
        ] {
            assert!(css.contains(family), "missing {family}");
        }
        assert!(css.contains("data:font/woff2;base64,"));
        assert!(css.contains("unicode-range:"));
        assert!(!css.contains("http://") && !css.contains("https://"));
    }

    #[test]
    fn every_letter_in_all_languages_is_covered_by_embedded_font_ranges() {
        let mut letters = BTreeSet::new();
        for info in crate::i18n::SUPPORTED_LOCALES {
            for c in info.native_name.chars().filter(|c| c.is_alphabetic()) {
                letters.insert(c);
            }
            for v in crate::i18n::all_values_for(info.code) {
                for c in v.chars().filter(|c| c.is_alphabetic()) {
                    letters.insert(c);
                }
            }
        }
        for subject in crate::ui::learn::subjects() {
            for content in subject.locales.values() {
                for text in [content.title.as_str(), content.summary.as_str()]
                    .into_iter()
                    .chain(content.key_points.iter().map(String::as_str))
                    .chain(content.sections.iter().flat_map(|s| {
                        std::iter::once(s.heading.as_str())
                            .chain(s.paragraphs.iter().map(String::as_str))
                            .chain(s.bullets.iter().map(String::as_str))
                    }))
                {
                    for c in text.chars().filter(|c| c.is_alphabetic()) {
                        letters.insert(c);
                    }
                }
            }
        }
        assert!(letters.contains(&'ğ') && letters.contains(&'İ') && letters.contains(&'ı') && letters.contains(&'ş'));
        assert!(letters.contains(&'Д') && letters.contains(&'ё') && letters.contains(&'я'));

        let combined = [UNICODE_LATIN, UNICODE_LATIN_EXT, UNICODE_CYRILLIC]
            .into_iter()
            .flat_map(parse_ranges)
            .collect::<Vec<_>>();
        let missing: Vec<char> = letters
            .into_iter()
            .filter(|c| !ranges_cover(&combined, *c))
            .collect();
        assert!(missing.is_empty(), "letters missing from font unicode-range: {missing:?}");
    }
}
