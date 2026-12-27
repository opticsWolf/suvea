//! Cleaning of device names, both our own and those other devices send.
//!
//! Emoji and all scripts are welcome. Removed is only what cannot be seen or
//! what disturbs the text around the name.

use unicode_segmentation::UnicodeSegmentation;

/// Cap for a device name (UTF-8 bytes).
pub const MAX_DEVICE_NAME_BYTES: usize = 64;

/// Used when nothing readable is left.
const FALLBACK: &str = "Süvea";

/// Accents kept on one letter; more only pile up over the neighbouring lines.
const MAX_ACCENTS: usize = 2;

const JOINER: char = '\u{200D}';

/// Looks like a space or like nothing, but takes up room.
fn is_blank(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{115F}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{FFA0}')
}

/// Never part of a readable name: direction switches, zero-width characters,
/// placeholders, private-use characters and code points without a character.
fn is_dropped(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{180B}'..='\u{180F}'
        | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{E000}'..='\u{F8FF}' | '\u{FDD0}'..='\u{FDEF}'
        | '\u{FEFF}' | '\u{FFF0}'..='\u{FFFD}' | '\u{E0000}'..='\u{E001F}'
        | '\u{E0080}'..='\u{10FFFF}')
        || (c as u32) & 0xFFFE == 0xFFFE
}

fn is_accent(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}' | '\u{0483}'..='\u{0489}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

/// Only changes the character before it (joiners, emoji style, flag regions).
fn is_modifier(c: char) -> bool {
    is_accent(c)
        || matches!(c, '\u{200C}' | JOINER | '\u{FE00}'..='\u{FE0F}' | '\u{E0020}'..='\u{E007F}')
}

/// One visible character (which may be several code points, as in 👩‍👩‍👧),
/// or `None` if nothing of it can be seen.
fn clean_cluster(cluster: &str) -> Option<String> {
    let mut out = String::with_capacity(cluster.len());
    let mut accents = 0;
    for c in cluster.chars() {
        if matches!(out.as_str(), "" | " ") && is_modifier(c) {
            continue;
        }
        if is_accent(c) {
            accents += 1;
            if accents > MAX_ACCENTS {
                continue;
            }
        }
        out.push(c);
    }
    // A joiner with nothing after it would swallow the next character.
    let kept = out.trim_end_matches(JOINER).len();
    out.truncate(kept);
    (!out.is_empty()).then_some(out)
}

/// The name as it is saved, sent and shown: one line, visible, at most
/// [`MAX_DEVICE_NAME_BYTES`] long and never cut inside an emoji or letter.
/// Without anything readable it is the product name.
pub fn sanitize_device_name(name: &str) -> String {
    let mut out = clean_once(name);
    // Removing something can join its neighbours in a new way. Every further
    // round makes the text shorter, so this ends.
    loop {
        let next = clean_once(&out);
        if next == out {
            break;
        }
        out = next;
    }
    if out.is_empty() {
        return FALLBACK.to_string();
    }
    out
}

fn clean_once(name: &str) -> String {
    let mut plain = String::with_capacity(name.len().min(1024));
    // Far more than fits; keeps the work small for a huge pasted text.
    for c in name.chars().filter(|c| !is_dropped(*c)).take(1024) {
        if !is_blank(c) {
            plain.push(c);
        } else if !plain.is_empty() && !plain.ends_with(' ') {
            plain.push(' ');
        }
    }

    let mut out = String::with_capacity(MAX_DEVICE_NAME_BYTES);
    for cluster in plain.graphemes(true).filter_map(clean_cluster) {
        if cluster == " " && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        if out.len() + cluster.len() > MAX_DEVICE_NAME_BYTES {
            break;
        }
        out.push_str(&cluster);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_names_stay_as_they_are() {
        for name in [
            "My Phone", "Zoë’s Süvea", "📱 Handy", "👩‍👩‍👧 Tablet", "👍🏽", "❤️", "1️⃣", "🇩🇪", "🏴󠁧󠁢󠁥󠁮󠁧󠁿",
            "Телефон", "הטלפון שלי", "هاتفي", "گوشی\u{200C}ها", "फ़ोन", "手机", "휴대폰", "Vie\u{0302}\u{0323}t", "<b>&\"'\\{name}",
        ] {
            assert_eq!(sanitize_device_name(name), name);
        }
    }

    #[test]
    fn invisible_names_become_the_product_name() {
        for name in [
            "", "   ", "\n\t", "\u{200B}\u{200B}", "\u{3164}", "\u{2800}", "\u{200D}", "\u{FE0F}", "\u{202E}",
            "\u{0301}\u{0301}", "\u{FEFF}", "\u{E000}", "\0\u{7}", "\u{E0067}\u{E007F}", "\u{FFFD}",
        ] {
            assert_eq!(sanitize_device_name(name), "Süvea", "{name:?}");
        }
    }

    #[test]
    fn disturbing_characters_are_removed() {
        assert_eq!(sanitize_device_name("My\r\n\r\nPhone"), "My Phone");
        assert_eq!(sanitize_device_name("a \u{200B} b"), "a b");
        assert_eq!(sanitize_device_name("\u{202E}enohP\u{2066}"), "enohP");
        assert_eq!(sanitize_device_name(&format!("Z{}algo", "\u{0335}".repeat(40))), "Z\u{0335}\u{0335}algo");
        assert_eq!(sanitize_device_name("Phone\u{200D}"), "Phone");
    }

    #[test]
    fn long_names_are_cut_between_characters() {
        let family = "👩‍👩‍👧";
        assert_eq!(sanitize_device_name(&family.repeat(20)), family.repeat(64 / family.len()));
        assert_eq!(sanitize_device_name(&"🇩🇪".repeat(20)), "🇩🇪".repeat(8));
        assert_eq!(sanitize_device_name(&"ä".repeat(100)), "ä".repeat(32));
        // One endless joined emoji never fits.
        assert_eq!(sanitize_device_name(&"👩\u{200D}".repeat(50_000)), "Süvea");
    }

    /// Names are cleaned when saved, sent and received: always the same result.
    #[test]
    fn cleaning_twice_changes_nothing() {
        let pieces = [
            "a", " ", "\u{200D}", "👩", "👧", "\u{FE0F}", "\u{0301}", "🇩", "\u{E0067}", "\u{E007F}", "🏴", "\u{200C}",
            "\u{202E}", "\n", "\u{3164}", "🏽", "\u{1160}", "ש", "한", "\u{0915}\u{094D}", "\r",
        ];
        let mut seed = 7u32;
        for _ in 0..20_000 {
            let mut name = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                name.push_str(pieces[(seed >> 16) as usize % pieces.len()]);
            }
            let once = sanitize_device_name(&name);
            assert!(once.len() <= MAX_DEVICE_NAME_BYTES && !once.trim().is_empty());
            assert_eq!(sanitize_device_name(&once), once, "{name:?}");
        }
    }
}
