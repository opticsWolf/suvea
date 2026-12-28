//! A pregnancy: its dates, and what it means for the cycles around it.
//!
//! From early in a pregnancy until the user says that their period is back,
//! bleeding is not a period and no cycle runs. That time is a [`Pause`]. Nothing
//! is stored about how a pregnancy ended.

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::model::{DayLog, Flow};
use crate::predictions::NEW_PERIOD_GAP_DAYS;

/// Days from the first day of the last period to the due date.
pub const PREGNANCY_DAYS: i64 = 280;
/// Last day that is counted: 42 weeks and 6 days.
pub const LAST_COUNTED_DAY: i64 = 42 * 7 + 6;

/// The current pregnancy, or the last one while the period is not back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pregnancy {
    /// The day it was entered.
    pub since: NaiveDate,
    /// First day of the last period.
    #[serde(default)]
    pub last_period: Option<NaiveDate>,
    /// Due date from a doctor or midwife. Counts before `last_period`.
    #[serde(default)]
    pub due: Option<NaiveDate>,
    /// The day the user said that it has ended.
    #[serde(default)]
    pub ended: Option<NaiveDate>,
    /// Since when bleeding has not been a period, if an earlier pregnancy came
    /// before and no period in between.
    #[serde(default)]
    pub paused_before: Option<NaiveDate>,
}

/// How far a pregnancy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Neither the last period nor a due date is known.
    NoDate,
    /// Completed weeks, and days since.
    Week { weeks: u32, days: u32 },
    /// So long after the due date that something else must have changed.
    PastLimit,
}

/// Time in which bleeding was not a period, up to the day before `until`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pause {
    pub from: NaiveDate,
    /// First day of the first period afterwards.
    pub until: NaiveDate,
}

impl Pregnancy {
    /// Starts on `today`. `last_period` is the last one entered; it is left out
    /// when it is too long ago to be the start of this pregnancy.
    pub fn new(today: NaiveDate, last_period: Option<NaiveDate>) -> Self {
        let last_period = last_period.filter(|day| (0..=LAST_COUNTED_DAY).contains(&(today - *day).num_days()));
        Self { since: today, last_period, due: None, ended: None, paused_before: None }
    }

    pub fn due_date(&self) -> Option<NaiveDate> {
        self.due.or_else(|| self.last_period.map(|day| day + Duration::days(PREGNANCY_DAYS)))
    }

    /// Days since the pregnancy is counted, 280 on the due date.
    pub fn day(&self, today: NaiveDate) -> Option<i64> {
        let due = self.due_date()?;
        Some((PREGNANCY_DAYS - (due - today).num_days()).max(0))
    }

    pub fn progress(&self, today: NaiveDate) -> Progress {
        match self.day(today) {
            None => Progress::NoDate,
            Some(day) if day > LAST_COUNTED_DAY => Progress::PastLimit,
            Some(day) => Progress::Week { weeks: (day / 7) as u32, days: (day % 7) as u32 },
        }
    }

    /// First day on which bleeding is not a period any more. The last period
    /// itself still is one, for as long as one can last.
    pub fn paused_from(&self) -> NaiveDate {
        let start = self.last_period.or_else(|| self.due.map(|due| due - Duration::days(PREGNANCY_DAYS)));
        let own = start
            .map_or(self.since, |day| day + Duration::days(NEW_PERIOD_GAP_DAYS))
            .min(self.since);
        self.paused_before.map_or(own, |before| before.min(own))
    }

    /// The time without cycles, once a period began on `first_day`. `None` if
    /// that is before it: then the pregnancy was entered by mistake.
    pub fn pause_until(&self, first_day: NaiveDate) -> Option<Pause> {
        let from = self.paused_from();
        (first_day > from).then_some(Pause { from, until: first_day })
    }
}

/// Note for each day which run of cycles it belongs to (see [`DayLog::run`]).
/// `open` is the first day of a pause that has not ended.
pub fn mark_runs(days: &mut [DayLog], pauses: &[Pause], open: Option<NaiveDate>) {
    for log in days {
        let day = log.date;
        let paused = open.is_some_and(|from| day >= from)
            || pauses.iter().any(|p| day >= p.from && day < p.until);
        let before = pauses.iter().filter(|p| p.until <= day).count() as u32;
        log.run = (!paused).then_some(before);
    }
}

/// Whether bleeding that is not a period was entered for today or yesterday,
/// and at least as strong as `flow`.
pub fn bled_lately(days: &[DayLog], today: NaiveDate, flow: Flow) -> bool {
    days.iter().any(|log| {
        log.bleeding
            && log.run.is_none()
            && log.flow as i64 >= flow as i64
            && (0..=1).contains(&(today - log.date).num_days())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predictions::{cycle_insights, cycle_ring_state, predict_forecast, Confidence, CycleRingState, Typical};

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn bleeding(from: NaiveDate, days: i64, flow: Flow) -> Vec<DayLog> {
        (0..days)
            .map(|n| {
                let date = from + Duration::days(n);
                let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
                log.bleeding = true;
                log.flow = flow;
                log
            })
            .collect()
    }

    #[test]
    fn weeks_are_counted_from_the_last_period() {
        let p = Pregnancy::new(day(2, 10), Some(day(1, 1)));
        assert_eq!(p.due_date(), Some(day(10, 8)));
        assert_eq!(p.progress(day(1, 1)), Progress::Week { weeks: 0, days: 0 });
        assert_eq!(p.progress(day(4, 11)), Progress::Week { weeks: 14, days: 2 });
        assert_eq!(p.progress(day(10, 8)), Progress::Week { weeks: 40, days: 0 });
        assert_eq!(p.progress(day(10, 28)), Progress::Week { weeks: 42, days: 6 });
        assert_eq!(p.progress(day(10, 29)), Progress::PastLimit);
    }

    #[test]
    fn a_due_date_from_a_practice_replaces_the_calculation() {
        let mut p = Pregnancy::new(day(2, 10), Some(day(1, 1)));
        p.due = Some(day(10, 15));
        assert_eq!(p.due_date(), Some(day(10, 15)));
        assert_eq!(p.progress(day(4, 11)), Progress::Week { weeks: 13, days: 2 });
        assert_eq!(p.paused_from(), day(1, 11), "the last period stays one");
        p.last_period = None;
        assert_eq!(p.progress(day(10, 15)), Progress::Week { weeks: 40, days: 0 });
    }

    #[test]
    fn a_period_long_ago_is_not_taken_as_the_start() {
        assert_eq!(Pregnancy::new(day(12, 1), Some(day(1, 1))).progress(day(12, 1)), Progress::NoDate);
        assert_eq!(Pregnancy::new(day(2, 1), None).paused_from(), day(2, 1));
    }

    #[test]
    fn cycles_before_and_after_stay_apart() {
        let mut days = Vec::new();
        for start in [day(1, 1), day(1, 29), day(2, 26)] {
            days.extend(bleeding(start, 4, Flow::Moderate));
        }
        // During the pregnancy, after it, and the first period again.
        days.extend(bleeding(day(4, 20), 2, Flow::Spotting));
        days.extend(bleeding(day(11, 20), 20, Flow::Heavy));
        days.extend(bleeding(day(12, 12), 4, Flow::Moderate));
        let p = Pregnancy::new(day(4, 1), Some(day(2, 26)));
        let pause = p.pause_until(day(12, 12)).unwrap();
        assert_eq!(pause, Pause { from: day(3, 8), until: day(12, 12) });

        mark_runs(&mut days, &[pause], None);
        let today = day(12, 20);
        let ins = cycle_insights(&days, &Typical::default(), today);
        let trend = ins.cycle_trend.unwrap();
        assert_eq!(trend.points.iter().map(|p| p.days).collect::<Vec<_>>(), [28, 28]);
        assert!(ins.period_trend.unwrap().points.iter().all(|p| p.days == 4));

        // The forecast starts anew.
        let f = predict_forecast(&days, &Typical::default(), today).unwrap();
        assert_eq!((f.next_period, f.period_starts_analyzed), (day(12, 12) + Duration::days(28), 1));
        assert_eq!(f.confidence, Confidence::Low);
        let CycleRingState::Active(ring) = cycle_ring_state(&days, &Typical::default(), today) else {
            panic!("a cycle runs again");
        };
        assert_eq!((ring.cycle_start, ring.today_cycle_day), (day(12, 12), 9));
    }

    #[test]
    fn symptoms_of_a_pregnancy_are_no_pattern_of_the_cycle() {
        let mut days = Vec::new();
        for start in [day(1, 1), day(1, 29), day(2, 26)] {
            days.extend(bleeding(start, 4, Flow::Moderate));
        }
        let mut sick = DayLog::new(day(3, 20), day(3, 20).and_hms_opt(12, 0, 0).unwrap());
        sick.symptoms = vec![crate::symptom::Symptom::Nausea];
        days.push(sick);
        let open = Pregnancy::new(day(3, 28), Some(day(2, 26))).paused_from();
        mark_runs(&mut days, &[], Some(open));
        let ins = cycle_insights(&days, &Typical::default(), day(3, 28)).without_current();
        assert!(ins.symptoms.is_empty());
        assert!(ins.bars.iter().all(|bar| !bar.is_current));
        assert_eq!(ins.full_cycles, 2);
    }

    #[test]
    fn a_mistake_leaves_nothing_behind() {
        let p = Pregnancy::new(day(4, 1), Some(day(3, 10)));
        assert_eq!(p.pause_until(day(3, 10)), None);
    }

    #[test]
    fn bleeding_counts_for_two_days_and_from_a_strength_on() {
        let mut days = bleeding(day(5, 1), 1, Flow::Moderate);
        mark_runs(&mut days, &[], Some(day(4, 1)));
        assert!(bled_lately(&days, day(5, 1), Flow::None));
        assert!(bled_lately(&days, day(5, 2), Flow::Spotting));
        assert!(!bled_lately(&days, day(5, 3), Flow::Spotting));
        assert!(!bled_lately(&days, day(5, 1), Flow::Heavy));
        mark_runs(&mut days, &[], None);
        assert!(!bled_lately(&days, day(5, 1), Flow::None), "a period");
    }
}
