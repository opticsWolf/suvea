//! Core data model — the unit of a logged day.
//!
//! Kept intentionally small and `serde`-friendly so it round-trips through both
//! JSON and the entries document ([`crate::sync`]) without transformation.

use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

/// Bleeding intensity for a day. `None` means no bleeding logged.
///
/// Discriminants are explicit so the `i64` codes stored in the CRDT (and used
/// for stable round-tripping) never silently shift if the variant order changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Flow {
    #[default]
    None = 0,
    Spotting = 1,
    Light = 2,
    Moderate = 3,
    Heavy = 4,
    VeryHeavy = 5,
}

impl Flow {
    /// Reverse of `self as i64`. Unknown codes fall back to [`Flow::None`].
    pub fn from_i64(i: i64) -> Self {
        match i {
            1 => Flow::Spotting,
            2 => Flow::Light,
            3 => Flow::Moderate,
            4 => Flow::Heavy,
            5 => Flow::VeryHeavy,
            _ => Flow::None,
        }
    }
}

/// A logged symptom / tracked attribute. Extra custom attributes live in
/// [`DayLog::extra`] so the schema can grow without a migration.
///
/// Discriminants are explicit so the `i64` codes stored in the CRDT stay stable
/// regardless of source ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Symptom {
    Cramps = 0,
    Headache = 1,
    BreastsTenderness = 2,
    Nausea = 3,
    Fatigue = 4,
    Cravings = 5,
    Acne = 6,
    Bloating = 7,
    MoodSwings = 8,
    Libido = 9,
    #[default]
    Other = 10,
}

impl Symptom {
    /// Reverse of `self as i64`. Unknown codes fall back to [`Symptom::Other`].
    pub fn from_i64(i: i64) -> Self {
        match i {
            0 => Symptom::Cramps,
            1 => Symptom::Headache,
            2 => Symptom::BreastsTenderness,
            3 => Symptom::Nausea,
            4 => Symptom::Fatigue,
            5 => Symptom::Cravings,
            6 => Symptom::Acne,
            7 => Symptom::Bloating,
            8 => Symptom::MoodSwings,
            9 => Symptom::Libido,
            10 => Symptom::Other,
            _ => Symptom::Other,
        }
    }
}

/// One day of cycle data. `predicted` marks days the calendar filled in from
/// [`crate::predictions`] rather than from the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayLog {
    /// The day this log refers to.
    pub date: NaiveDate,
    /// Whether bleeding was logged for this day.
    pub bleeding: bool,
    /// Bleeding intensity (only meaningful if `bleeding`).
    pub flow: Flow,
    /// Logged symptoms.
    pub symptoms: Vec<Symptom>,
    /// Free-text mood.
    pub mood: String,
    /// Free-text notes.
    pub notes: String,
    /// Extra custom attributes (e.g. "libido", "bbt", "lh_strip").
    pub extra: BTreeMap<String, serde_json::Value>,
    /// `true` if this day was filled in from predictions, not user input.
    pub predicted: bool,
    /// Last time this record was written (UTC).
    pub updated_at: NaiveDateTime,
    /// Which run of cycles the day belongs to: one more after each pregnancy,
    /// `None` from early in one until the period is back. Never stored, but
    /// worked out when the entries are read ([`crate::pregnancy::mark_runs`]).
    #[serde(skip, default = "first_run")]
    pub run: Option<u32>,
}

fn first_run() -> Option<u32> {
    Some(0)
}

impl DayLog {
    /// Create a fresh, empty, user-logged log for a date.
    pub fn new(date: NaiveDate, updated_at: NaiveDateTime) -> Self {
        Self {
            date,
            bleeding: false,
            flow: Flow::None,
            symptoms: Vec::new(),
            mood: String::new(),
            notes: String::new(),
            extra: BTreeMap::new(),
            predicted: false,
            updated_at,
            run: first_run(),
        }
    }

    /// Bleeding that belongs to a period, not to or after a pregnancy.
    pub fn is_period(&self) -> bool {
        self.bleeding && self.run.is_some()
    }

    /// A predicted (non-user-logged) log for a date.
    pub fn predicted(date: NaiveDate, updated_at: NaiveDateTime) -> Self {
        let mut log = Self::new(date, updated_at);
        log.predicted = true;
        log
    }

    /// Register/replace a custom attribute. Used by the UI when the user logs
    /// something not covered by the fixed [`Symptom`] set.
    pub fn set_attr(&mut self, key: impl Into<String>, value: serde_json::Value) {
        self.extra.insert(key.into(), value);
    }

    /// Whether the pill was entered as taken.
    pub fn pill_taken(&self) -> bool {
        self.extra.contains_key(crate::purpose::PILL)
    }

    /// Enter the pill as taken, or take that back.
    pub fn toggle_pill(&mut self) {
        if self.extra.remove(crate::purpose::PILL).is_none() {
            self.set_attr(crate::purpose::PILL, true.into());
        }
    }

    /// Merge an imported log into this one (file import — not the CRDT sync
    /// path, which merges at the document level). Field-wise, loss-averse:
    /// bleeding is OR-ed, symptoms and custom attributes are unioned,
    /// non-empty imported text wins, and the result only stays `predicted`
    /// when both sides are predictions.
    pub fn merge(&self, imported: &DayLog) -> DayLog {
        debug_assert_eq!(self.date, imported.date);
        let mut symptoms = self.symptoms.clone();
        for s in &imported.symptoms {
            if !symptoms.contains(s) {
                symptoms.push(*s);
            }
        }
        let mut extra = self.extra.clone();
        for (k, v) in &imported.extra {
            extra.insert(k.clone(), v.clone());
        }
        DayLog {
            date: self.date,
            bleeding: self.bleeding || imported.bleeding,
            flow: if imported.bleeding {
                imported.flow
            } else {
                self.flow
            },
            symptoms,
            mood: if imported.mood.is_empty() {
                self.mood.clone()
            } else {
                imported.mood.clone()
            },
            notes: if imported.notes.is_empty() {
                self.notes.clone()
            } else {
                imported.notes.clone()
            },
            extra,
            predicted: self.predicted && imported.predicted,
            updated_at: self.updated_at.max(imported.updated_at),
            run: self.run,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn day(y: i32, m: u32, d: u32) -> DayLog {
        DayLog::new(
            NaiveDate::from_ymd_opt(y, m, d).unwrap(),
            NaiveDate::from_ymd_opt(y, m, d)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        )
    }

    #[test]
    fn merge_unions_without_losing_either_side() {
        let mut a = day(2025, 3, 4);
        a.mood = "good".into();
        a.symptoms = vec![Symptom::Cramps];
        a.set_attr("bbt", serde_json::json!(36.6));
        let mut b = day(2025, 3, 4);
        b.bleeding = true;
        b.flow = Flow::Moderate;
        b.notes = "heavy morning".into();
        b.symptoms = vec![Symptom::Cramps, Symptom::Fatigue];

        let m = a.merge(&b);
        assert!(m.bleeding);
        assert_eq!(m.flow, Flow::Moderate);
        assert_eq!(m.mood, "good"); // imported empty: existing kept
        assert_eq!(m.notes, "heavy morning"); // imported non-empty: wins
        assert_eq!(m.symptoms, vec![Symptom::Cramps, Symptom::Fatigue]);
        assert_eq!(m.extra.get("bbt"), Some(&serde_json::json!(36.6)));
        assert!(!m.predicted);
    }

    #[test]
    fn merge_user_data_beats_predictions() {
        let predicted = DayLog::predicted(
            NaiveDate::from_ymd_opt(2025, 3, 5).unwrap(),
            NaiveDate::from_ymd_opt(2025, 3, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap(),
        );
        let mut user = day(2025, 3, 5);
        user.bleeding = true;
        // Either direction keeps the user-logged day user-logged.
        assert!(!predicted.merge(&user).predicted);
        assert!(!user.merge(&predicted).predicted);
        // ...and the newer write wins the timestamp.
        assert_eq!(
            user.merge(&predicted).updated_at,
            user.updated_at.max(predicted.updated_at)
        );
    }
}
