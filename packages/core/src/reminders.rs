//! Reminder rules: which upcoming events deserve a nudge.
//!
//! Pure date math over a [`Forecast`] — no I/O, no clock reads — so the UI
//! checker thread and the in-app banner share exactly one decision function
//! ([`reminders_due`]). Phones deliver reminders themselves and get the days in
//! advance ([`reminder_days`]). Text and delivery (in-app card vs. OS toast) live in
//! the UI crate.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::predictions::Forecast;

/// Which upcoming event a reminder is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReminderKind {
    /// The predicted next period is approaching.
    PeriodDue,
    /// The fertile window is about to open.
    FertileStarts,
}

/// What the user wants to be reminded about, and how early.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderSettings {
    /// Warn when the predicted period is within `lead_days`.
    pub period: bool,
    /// Warn when the fertile window opens within `lead_days`.
    pub fertile: bool,
    /// How many days ahead to warn (0 = day-of only). Clamped to 0..=7.
    pub lead_days: u32,
}

impl Default for ReminderSettings {
    fn default() -> Self {
        Self {
            period: true,
            fertile: false,
            lead_days: 2,
        }
    }
}

impl ReminderSettings {
    /// Clamp `lead_days` into the supported range.
    pub fn normalized(mut self) -> Self {
        self.lead_days = self.lead_days.min(7);
        self
    }
}

/// One due reminder: what, when (date), and how far off (0 = today).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reminder {
    pub kind: ReminderKind,
    pub date: NaiveDate,
    pub days_until: i64,
}

/// Which reminders are due for `today`: each enabled kind whose target date
/// is today or within `lead_days` ahead. No forecast (no logged period)
/// means no reminders, and past dates never fire (a stale forecast must not
/// nag about last week).
pub fn reminders_due(
    forecast: Option<&Forecast>,
    today: NaiveDate,
    settings: &ReminderSettings,
) -> Vec<Reminder> {
    let Some(forecast) = forecast else {
        return Vec::new();
    };
    if forecast.stale {
        // Paused after a long break: no reminders until the user logs again.
        return Vec::new();
    }
    let settings = settings.normalized();
    let mut out = Vec::new();
    let mut push = |kind: ReminderKind, date: NaiveDate, enabled: bool| {
        if !enabled {
            return;
        }
        let days_until = (date - today).num_days();
        if (0..=settings.lead_days as i64).contains(&days_until) {
            out.push(Reminder {
                kind,
                date,
                days_until,
            });
        }
    };
    push(ReminderKind::PeriodDue, forecast.next_period, settings.period);
    if let Some(fertile_start) = forecast.fertile_window_start {
        push(ReminderKind::FertileStarts, fertile_start, settings.fertile);
    }
    out
}

/// The days, from `today` on, on which a phone should show a reminder: each
/// enabled event minus the lead days. Sorted, each day once, and without saying
/// what it is about, because the phone keeps this list outside the encrypted
/// entries. Empty in the same cases as [`reminders_due`].
pub fn reminder_days(
    forecast: Option<&Forecast>,
    today: NaiveDate,
    settings: &ReminderSettings,
) -> Vec<NaiveDate> {
    let Some(forecast) = forecast.filter(|f| !f.stale) else {
        return Vec::new();
    };
    let settings = settings.normalized();
    let lead = chrono::Duration::days(settings.lead_days as i64);
    let period = settings.period.then_some(forecast.next_period);
    let fertile = forecast.fertile_window_start.filter(|_| settings.fertile);
    let mut days: Vec<NaiveDate> = period
        .into_iter()
        .chain(fertile)
        .map(|date| date - lead)
        .filter(|day| *day >= today)
        .collect();
    days.sort_unstable();
    days.dedup();
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predictions::Confidence;

    fn forecast_on(next_period: NaiveDate, fertile_start: NaiveDate) -> Forecast {
        Forecast {
            period_starts_analyzed: 3,
            cycles_analyzed: 2,
            mean_cycle_length_days: 28.0,
            period_length_days: 5,
            next_period,
            next_period_end: next_period + chrono::Duration::days(4),
            next_period_range: None,
            ovulation: Some(fertile_start + chrono::Duration::days(5)),
            fertile_window_start: Some(fertile_start),
            fertile_window_end: Some(fertile_start + chrono::Duration::days(5)),
            days_late: 0,
            stale: false,
            confidence: Confidence::Medium,
            method: crate::predictions::ForecastMethod::RegularMean,
            irregular: None,
            ovulation_test: None,
            pregnancy_test_from: next_period,
        }
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn lead_window_bounds_are_inclusive() {
        let today = day(2026, 9, 4);
        let settings = ReminderSettings {
            period: true,
            fertile: false,
            lead_days: 2,
        };
        // Exactly at the lead edge: due. One day further: silent.
        let f = forecast_on(day(2026, 9, 6), day(2026, 9, 20));
        assert_eq!(reminders_due(Some(&f), today, &settings).len(), 1);
        let f = forecast_on(day(2026, 9, 7), day(2026, 9, 20));
        assert!(reminders_due(Some(&f), today, &settings).is_empty());
        // Today itself is always due when enabled.
        let f = forecast_on(today, day(2026, 9, 20));
        let due = reminders_due(Some(&f), today, &settings);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].days_until, 0);
    }

    #[test]
    fn past_dates_never_fire_and_disabled_kinds_stay_quiet() {
        let today = day(2026, 9, 4);
        let settings = ReminderSettings {
            period: true,
            fertile: false,
            lead_days: 7,
        };
        // A stale forecast (period last week) must not nag.
        let f = forecast_on(day(2026, 8, 28), day(2026, 9, 5));
        let due = reminders_due(Some(&f), today, &settings);
        assert!(due.is_empty());
        // Fertile inside the window but toggled off: silent.
        let on = ReminderSettings {
            fertile: true,
            ..settings
        };
        let due = reminders_due(Some(&f), today, &on);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].kind, ReminderKind::FertileStarts);
    }

    #[test]
    fn no_forecast_means_no_reminders() {
        let today = day(2026, 9, 4);
        let on = ReminderSettings {
            period: true,
            fertile: true,
            lead_days: 7,
        };
        assert!(reminders_due(None, today, &on).is_empty());
    }

    #[test]
    fn stale_forecast_has_no_reminders() {
        let today = day(2026, 9, 4);
        let on = ReminderSettings {
            period: true,
            fertile: true,
            lead_days: 7,
        };
        let mut f = forecast_on(today, today);
        f.stale = true;
        assert!(reminders_due(Some(&f), today, &on).is_empty());
    }

    #[test]
    fn late_forecast_without_fertile_dates_only_keeps_valid_events() {
        let today = day(2026, 9, 20);
        let settings = ReminderSettings {
            period: true,
            fertile: true,
            lead_days: 7,
        };
        let due = forecast_on(today, today);
        // Period due today; fertile on next_period (future) would also be due.
        let both = reminders_due(Some(&due), today, &settings);
        assert_eq!(both.len(), 2);
        // With fertile hidden (late period), only the period reminder remains.
        let mut hidden = due.clone();
        hidden.fertile_window_start = None;
        hidden.fertile_window_end = None;
        hidden.ovulation = None;
        let only_period = reminders_due(Some(&hidden), today, &settings);
        assert_eq!(only_period.len(), 1);
        assert_eq!(only_period[0].kind, ReminderKind::PeriodDue);
    }

    #[test]
    fn days_for_the_phone_match_the_first_day_a_reminder_is_due() {
        let start = day(2026, 9, 3);
        let f = forecast_on(day(2026, 9, 24), day(2026, 9, 10));
        for lead_days in 0..=7 {
            for (period, fertile) in [(true, true), (true, false), (false, true)] {
                let s = ReminderSettings { period, fertile, lead_days };
                let mut first_due = Vec::new();
                for kind in [ReminderKind::PeriodDue, ReminderKind::FertileStarts] {
                    let found = (0..40).map(|n| start + chrono::Duration::days(n)).find(|d| {
                        reminders_due(Some(&f), *d, &s).iter().any(|r| r.kind == kind)
                    });
                    first_due.extend(found);
                }
                first_due.sort();
                assert_eq!(reminder_days(Some(&f), start, &s), first_due);
            }
        }
    }

    #[test]
    fn days_for_the_phone_are_merged_and_never_past() {
        let on = ReminderSettings { period: true, fertile: true, lead_days: 2 };
        let same = forecast_on(day(2026, 9, 10), day(2026, 9, 10));
        assert_eq!(reminder_days(Some(&same), day(2026, 9, 4), &on), [day(2026, 9, 8)]);
        assert_eq!(reminder_days(Some(&same), day(2026, 9, 8), &on), [day(2026, 9, 8)]);
        assert!(reminder_days(Some(&same), day(2026, 9, 9), &on).is_empty());
        assert!(reminder_days(None, day(2026, 9, 4), &on).is_empty());
        let mut stale = same;
        stale.stale = true;
        assert!(reminder_days(Some(&stale), day(2026, 9, 4), &on).is_empty());
    }

    #[test]
    fn lead_clamps_to_a_week() {
        let s = ReminderSettings {
            lead_days: 99,
            ..ReminderSettings::default()
        }
        .normalized();
        assert_eq!(s.lead_days, 7);
    }
}
