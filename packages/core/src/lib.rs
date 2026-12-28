//! `menstrual-core` — the pure-Rust, platform-independent heart of **Süvea**.
//!
//! This crate has **no GUI and no platform I/O**. Everything here is deterministic
//! and unit-tested:
//!
//! - [`model`] — the [`model::DayLog`] record and its enums.
//! - [`predictions`] — period / ovulation / fertile-window math (regular,
//!   irregular/Knaus–Ogino, and cold-start).
//! - [`contact`] — medical contacts, stored with the entries.
//! - [`report`] — what the doctor's report says, worked out from the entries.
//! - [`export`] — JSON and Excel (`rust_xlsxwriter`, zero native deps) export.
//! - [`sync`] — the entries document (the source of truth): maps it to and from
//!   [`model::DayLog`], merges two devices, and gives the bytes to save and sync.
//! - [`security`] — M1 key hierarchy: a random 256-bit **MEK** dual-wrapped
//!   under [`security::PinWrap`] (`W_pin`: Argon2id(PIN) → AES-256-GCM) and a
//!   platform [`security::BiometricWrapStore`] (`W_bio`); [`security::SnapshotCipher`]
//!   AES-256-GCM-encrypts the entries snapshot under the MEK (the primary at-rest
//!   boundary — the bytes Iroh ships are ciphertext); [`security::Session`] holds
//!   the live MEK and zeroizes on lock/drop. The MEK is the only at-rest key;
//!   the read cache stays in memory while a key is in use (see `docs/09-security.md` §2.2).
//! - [`strength`] — a rough estimate of how hard a passphrase is to guess.
//! - [`device_key`] — the MEK sealed by the phone's own key storage while no
//!   passphrase is set, so entries on phones are always encrypted.
//! - [`traits`] — platform-shim traits ([`traits::Sharer`], [`traits::Notifer`])
//!   implemented per-platform; shipped with no-op defaults.
//!
//! The [`crate::traits`] shims let the Dioxus `ui` crate stay GUI-free here and
//! delegate share/notify to thin per-platform adapters.

pub mod cache;
pub mod device_key;
pub mod contact;
pub mod export;
pub mod model;
pub mod patterns;
pub mod predictions;
pub mod pregnancy;
pub mod purpose;
pub mod report;
pub mod reminders;
pub mod security;
pub mod strength;
pub mod symptom;
pub mod sync;
pub mod traits;

pub use export::{ExportBundle, ExportError};
pub use model::{DayLog, Flow};
pub use predictions::{
    Confidence, DEFAULT_CYCLE_LENGTH_DAYS, DEFAULT_PERIOD_LENGTH_DAYS, Forecast, ForecastMethod, ForecastSpan, HIGH_CONFIDENCE_MIN_CYCLES, SpanKind,
    REGULAR_CYCLE_MAX_SPREAD_DAYS, STALE_AFTER_LATE_CYCLES, Typical, average_period_length_days,
    cycle_lengths, period_starts, predict_forecast,
};
pub use symptom::Symptom;
pub use sync::{EntryDoc, SyncError, logs_from_doc, upsert_log};

/// The calendar date for a UTC instant in the user's local timezone.
///
/// Daily logs belong to the user's local calendar day; UTC is only for
/// created/updated timestamps.
pub fn local_date_at(utc: chrono::DateTime<chrono::Utc>) -> chrono::NaiveDate {
    utc.with_timezone(&chrono::Local).date_naive()
}

/// Today's date in the user's local timezone.
pub fn local_today() -> chrono::NaiveDate {
    local_date_at(chrono::Utc::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_today_uses_the_local_calendar_date() {
        let before = chrono::Local::now().date_naive();
        let got = local_today();
        let after = chrono::Local::now().date_naive();
        assert!(got == before || got == after);
        // The shared conversion is exactly `Local`'s calendar date.
        let now = chrono::Utc::now();
        assert_eq!(local_date_at(now), now.with_timezone(&chrono::Local).date_naive());
    }
}
