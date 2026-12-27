//! Shared cycle log data helpers: mood & symptom option lists, view reseed,
//! and opening a day in the editor.
//!
//! The interactive Calendar UI now lives in [`crate::ui::calendar`] and the
//! slide-up day editor in [`crate::ui::log_sheet`].

use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::{DayLog, Symptom};

use crate::ui::art::Art;
use crate::store::Store;

/// Symptom options shown in the log sheet and insights view.
pub(crate) fn symptom_options() -> [(Symptom, &'static str); 10] {
    [
        (Symptom::Cramps, "symptom.cramps"),
        (Symptom::Headache, "symptom.headache"),
        (Symptom::BreastsTenderness, "symptom.breasts"),
        (Symptom::Nausea, "symptom.nausea"),
        (Symptom::Fatigue, "symptom.fatigue"),
        (Symptom::Cravings, "symptom.cravings"),
        (Symptom::Acne, "symptom.acne"),
        (Symptom::Bloating, "symptom.bloating"),
        (Symptom::MoodSwings, "symptom.mood_swings"),
        (Symptom::Libido, "symptom.libido"),
    ]
}

/// Mood options shown in the log sheet, Today quick mood row, and insights view.
pub(crate) fn mood_options() -> [(Art, &'static str); 5] {
    [
        (Art::MoodGood, "mood.good"),
        (Art::MoodOkay, "mood.okay"),
        (Art::MoodNeutral, "mood.neutral"),
        (Art::MoodLow, "mood.low"),
        (Art::MoodSad, "mood.sad"),
    ]
}

/// Re-seed the view signal from the freshly rebuilt cache after a write.
pub(crate) fn reseed(
    store: &Signal<Arc<Mutex<Store>>>,
    logs: &mut Signal<Vec<DayLog>, SyncStorage>,
) {
    let store_value = (*store)();
    let days = {
        let guard = store_value.lock().unwrap();
        guard.all_days().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not load data from cache");
            Vec::new()
        })
    };
    let mut g = logs.write();
    *g = days;
}

/// Open a day in the slide-up log sheet: seed the draft from any existing log
/// (or create a blank one) and select the day.
pub fn open_day(
    logs: &[DayLog],
    selected: &mut Signal<Option<NaiveDate>>,
    draft: &mut Signal<Option<DayLog>>,
    date: NaiveDate,
) {
    let existing = logs.iter().find(|l| l.date == date).cloned();
    let log = existing.unwrap_or_else(|| DayLog::new(date, chrono::Utc::now().naive_utc()));
    draft.set(Some(log));
    selected.set(Some(date));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::shell::{clear_day_with_undo, save_day_with_undo};

    #[test]
    fn every_mood_has_its_own_face_and_keeps_its_saved_key() {
        for (art, key) in mood_options() {
            assert_eq!(art.file(), format!("icons/{}.svg", key.replace('.', "-")));
        }
    }

    #[test]
    fn save_and_clear_release_lock_before_reloading() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-cal-detail-lock-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Mutex::new(Store::open(&dir).unwrap()));
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut log = DayLog::new(d, chrono::Utc::now().naive_utc());
        log.notes = "save me".into();

        let (res, days) = save_day_with_undo(&store, d, log);
        assert!(res.is_ok());
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "save me");

        let (res2, days2) = clear_day_with_undo(&store, d);
        assert!(res2.is_ok());
        assert!(days2.is_empty());
        assert!(store.try_lock().is_ok());
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
