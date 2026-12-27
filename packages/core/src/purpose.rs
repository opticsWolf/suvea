//! What the user uses the app for, and what follows from it.
//!
//! The purpose is as private as the entries, so it is stored and synced with
//! them (see [`crate::sync`]), never in the readable settings.

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::model::{DayLog, Flow};
use crate::predictions::Forecast;
use crate::pregnancy::{Pause, Pregnancy};

/// Keys in [`DayLog::extra`] for entries about getting pregnant.
pub const SEX: &str = "sex";
pub const INSEMINATION: &str = "insemination";
pub const OVULATION_TEST: &str = "ovulation_test";
pub const PREGNANCY_TEST: &str = "pregnancy_test";
pub const MUCUS: &str = "mucus";
pub const TEMPERATURE: &str = "temperature";

/// Key in [`DayLog::extra`] of a day on which the pill was taken.
pub const PILL: &str = "pill";

/// Values of the two tests.
pub const POSITIVE: &str = "positive";
pub const NEGATIVE: &str = "negative";

/// Values of [`MUCUS`], from least to most fertile.
pub const MUCUS_KINDS: [&str; 4] = ["dry", "sticky", "creamy", "stretchy"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// Following the cycle.
    #[default]
    Cycle,
    /// Getting pregnant.
    Conceive,
    /// Not getting pregnant.
    Prevent,
    /// Being pregnant.
    Pregnant,
}

/// How the user prevents a pregnancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Pill,
    Minipill,
    Patch,
    Ring,
    Injection,
    Implant,
    HormonalIud,
    CopperIud,
    Sterilization,
    Condom,
    Diaphragm,
    /// Fertility awareness.
    Fam,
    Other,
    None,
}

impl Method {
    pub const ALL: [Method; 14] = [
        Method::Pill,
        Method::Minipill,
        Method::Patch,
        Method::Ring,
        Method::Injection,
        Method::Implant,
        Method::HormonalIud,
        Method::CopperIud,
        Method::Sterilization,
        Method::Condom,
        Method::Diaphragm,
        Method::Fam,
        Method::Other,
        Method::None,
    ];

    pub fn hormonal(self) -> bool {
        matches!(
            self,
            Method::Pill
                | Method::Minipill
                | Method::Patch
                | Method::Ring
                | Method::Injection
                | Method::Implant
                | Method::HormonalIud
        )
    }

    /// Fertile days are shown only where they matter: with hormones bleeding
    /// says little about ovulation, and a copper coil or a sterilization works
    /// all the time.
    pub fn shows_fertile(self) -> bool {
        !(self.hormonal() || matches!(self, Method::CopperIud | Method::Sterilization))
    }

    /// Something to take every day.
    pub fn daily(self) -> bool {
        matches!(self, Method::Pill | Method::Minipill)
    }

    /// Stays in place for years, so its date needs an appointment.
    pub fn lasts_years(self) -> bool {
        matches!(self, Method::Implant | Method::HormonalIud | Method::CopperIud)
    }

    /// Something to renew on a date. The app asks for the date, because the
    /// time between two of them differs between products.
    pub fn renewed(self) -> bool {
        self.lasts_years() || matches!(self, Method::Patch | Method::Ring | Method::Injection)
    }
}

/// How many days before the date a method that [lasts years](Method::lasts_years)
/// is first remembered. Also in the text `prevent.remind_ahead`.
pub const REMIND_AHEAD_DAYS: i64 = 28;

/// The details for [`Purpose::Prevent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prevention {
    /// `None` until the user has chosen.
    pub method: Option<Method>,
    pub remind: bool,
    /// Time of day for reminders.
    pub time: NaiveTime,
    /// Next date of a method that is [renewed](Method::renewed).
    pub due: Option<NaiveDate>,
}

impl Default for Prevention {
    fn default() -> Self {
        Self {
            method: None,
            remind: true,
            time: NaiveTime::from_hms_opt(20, 0, 0).unwrap_or_default(),
            due: None,
        }
    }
}

impl Prevention {
    /// Choose `method`. The date belongs to the old one.
    pub fn with_method(self, method: Method) -> Self {
        if self.method == Some(method) {
            return self;
        }
        Self { method: Some(method), due: None, ..self }
    }

    /// Whether yesterday's pill was not entered, though the one before was. Only
    /// for that one day: longer gaps are mostly the planned break.
    pub fn missed_yesterday(&self, logs: &[DayLog], today: NaiveDate) -> bool {
        let last = logs.iter().filter(|l| l.date <= today && l.pill_taken()).map(|l| l.date).max();
        self.method.is_some_and(Method::daily) && last == Some(today - Duration::days(2))
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// All reminders after `now`, oldest first, at most `limit`. Without what
    /// they are about, because a phone keeps them outside the entries.
    /// `taken` is whether today's pill has been entered.
    pub fn reminder_times(&self, now: NaiveDateTime, taken: bool, limit: usize) -> Vec<NaiveDateTime> {
        let today = now.date();
        let days: Vec<NaiveDate> = match self.method {
            Some(method) if self.remind && method.daily() => today
                .iter_days()
                .skip(usize::from(taken))
                .take(limit + 1)
                .collect(),
            _ => self.renewal_days(),
        };
        days.into_iter()
            .map(|day| day.and_time(self.time))
            .filter(|at| *at > now)
            .take(limit)
            .collect()
    }

    /// Whether a computer should remind now, on this day. `taken` is whether
    /// today's pill has been entered.
    pub fn reminds_now(&self, now: NaiveDateTime, taken: bool) -> bool {
        let today = now.date();
        let day = match self.method {
            Some(method) if self.remind && method.daily() => !taken,
            _ => self.renewal_days().contains(&today),
        };
        day && now.time() >= self.time
    }

    fn renewal_days(&self) -> Vec<NaiveDate> {
        let (Some(method), Some(due), true) = (self.method, self.due, self.remind) else {
            return Vec::new();
        };
        if !method.renewed() {
            return Vec::new();
        }
        let ahead = method.lasts_years().then(|| due - Duration::days(REMIND_AHEAD_DAYS));
        ahead.into_iter().chain([due]).collect()
    }
}

/// The chosen purpose and what belongs to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aim {
    #[serde(default)]
    pub purpose: Purpose,
    /// For [`Purpose::Conceive`]: since when.
    #[serde(default)]
    pub since: Option<NaiveDate>,
    /// For [`Purpose::Prevent`].
    #[serde(default, skip_serializing_if = "Prevention::is_default")]
    pub prevention: Prevention,
    /// For [`Purpose::Pregnant`]. Stays after the end, whatever the purpose
    /// then is, until the period is back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pregnancy: Option<Pregnancy>,
}

impl Aim {
    /// Switch to `purpose` on `today`. Choosing the same one again keeps the
    /// date. `last_period` is the last period entered.
    pub fn switched(self, purpose: Purpose, today: NaiveDate, last_period: Option<NaiveDate>) -> Self {
        if purpose == self.purpose {
            return self;
        }
        let since = (purpose == Purpose::Conceive).then_some(today);
        let pregnancy = match self.pregnancy {
            // Ended by mistake a moment ago.
            Some(old) if purpose == Purpose::Pregnant && old.ended == Some(today) => {
                Some(Pregnancy { ended: None, ..old })
            }
            // Pregnant again before a period came.
            Some(old) if purpose == Purpose::Pregnant => {
                Some(Pregnancy { paused_before: Some(old.paused_from()), ..Pregnancy::new(today, None) })
            }
            None if purpose == Purpose::Pregnant => Some(Pregnancy::new(today, last_period)),
            // Chosen by mistake a moment ago.
            Some(old) if self.undoes_pregnancy(today) => {
                old.paused_before.map(|_| Pregnancy { ended: Some(today), ..old })
            }
            Some(old) => Some(Pregnancy { ended: old.ended.or(Some(today)), ..old }),
            None => None,
        };
        Self { purpose, since, prevention: Prevention::default(), pregnancy }
    }

    /// Whether another purpose now only takes back "I am pregnant" from the same
    /// day. Otherwise it means that the pregnancy has ended.
    pub fn undoes_pregnancy(&self, today: NaiveDate) -> bool {
        self.pregnant().is_some_and(|p| p.since == today)
    }

    /// The user said that the pregnancy has ended.
    pub fn ended(self, today: NaiveDate) -> Self {
        let pregnancy = self.pregnancy.map(|p| Pregnancy { ended: p.ended.or(Some(today)), ..p });
        Self { purpose: Purpose::Cycle, since: None, prevention: Prevention::default(), pregnancy }
    }

    /// A period began again on `first_day`. Also the time without cycles.
    pub fn period_back(self, first_day: NaiveDate) -> (Self, Option<Pause>) {
        let pause = self.pregnancy.and_then(|p| p.pause_until(first_day));
        (Self { pregnancy: None, ..self }, pause)
    }

    /// The pregnancy, while it lasts.
    pub fn pregnant(&self) -> Option<&Pregnancy> {
        self.pregnancy.as_ref().filter(|_| self.purpose == Purpose::Pregnant)
    }

    /// Whether no cycle runs: during a pregnancy and until the period is back.
    pub fn paused(&self) -> bool {
        self.pregnancy.is_some()
    }

    /// The details on contraception, if that is the purpose.
    pub fn preventing(&self) -> Option<&Prevention> {
        (self.purpose == Purpose::Prevent).then_some(&self.prevention)
    }

    /// Whether lengths are compared with what is usual. Hormones decide when
    /// bleeding comes, so the comparison would say nothing.
    pub fn compares_lengths(&self) -> bool {
        !self.preventing().and_then(|p| p.method).is_some_and(Method::hormonal)
    }

    /// Whether fertile days and ovulation are shown anywhere in the app.
    pub fn shows_fertile(&self) -> bool {
        self.preventing().and_then(|p| p.method).is_none_or(Method::shows_fertile)
    }
}

/// Months of trying after which a doctor's advice is suggested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    /// Six months: from age 35.
    HalfYear,
    /// A year: for everyone.
    Year,
}

/// What the Today screen says while the user wants to get pregnant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conceiving {
    /// First day on which a pregnancy test is reliable: the day the period is
    /// missed. With an expected range that is its last day.
    pub test_from: Option<NaiveDate>,
    /// The latest pregnancy test since the last period, and whether it was
    /// positive.
    pub test: Option<(NaiveDate, bool)>,
    pub advice: Option<Advice>,
}

/// A negative test says nothing about the time long after it.
const NEGATIVE_TEST_DAYS: i64 = 14;

pub fn conceiving(
    logs: &[DayLog],
    forecast: Option<&Forecast>,
    since: Option<NaiveDate>,
    today: NaiveDate,
) -> Conceiving {
    let last_period_day = logs
        .iter()
        .filter(|l| l.is_period() && l.flow != Flow::Spotting && l.date <= today)
        .map(|l| l.date)
        .max();
    let test = logs
        .iter()
        .filter(|l| l.date <= today && last_period_day.map_or(true, |bled| l.date > bled))
        .filter_map(|l| {
            let result = l.extra.get(PREGNANCY_TEST)?.as_str()?;
            Some((l.date, result == POSITIVE))
        })
        .max()
        .filter(|(date, positive)| *positive || (today - *date).num_days() <= NEGATIVE_TEST_DAYS);
    let advice = since.and_then(|since| {
        let after = |months| {
            since.checked_add_months(chrono::Months::new(months)).is_some_and(|date| today >= date)
        };
        if after(12) {
            Some(Advice::Year)
        } else if after(6) {
            Some(Advice::HalfYear)
        } else {
            None
        }
    });
    Conceiving {
        test_from: forecast
            .filter(|f| !f.stale)
            .map(|f| f.next_period_range.map_or(f.next_period, |(_, last)| last)),
        test,
        advice,
    }
}

/// Read a body temperature as typed, in °C or °F, with a point or a comma.
/// `Ok(None)` for an empty text, `Err` for anything that cannot be one.
pub fn parse_temperature(text: &str) -> Result<Option<f64>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let value: f64 = text.replace(',', ".").parse().map_err(|_| ())?;
    if (34.0..=43.0).contains(&value) || (93.0..=110.0).contains(&value) {
        Ok(Some(value))
    } else {
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predictions::{predict_forecast, Typical};

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn period(from: NaiveDate) -> Vec<DayLog> {
        (0..4)
            .map(|n| {
                let date = from + chrono::Duration::days(n);
                let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
                log.bleeding = true;
                log.flow = Flow::Moderate;
                log
            })
            .collect()
    }

    fn test_on(date: NaiveDate, result: &str) -> DayLog {
        let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
        log.set_attr(PREGNANCY_TEST, result.into());
        log
    }

    #[test]
    fn a_test_is_reliable_from_the_first_missed_day() {
        let logs = period(day(9, 1));
        let forecast = predict_forecast(&logs, &Typical::default(), day(9, 10)).unwrap();
        let got = conceiving(&logs, Some(&forecast), None, day(9, 10));
        assert_eq!(got.test_from, Some(day(9, 29)));
        let mut wide = forecast.clone();
        wide.next_period_range = Some((day(9, 26), day(10, 3)));
        assert_eq!(conceiving(&logs, Some(&wide), None, day(9, 10)).test_from, Some(day(10, 3)));
        wide.stale = true;
        assert_eq!(conceiving(&logs, Some(&wide), None, day(9, 10)).test_from, None);
    }

    #[test]
    fn a_result_counts_until_the_next_period_and_a_negative_one_fades() {
        let mut logs = period(day(9, 1));
        logs.push(test_on(day(9, 28), NEGATIVE));
        let test = |logs: &[DayLog], today| conceiving(logs, None, None, today).test;
        assert_eq!(test(&logs, day(9, 27)), None, "not yet");
        assert_eq!(test(&logs, day(9, 30)), Some((day(9, 28), false)));
        assert_eq!(test(&logs, day(10, 13)), None, "too long ago");
        logs.push(test_on(day(10, 2), POSITIVE));
        assert_eq!(test(&logs, day(11, 20)), Some((day(10, 2), true)));
        logs.extend(period(day(12, 1)));
        assert_eq!(test(&logs, day(12, 2)), None, "a period came");
    }

    #[test]
    fn advice_comes_after_half_a_year_and_a_year() {
        let advice = |today| conceiving(&[], None, Some(day(1, 31)), today).advice;
        assert_eq!(advice(day(7, 30)), None);
        assert_eq!(advice(day(7, 31)), Some(Advice::HalfYear));
        let next_year = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap();
        assert_eq!(advice(next_year), Some(Advice::Year));
    }

    #[test]
    fn switching_notes_the_day_once() {
        let first = Aim::default().switched(Purpose::Conceive, day(3, 1), None);
        assert_eq!(first.since, Some(day(3, 1)));
        assert_eq!(first.switched(Purpose::Conceive, day(5, 1), None), first);
        assert_eq!(first.switched(Purpose::Cycle, day(5, 1), None), Aim::default());
    }

    #[test]
    fn a_pregnancy_lasts_until_the_period_is_back() {
        let aim = Aim::default().switched(Purpose::Pregnant, day(3, 1), Some(day(2, 1)));
        assert_eq!(aim.pregnant().unwrap().last_period, Some(day(2, 1)));
        let ended = aim.ended(day(6, 1));
        assert!(ended.pregnant().is_none() && ended.paused());
        // Another purpose does not bring the period back.
        let preventing = ended.switched(Purpose::Prevent, day(6, 20), None);
        assert_eq!(preventing.pregnancy, ended.pregnancy);
        let (after, pause) = preventing.period_back(day(7, 10));
        assert!(!after.paused() && after.purpose == Purpose::Prevent);
        assert_eq!(pause, Some(Pause { from: day(2, 11), until: day(7, 10) }));
    }

    #[test]
    fn a_wrong_tap_on_the_same_day_is_taken_back() {
        let aim = Aim::default().switched(Purpose::Pregnant, day(3, 1), Some(day(2, 1)));
        assert_eq!(aim.switched(Purpose::Cycle, day(3, 1), None), Aim::default());
        assert_eq!(aim.switched(Purpose::Cycle, day(3, 2), None).pregnancy.unwrap().ended, Some(day(3, 2)));
        let ended = aim.ended(day(6, 1));
        assert_eq!(ended.switched(Purpose::Pregnant, day(6, 1), Some(day(2, 1))), aim);
        // Later it is another pregnancy: no week from the old one.
        let again = ended.switched(Purpose::Pregnant, day(6, 20), Some(day(2, 1)));
        let new = again.pregnant().unwrap();
        assert_eq!((new.due_date(), new.paused_from()), (None, day(2, 11)));
        assert!(again.switched(Purpose::Cycle, day(6, 20), None).paused(), "still no period");
    }

    fn prevention(method: Method) -> Prevention {
        Prevention::default().with_method(method)
    }

    fn times(p: &Prevention, now: NaiveDateTime) -> Vec<String> {
        p.reminder_times(now, false, 3).iter().map(|t| t.format("%m-%d %H:%M").to_string()).collect()
    }

    #[test]
    fn fertile_days_are_hidden_only_with_methods_that_work_all_the_time() {
        let shown: Vec<_> = Method::ALL.into_iter().filter(|m| m.shows_fertile()).collect();
        assert_eq!(
            shown,
            [Method::Condom, Method::Diaphragm, Method::Fam, Method::Other, Method::None]
        );
        let mut aim = Aim::default().switched(Purpose::Prevent, day(3, 1), None);
        assert!(aim.shows_fertile(), "nothing chosen yet");
        aim.prevention = prevention(Method::CopperIud);
        assert!(!aim.shows_fertile() && aim.compares_lengths(), "own cycle, own hormones");
        aim.prevention = prevention(Method::Pill);
        assert!(!aim.shows_fertile() && !aim.compares_lengths());
        aim = aim.switched(Purpose::Conceive, day(3, 2), None);
        assert!(aim.shows_fertile());
        assert_eq!(aim.prevention, Prevention::default(), "forgotten with the purpose");
    }

    #[test]
    fn the_pill_is_remembered_every_day_until_taken() {
        let mut p = prevention(Method::Pill);
        let noon = day(9, 1).and_hms_opt(12, 0, 0).unwrap();
        let night = day(9, 1).and_hms_opt(20, 0, 0).unwrap();
        assert_eq!(times(&p, noon), ["09-01 20:00", "09-02 20:00", "09-03 20:00"]);
        assert_eq!(times(&p, night), ["09-02 20:00", "09-03 20:00", "09-04 20:00"]);
        assert!(!p.reminds_now(noon, false));
        assert!(p.reminds_now(night, false));
        let tomorrow = day(9, 2).and_time(p.time);
        assert_eq!(p.reminder_times(noon, true, 1), [tomorrow], "taken today");
        assert!(!p.reminds_now(night, true));
        p.remind = false;
        assert!(times(&p, noon).is_empty());
        assert!(!p.reminds_now(night, false));
    }

    #[test]
    fn a_pill_counts_as_missed_for_one_day_only() {
        let p = prevention(Method::Pill);
        assert!(!p.missed_yesterday(&[], day(9, 5)), "never entered");
        let logs: Vec<DayLog> = [4, 5]
            .map(|d| {
                let mut log = DayLog::new(day(9, d), day(9, d).and_hms_opt(12, 0, 0).unwrap());
                log.set_attr(PILL, true.into());
                log
            })
            .into();
        let missed: Vec<u32> = (4..15).filter(|d| p.missed_yesterday(&logs, day(9, *d))).collect();
        assert_eq!(missed, [7]);
    }

    #[test]
    fn a_date_is_remembered_on_the_day_and_for_years_also_before() {
        let noon = day(9, 1).and_hms_opt(12, 0, 0).unwrap();
        let mut patch = prevention(Method::Patch);
        assert!(times(&patch, noon).is_empty(), "no date yet");
        patch.due = Some(day(10, 5));
        assert_eq!(times(&patch, noon), ["10-05 20:00"]);
        assert!(patch.reminds_now(day(10, 5).and_hms_opt(21, 0, 0).unwrap(), false));
        assert!(!patch.reminds_now(day(10, 6).and_hms_opt(21, 0, 0).unwrap(), false));
        let coil = Prevention { due: patch.due, ..prevention(Method::CopperIud) };
        assert_eq!(times(&coil, noon), ["09-07 20:00", "10-05 20:00"]);
        let condom = Prevention { due: patch.due, ..prevention(Method::Condom) };
        assert!(times(&condom, noon).is_empty());
    }

    #[test]
    fn another_method_starts_without_the_old_date() {
        let p = Prevention { due: Some(day(10, 5)), remind: false, ..prevention(Method::Patch) };
        assert_eq!(p.with_method(Method::Patch), p);
        let ring = p.with_method(Method::Ring);
        assert_eq!((ring.due, ring.remind), (None, false));
    }

    #[test]
    fn temperatures_in_both_units() {
        assert_eq!(parse_temperature(" 36,65 "), Ok(Some(36.65)));
        assert_eq!(parse_temperature("97.9"), Ok(Some(97.9)));
        assert_eq!(parse_temperature(""), Ok(None));
        for bad in ["3", "66", "abc", "36.6.1", "NaN", "inf"] {
            assert_eq!(parse_temperature(bad), Err(()), "{bad}");
        }
    }
}
