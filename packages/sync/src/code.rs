//! Pairing code generation, normalization and key derivation (spec §2.3).
//!
//! One-time code: 60 random bits, Crockford Base32, shown as
//! `XXXX-XXXX-XXXX`. The code itself is never written to disk or logs.
//! Both devices derive the same temporary Iroh key and proof key from the
//! normalized code with Argon2id using fixed parameters and a protocol salt.

use argon2::{Algorithm, Argon2, Params, Version};
use rand::rngs::SysRng;
use rand::TryRng;
use sha2::Sha256;
use zeroize::Zeroizing;

use hmac::{Hmac, KeyInit, Mac};
use iroh::{EndpointId, SecretKey};

use crate::PairingError;

/// Crockford Base32 alphabet (no I, L, O or U).
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// QR payload prefix for a pairing code.
pub const QR_PREFIX: &str = "suvea-pair:1:";
/// Argon2id memory cost (KiB), fixed by the protocol.
pub const KDF_M_COST: u32 = 65_536;
/// Argon2id time cost, fixed by the protocol.
pub const KDF_T_COST: u32 = 3;
/// Argon2id parallelism, fixed by the protocol.
pub const KDF_P_COST: u32 = 1;
/// Fixed protocol salt (32 bytes). Not a per-device secret.
pub const PROTOCOL_SALT: &[u8; 32] = b"suvea-pairing-v1-salt-2026-12-25";
/// A pairing code carries 60 random bits (12 Crockford characters).
const CODE_CHARS: usize = 12;

/// Generate a fresh one-time pairing code as `XXXX-XXXX-XXXX`.
pub fn generate_code() -> String {
    let mut bytes = Zeroizing::new([0u8; 8]);
    SysRng.try_fill_bytes(&mut *bytes).expect("OS RNG failed");
    let value = u64::from_le_bytes(*bytes) & ((1u64 << 60) - 1);
    let encoded = Zeroizing::new(encode_60(value));
    format_code(&encoded)
}

/// Encode 60 bits as 12 Crockford Base32 characters (most significant first).
fn encode_60(value: u64) -> String {
    let mut out = String::with_capacity(CODE_CHARS);
    for i in 0..CODE_CHARS {
        let shift = 60 - 5 * (i + 1);
        let idx = ((value >> shift) & 0x1f) as usize;
        out.push(ALPHABET[idx] as char);
    }
    out
}

/// Format 12 normalized code characters as `XXXX-XXXX-XXXX`.
pub fn format_code(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    if chars.len() != CODE_CHARS {
        return code.to_string();
    }
    let part = |a: usize, b: usize| -> String { chars[a..b].iter().collect() };
    format!("{}-{}-{}", part(0, 4), part(4, 8), part(8, 12))
}

/// Normalize a typed or pasted pairing code.
///
/// Ignores case, spaces and dashes; maps look-alikes `O -> 0`, `I/L -> 1`.
/// Also accepts the full QR payload (`suvea-pair:1:<code>`). Returns the
/// 12-character normalized code or [`PairingError::InvalidCode`].
pub fn normalize_code(input: &str) -> Result<String, PairingError> {
    let trimmed = input.trim();
    let body = strip_qr_prefix(trimmed);
    let mut out = String::with_capacity(CODE_CHARS);
    for ch in body.chars() {
        if ch.is_whitespace() || ch == '-' {
            continue;
        }
        let up = ch.to_ascii_uppercase();
        let mapped = match up {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        let byte = mapped as u8;
        if !mapped.is_ascii() || !ALPHABET.contains(&byte) {
            return Err(PairingError::InvalidCode);
        }
        out.push(mapped);
        if out.len() > CODE_CHARS {
            return Err(PairingError::InvalidCode);
        }
    }
    if out.len() != CODE_CHARS {
        return Err(PairingError::InvalidCode);
    }
    Ok(out)
}

/// Parse a scanned QR payload. The content must carry the
/// `suvea-pair:1:` prefix; the code itself is normalized like typed input.
pub fn parse_qr_payload(input: &str) -> Result<String, PairingError> {
    let trimmed = input.trim();
    if !has_qr_prefix(trimmed) {
        return Err(PairingError::InvalidCode);
    }
    normalize_code(trimmed)
}

/// The QR payload for a pairing code (`suvea-pair:1:<code>`).
pub fn qr_payload(code: &str) -> String {
    let formatted = Zeroizing::new(match normalize_code(code) {
        Ok(normalized) => {
            let normalized = Zeroizing::new(normalized);
            format_code(&normalized)
        }
        Err(_) => code.trim().to_string(),
    });
    format!("{QR_PREFIX}{}", formatted.as_str())
}

fn has_qr_prefix(s: &str) -> bool {
    s.get(..QR_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(QR_PREFIX))
}

fn strip_qr_prefix(s: &str) -> &str {
    if has_qr_prefix(s) {
        s.get(QR_PREFIX.len()..).unwrap_or(s)
    } else {
        s
    }
}

/// Format a pairing-code input field while the user types or pastes.
///
/// Only valid code characters are kept (look-alikes mapped, case folded),
/// up to 12 characters, grouped as `XXXX-XXXX-XXXX`. Never fails, so the
/// controlled input can always show the cleaned value. The actual pairing
/// attempt still validates the complete code via [`normalize_code`].
pub fn format_code_input(input: &str) -> String {
    let body = strip_qr_prefix(input.trim());
    let mut out = String::with_capacity(14);
    let mut count = 0usize;
    for ch in body.chars() {
        if ch.is_whitespace() || ch == '-' {
            continue;
        }
        let up = ch.to_ascii_uppercase();
        let mapped = match up {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        if !mapped.is_ascii() || !ALPHABET.contains(&(mapped as u8)) {
            continue;
        }
        if count == 12 {
            break;
        }
        if count > 0 && count % 4 == 0 {
            out.push('-');
        }
        out.push(mapped);
        count += 1;
    }
    out
}

/// Whether a formatted code input currently holds all 12 characters.
pub fn code_input_complete(input: &str) -> bool {
    normalize_code(input).is_ok()
}

/// Derived pairing material: the temporary Iroh key (device A listens under
/// this identity) and the proof key (HMAC key for the connection proofs).
pub struct PairingSecrets {
    temp_secret: [u8; 32],
    proof_key: [u8; 32],
}

impl PairingSecrets {
    /// The temporary endpoint identity derived from the code.
    pub fn temp_id(&self) -> EndpointId {
        endpoint_id_from_secret(&self.temp_secret)
    }

    /// The temporary Iroh secret key (device A binds its listener with it).
    pub fn temp_secret_key(&self) -> SecretKey {
        SecretKey::from_bytes(&self.temp_secret)
    }

    /// HMAC key used for both pairing proofs and K_pair derivation.
    pub(crate) fn proof_key(&self) -> &[u8; 32] {
        &self.proof_key
    }
}

impl std::fmt::Debug for PairingSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingSecrets").finish_non_exhaustive()
    }
}

impl Drop for PairingSecrets {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.temp_secret.zeroize();
        self.proof_key.zeroize();
    }
}

/// Derive the temporary Iroh key and proof key from a pairing code using
/// Argon2id with fixed protocol parameters and salt.
pub fn derive_pairing_secrets(code: &str) -> Result<PairingSecrets, PairingError> {
    let normalized = Zeroizing::new(normalize_code(code)?);
    let params = Params::new(KDF_M_COST, KDF_T_COST, KDF_P_COST, Some(64))
        .map_err(|_| PairingError::Internal("argon2 parameters"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut material = Zeroizing::new([0u8; 64]);
    argon
        .hash_password_into(normalized.as_bytes(), PROTOCOL_SALT, &mut *material)
        .map_err(|_| PairingError::Internal("argon2 derive"))?;
    let mut temp_secret = [0u8; 32];
    let mut proof_key = [0u8; 32];
    temp_secret.copy_from_slice(&material[..32]);
    proof_key.copy_from_slice(&material[32..]);
    Ok(PairingSecrets {
        temp_secret,
        proof_key,
    })
}

/// Compute the permanent endpoint id for a 32-byte Iroh secret key.
pub fn endpoint_id_from_secret(secret: &[u8; 32]) -> EndpointId {
    SecretKey::from_bytes(secret).public()
}

/// HMAC-SHA256 over the concatenation of `parts` with `key`.
pub(crate) fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    for part in parts {
        mac.update(part);
    }
    let out = mac.finalize().into_bytes();
    let mut result = [0u8; 32];
    result.copy_from_slice(&out);
    result
}

/// Constant-time comparison of two 32-byte MACs.
pub(crate) fn verify_mac(expected: &[u8; 32], actual: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    actual.len() == expected.len() && bool::from(expected.ct_eq(actual))
}

/// Fresh 32 random bytes from the OS CSPRNG.
pub(crate) fn random_32() -> [u8; 32] {
    let mut out = [0u8; 32];
    SysRng.try_fill_bytes(&mut out).expect("OS RNG failed");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_codes_are_crockford_grouped_and_60_bits() {
        for _ in 0..50 {
            let code = generate_code();
            assert_eq!(code.len(), 14, "XXXX-XXXX-XXXX");
            let parts: Vec<&str> = code.split('-').collect();
            assert_eq!(parts.len(), 3);
            assert!(parts.iter().all(|p| p.len() == 4));
            let normalized = normalize_code(&code).unwrap();
            assert_eq!(normalized.len(), 12);
            for ch in normalized.bytes() {
                assert!(ALPHABET.contains(&ch), "non-Crockford char {ch}");
                assert!(!matches!(ch, b'I' | b'L' | b'O' | b'U'));
            }
            assert_eq!(format_code(&normalized), code);
        }
    }

    #[test]
    fn code_encoding_uses_60_bits_most_significant_first() {
        assert_eq!(encode_60(0), "000000000000");
        assert_eq!(encode_60(1), "000000000001");
        assert_eq!(encode_60((1u64 << 60) - 1), "ZZZZZZZZZZZZ");
        // 5-bit boundary: value 31 is the last alphabet symbol in 5 bits.
        assert_eq!(encode_60(31), "00000000000Z");
    }

    #[test]
    fn input_ignores_case_spaces_dashes_and_maps_lookalikes() {
        // Canonical code: 0123-4567-89AB
        let expected = "0123456789AB";
        for input in [
            "0123-4567-89ab",
            "0123456789AB",
            " 0123 4567 89ab ",
            "O123-4567-89AB",  // O -> 0
            "0I23-4567-89AB",  // I -> 1
            "0L23-4567-89AB",  // L -> 1
            "oi23-4567-89ab",  // lowercase, look-alikes and dashes
            "0l23-4567-89ab",  // L -> 1
            "suvea-pair:1:0123-4567-89ab",
            "suvea-pair:1:o123-4567-89ab",
        ] {
            assert_eq!(
                normalize_code(input).as_deref(),
                Ok(expected),
                "input {input:?}"
            );
        }
    }

    #[test]
    fn invalid_codes_are_rejected() {
        for input in [
            "",
            "0123-4567-89A",   // too short
            "0123-4567-89ABC", // too long
            "0123-4567-89AU",  // U is not Crockford
            "0123-4567-89A!",  // symbol
            "suvea-pair:2:0123-4567-89ab",
            "hello",
        ] {
            assert!(matches!(
                normalize_code(input),
                Err(PairingError::InvalidCode)
            ), "input {input:?} must be rejected");
        }
    }

    #[test]
    fn qr_payload_round_trips_and_requires_prefix() {
        let code = "0123456789AB";
        let payload = qr_payload(code);
        assert_eq!(payload, "suvea-pair:1:0123-4567-89AB");
        assert_eq!(parse_qr_payload(&payload).unwrap(), "0123456789AB");
        assert_eq!(
            parse_qr_payload("suvea-pair:1:o123-4567-89ab").unwrap(),
            "0123456789AB"
        );
        assert!(matches!(
            parse_qr_payload("0123-4567-89AB"),
            Err(PairingError::InvalidCode)
        ));
        assert!(matches!(
            parse_qr_payload("https://example.com"),
            Err(PairingError::InvalidCode)
        ));
    }

    #[test]
    fn input_formatter_formats_while_typing_and_accepts_paste() {
        assert_eq!(format_code_input(""), "");
        assert_eq!(format_code_input("01"), "01");
        assert_eq!(format_code_input("0123"), "0123");
        assert_eq!(format_code_input("01234"), "0123-4");
        assert_eq!(format_code_input("01234567"), "0123-4567");
        assert_eq!(format_code_input("0123456789ab"), "0123-4567-89AB");
        assert_eq!(format_code_input("oi23 4567 89ab"), "0123-4567-89AB");
        assert_eq!(format_code_input("0l23-4567-89ab"), "0123-4567-89AB");
        assert_eq!(format_code_input("suvea-pair:1:0123456789ab"), "0123-4567-89AB");
        assert_eq!(format_code_input("0123-4567-89AB0"), "0123-4567-89AB");
        assert_eq!(format_code_input("0123u4567@89ab"), "0123-4567-89AB");
        assert!(code_input_complete("0123-4567-89AB"));
        assert!(!code_input_complete("0123-4567-89A"));
    }

    #[test]
    fn derivation_is_deterministic_and_separates_keys() {
        let a = derive_pairing_secrets("0123-4567-89AB").unwrap();
        let b = derive_pairing_secrets("o123 4567 89ab").unwrap();
        let c = derive_pairing_secrets("0123-4567-89AC").unwrap();
        assert_eq!(a.temp_id(), b.temp_id());
        assert_eq!(a.proof_key(), b.proof_key());
        assert_ne!(a.temp_id(), c.temp_id());
        assert_ne!(a.proof_key(), c.proof_key());
        assert_ne!(a.temp_id().as_bytes(), a.proof_key());
    }

    #[test]
    fn fixed_protocol_parameters_match_the_spec() {
        assert_eq!(KDF_M_COST, 65_536);
        assert_eq!(KDF_T_COST, 3);
        assert_eq!(KDF_P_COST, 1);
        assert_eq!(PROTOCOL_SALT.len(), 32);
        assert_eq!(QR_PREFIX, "suvea-pair:1:");
    }

    #[test]
    fn non_ascii_around_prefix_length_does_not_panic() {
        // Byte 13 falls inside the 2-byte UTF-8 character 'ü' in "ABCDEFGHJKMNü".
        for input in [
            "ABCDEFGHJKMNü",
            "suvea-pair:1ü",
            "äöüäöüäöüäöüä",
            "https://exämple.org/prüf",
        ] {
            let _ = format_code_input(input);
            let _ = normalize_code(input);
            assert!(matches!(
                parse_qr_payload(input),
                Err(PairingError::InvalidCode)
            ));
        }
        assert_eq!(format_code_input("ABCDEFGHJKMNü"), "ABCD-EFGH-JKMN");
        assert!(matches!(
            normalize_code("ABCDEFGHJKMNü"),
            Err(PairingError::InvalidCode)
        ));
    }
}
