//! UI preferences (`svea_prefs.json` next to the data files): theme + locale +
//! display/reminder switches + the sync on/off switch.
//!
//! Plain JSON, no encryption — it holds display choices only, never health
//! data or device keys. Unknown values fall back to the defaults and a corrupt
//! file never breaks startup.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::theme::Theme;

/// `svea_prefs.json` file name inside the data directory.
pub const PREFS_FILE: &str = "svea_prefs.json";

/// Smallest and largest text size, in per cent of the size set on the device.
pub const TEXT_SIZES: (u32, u32) = (80, 150);

/// Display choices persisted across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    /// Theme id (`Theme::id`): `aurora`, `bloom`, or `midnight`.
    pub theme: String,
    /// Locale code from [`crate::i18n::SUPPORTED_LOCALES`]; unknown falls back to `"en"`.
    pub locale: String,
    /// Warn when the predicted period is within the lead window.
    pub rem_period: bool,
    /// Warn when the fertile window opens within the lead window.
    pub rem_fertile: bool,
    /// How many days ahead to warn (0 = day-of only, max 7).
    pub rem_lead_days: u32,
    /// Include cycle details in notification text. Off by default so the
    /// lock screen and notification shade stay content-free.
    pub rem_details: bool,
    /// Phones: the system's question about notifications was shown.
    pub rem_asked: bool,
    /// Use Midnight while the device is in dark mode (on by default).
    pub use_system_dark: bool,
    /// Automatic sync is on by default; this is the user's off switch.
    pub sync_enabled: bool,
    /// Text size in per cent, within [`TEXT_SIZES`].
    pub text_size: u32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::Aurora.id().to_string(),
            locale: "en".to_string(),
            rem_period: true,
            rem_fertile: false,
            rem_lead_days: 2,
            rem_details: false,
            rem_asked: false,
            use_system_dark: true,
            sync_enabled: true,
            text_size: 100,
        }
    }
}

impl Prefs {
    /// Load from `<dir>/svea_prefs.json`; defaults when absent, unreadable or
    /// malformed. Display choices must never break startup.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(PREFS_FILE);
        if !path.exists() {
            return Self::default();
        }
        let mut prefs: Self = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if !matches!(prefs.theme.as_str(), "aurora" | "bloom" | "midnight") {
            prefs.theme = Theme::Aurora.id().to_string();
        }
        prefs.locale = crate::i18n::normalize_locale(&prefs.locale).to_string();
        prefs.rem_lead_days = prefs.rem_lead_days.min(7);
        prefs.text_size = prefs.text_size.clamp(TEXT_SIZES.0, TEXT_SIZES.1);
        prefs
    }

    /// Persist to `<dir>/svea_prefs.json`; returns an error so the settings
    /// screen can show a failed save instead of only logging it.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let path = dir.join(PREFS_FILE);
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(&path, json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("svea-prefs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn new_users_default_to_aurora_system_dark_and_sync_on() {
        let dir = test_dir("new-user");
        let prefs = Prefs::load(&dir);
        assert_eq!(prefs, Prefs::default());
        assert_eq!(prefs.theme, "aurora");
        assert!(prefs.use_system_dark);
        assert!(prefs.sync_enabled, "sync is on by default");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn explicit_switch_and_sync_choice_persist_on_round_trip() {
        let dir = test_dir("switch-preserved");
        for (theme, switch, sync) in [
            ("aurora", true, true),
            ("bloom", false, false),
            ("midnight", true, false),
        ] {
            let prefs = Prefs {
                theme: theme.into(),
                locale: "en".into(),
                rem_period: true,
                rem_fertile: false,
                rem_lead_days: 2,
                rem_details: false,
                rem_asked: true,
                use_system_dark: switch,
                sync_enabled: sync,
                text_size: 130,
            };
            prefs.save(&dir).unwrap();
            assert_eq!(Prefs::load(&dir), prefs);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_values_and_corrupt_files_fall_back_safely() {
        let dir = test_dir("roundtrip");
        std::fs::write(
            dir.join(PREFS_FILE),
            r#"{"theme":"neon-unknown","locale":"xx","rem_period":false,"rem_fertile":true,"rem_lead_days":99,"rem_details":true,"rem_asked":true,"use_system_dark":false,"sync_enabled":false,"text_size":900}"#,
        )
        .unwrap();
        let prefs = Prefs::load(&dir);
        assert_eq!(prefs.theme, "aurora");
        assert_eq!(prefs.locale, "en");
        assert!(!prefs.rem_period);
        assert!(prefs.rem_fertile);
        assert_eq!(prefs.rem_lead_days, 7);
        assert!(prefs.rem_details);
        assert!(prefs.rem_asked);
        assert!(!prefs.use_system_dark);
        assert!(!prefs.sync_enabled);
        assert_eq!(prefs.text_size, 150);

        // Garbage recovers to defaults instead of breaking startup.
        std::fs::write(dir.join(PREFS_FILE), "{oops").unwrap();
        assert_eq!(Prefs::load(&dir), Prefs::default());
        // A file missing fields is not an older-format target; it is treated
        // as unreadable and defaults safely.
        std::fs::write(dir.join(PREFS_FILE), r#"{"theme":"bloom"}"#).unwrap();
        assert_eq!(Prefs::load(&dir), Prefs::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_supported_locale_survives_restart_and_unknown_falls_back_to_english() {
        let dir = test_dir("locales");
        for info in crate::i18n::SUPPORTED_LOCALES {
            let prefs = Prefs {
                locale: info.code.to_string(),
                ..Prefs::default()
            };
            prefs.save(&dir).unwrap();
            assert_eq!(Prefs::load(&dir).locale, info.code);
        }
        for unknown in ["pt", "xx", ""] {
            let prefs = Prefs {
                locale: unknown.to_string(),
                ..Prefs::default()
            };
            prefs.save(&dir).unwrap();
            assert_eq!(Prefs::load(&dir).locale, "en", "unknown={unknown:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_reports_failure_when_directory_is_unusable() {
        let dir = test_dir("save-fail");
        // Point `dir` at a regular file so the prefs write cannot succeed.
        let not_a_dir = dir.join("blocked");
        std::fs::write(&not_a_dir, b"x").unwrap();
        let err = Prefs::default().save(&not_a_dir).unwrap_err();
        assert!(!err.to_string().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
