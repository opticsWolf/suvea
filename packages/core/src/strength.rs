//! Rough estimate of how hard a passphrase is to guess.
//!
//! In line with current advice (NIST SP 800-63B-4, the UK NCSC's "three random
//! words", the German BSI): length and unrelated words count, character rules
//! do not, and well-known passwords are the main thing to avoid. The estimate
//! only informs; nothing but the minimum length is ever required.

/// How hard a passphrase is to guess for someone who has a copy of the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Weak,
    Fair,
    Good,
    Strong,
}

/// Bits one random word adds: about 7,000 words to choose from, rounded down.
const WORD_BITS: f64 = 11.0;
/// Bits per letter inside a word, where letters are far from random.
const WORD_LETTER_BITS: f64 = 2.2;
/// Three random words are good, four strong.
const FAIR_BITS: f64 = 25.0;
const GOOD_BITS: f64 = 32.0;
const STRONG_BITS: f64 = 44.0;

/// Beginnings of the most used passwords, in the languages of the app too.
const COMMON: &[&str] = &[
    "password", "passwort", "passphrase", "qwerty", "qwertz", "azerty", "iloveyou", "letmein",
    "welcome", "willkommen", "admin", "dragon", "monkey", "football", "princess", "sunshine",
    "hallo", "schatz", "geheim", "ichliebedich", "motdepasse", "jetaime", "bonjour", "soleil",
    "contraseña", "contrasena", "teamo", "tequiero", "ciao", "amore", "tiamo", "parola", "sifre",
    "şifre", "seniseviyorum", "пароль", "привет", "люблю", "йцукен", "suvea", "süvea", "abcdef",
    "1q2w3e", "baseball", "superman", "batman", "michael", "shadow", "master", "secret",
];

/// `text` without spaces starts with `common`, ignoring case.
fn starts_with(text: &str, common: &str) -> Option<usize> {
    let mut letters = text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase);
    common.chars().all(|c| letters.next() == Some(c)).then(|| letters.count())
}

/// Neighbours such as `aa`, `12` or `cb` add next to nothing.
fn follows(a: char, b: char) -> bool {
    (a as i64 - b as i64).abs() <= 1
}

fn run_bits(run: &str) -> f64 {
    let mut bits = 0.0;
    let mut last = None;
    let mut repeats = 0;
    let word = run.chars().count() >= 3 && run.chars().all(char::is_alphabetic);
    let digits = run.chars().all(|c| c.is_ascii_digit());
    for (i, c) in run.chars().enumerate() {
        repeats = if last == Some(c) { repeats + 1 } else { 0 };
        // Double letters are normal in words, triple ones are not.
        bits += if repeats > 1 || (!word && last.is_some_and(|l| follows(l, c))) {
            0.5
        } else if c as u32 >= 0x2E80 {
            // One Chinese, Japanese or Korean character is close to a word.
            7.0
        } else if word {
            // A capital inside a word is less expected than at its start.
            WORD_LETTER_BITS + if i > 0 && c.is_uppercase() { 1.0 } else { 0.0 }
        } else if digits {
            3.0
        } else {
            4.5
        };
        last = Some(c);
    }
    // Years are the first digits people try.
    if digits && run.len() == 4 && (run.starts_with("19") || run.starts_with("20")) {
        bits = bits.min(6.0);
    }
    bits
}

/// Estimate the strength of `passphrase`. Never stores or copies it.
pub fn passphrase_strength(passphrase: &str) -> Strength {
    let kind = |c: char| match c {
        c if c.is_alphabetic() => 0u8,
        c if c.is_ascii_digit() => 1,
        c if c.is_whitespace() || c == '-' || c == '_' => 2,
        _ => 3,
    };
    let mut runs: Vec<(u8, &str)> = Vec::new();
    let mut start = 0;
    for (i, c) in passphrase.char_indices() {
        if i > start && kind(c) != kind(passphrase[start..].chars().next().unwrap_or(c)) {
            runs.push((kind(passphrase[start..].chars().next().unwrap_or(c)), &passphrase[start..i]));
            start = i;
        }
    }
    if let Some(c) = passphrase[start..].chars().next() {
        runs.push((kind(c), &passphrase[start..]));
    }
    let words = runs.iter().filter(|(k, r)| *k == 0 && r.chars().count() >= 3).count();
    let mut bits = 0.0;
    for (i, (k, run)) in runs.iter().enumerate() {
        if *k == 2 || runs[..i].iter().any(|(_, seen)| seen.eq_ignore_ascii_case(run)) {
            continue;
        }
        let mut own = run_bits(run);
        if *k == 0 && words > 1 && run.chars().count() >= 3 {
            own = own.max(WORD_BITS);
        }
        bits += own;
    }
    if let Some(rest) = COMMON.iter().filter_map(|c| starts_with(passphrase, c)).min() {
        // A known password and what follows it.
        bits = bits.min(6.0 + 2.0 * rest as f64);
    }
    match bits {
        b if b >= STRONG_BITS => Strength::Strong,
        b if b >= GOOD_BITS => Strength::Good,
        b if b >= FAIR_BITS => Strength::Fair,
        _ => Strength::Weak,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_simple_passwords_are_weak() {
        for p in [
            "", "123456", "1234567890", "aaaaaaaaaaaaaaaa", "password", "Passwort123!", "qwertz2024",
            "Sommer2024", "anna1990", "ich liebe dich", "abcdefghijkl", "Lena12", "iloveyou2",
            "haus haus haus haus", "19901990", "пароль123",
        ] {
            assert_eq!(passphrase_strength(p), Strength::Weak, "{p}");
        }
    }

    #[test]
    fn random_words_are_good_without_any_symbols() {
        for p in ["coffee train fish", "coffeetrainfish", "Tasse Wolke Hammer", "чашка облако молоток"] {
            assert!(passphrase_strength(p) >= Strength::Good, "{p}");
        }
        for p in ["correct horse battery staple", "tasse-wolke-hammer-igel", "taza nube martillo erizo"] {
            assert_eq!(passphrase_strength(p), Strength::Strong, "{p}");
        }
        assert!(passphrase_strength("Tasse Wolke") < Strength::Good);
    }

    #[test]
    fn short_random_characters_count_too() {
        assert!(passphrase_strength("x7#Kq9!vR2") >= Strength::Good);
        assert!(passphrase_strength("x7#K") == Strength::Weak);
    }
}
