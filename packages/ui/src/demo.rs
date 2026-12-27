//! Sample data for the demo mode: about six months for each of the four
//! purposes, always up to today. No notes, because those would have to be in
//! the language of the app.

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use menstrual_core::model::{DayLog, Flow, Symptom};
use menstrual_core::pregnancy::Pregnancy;
use menstrual_core::purpose::{
    Aim, Method, Prevention, Purpose, MUCUS, NEGATIVE, OVULATION_TEST, PILL, POSITIVE, PREGNANCY_TEST,
    SEX, TEMPERATURE,
};

use Symptom::*;

const GOOD: &str = "mood.good";
const OKAY: &str = "mood.okay";
const NEUTRAL: &str = "mood.neutral";
const LOW: &str = "mood.low";
const SAD: &str = "mood.sad";

/// Bleeding of one period; cycles take turns.
const PERIODS: [&[Flow]; 3] = [
    &[Flow::Moderate, Flow::Heavy, Flow::Moderate, Flow::Light, Flow::Spotting],
    &[Flow::Light, Flow::Heavy, Flow::Heavy, Flow::Moderate, Flow::Light, Flow::Spotting],
    &[Flow::Moderate, Flow::Heavy, Flow::Moderate, Flow::Light],
];

/// The entries and the purpose that go together.
pub(crate) struct Demo {
    pub logs: Vec<DayLog>,
    pub aim: Aim,
}

pub(crate) fn demo(purpose: Purpose, today: NaiveDate) -> Demo {
    match purpose {
        Purpose::Cycle => cycle(today),
        Purpose::Conceive => conceive(today),
        Purpose::Prevent => prevent(today),
        Purpose::Pregnant => pregnant(today),
    }
}

/// Entries by day. Days after today are dropped.
struct Diary {
    today: NaiveDate,
    days: BTreeMap<NaiveDate, DayLog>,
}

impl Diary {
    fn new(today: NaiveDate) -> Self {
        Self { today, days: BTreeMap::new() }
    }

    fn on(&mut self, date: NaiveDate, enter: impl FnOnce(&mut DayLog)) {
        if date <= self.today {
            let log = self.days.entry(date).or_insert_with(|| {
                DayLog::new(date, date.and_hms_opt(20, 0, 0).unwrap_or_default())
            });
            enter(log);
        }
    }

    fn feel(&mut self, date: NaiveDate, mood: &str, symptoms: &[Symptom]) {
        self.on(date, |log| {
            log.mood = mood.into();
            log.symptoms = symptoms.to_vec();
        });
    }

    fn attr(&mut self, date: NaiveDate, key: &str, value: impl Into<serde_json::Value>) {
        self.on(date, |log| log.set_attr(key, value.into()));
    }

    fn bleed(&mut self, start: NaiveDate, flows: &[Flow]) {
        for (date, flow) in start.iter_days().zip(flows) {
            self.on(date, |log| {
                log.bleeding = true;
                log.flow = *flow;
            });
        }
    }

    fn demo(self, aim: Aim) -> Demo {
        Demo { logs: self.days.into_values().collect(), aim }
    }
}

/// First day and length of each cycle, oldest first. The last one began
/// `running` days ago; its length is only the plan for it.
fn cycles(today: NaiveDate, running: i64, lengths: &[i64]) -> Vec<(NaiveDate, i64)> {
    let mut start = today - Duration::days(running);
    let mut out = Vec::new();
    for (n, &length) in lengths.iter().rev().enumerate() {
        if n > 0 {
            start -= Duration::days(length);
        }
        out.push((start, length));
    }
    out.reverse();
    out
}

/// The first half of cycle `n`: the period and the days up to ovulation.
fn first_half(diary: &mut Diary, n: usize, start: NaiveDate, length: i64) {
    let at = |day: i64| start + Duration::days(day);
    let ovulation = length - 14;
    diary.bleed(start, PERIODS[n % PERIODS.len()]);
    diary.feel(at(0), OKAY, &[Cramps]);
    diary.feel(at(1), LOW, if n % 2 == 0 { &[Cramps, Fatigue, Headache] } else { &[Cramps, Fatigue] });
    diary.feel(at(2), if n % 3 == 0 { LOW } else { NEUTRAL }, &[Cramps, Fatigue]);
    diary.feel(at(3), OKAY, if n % 2 == 0 { &[Cramps] } else { &[] });
    diary.feel(at(4), OKAY, &[]);
    for day in (6 + n as i64 % 2..ovulation - 2).step_by(2) {
        diary.feel(at(day), if day % 3 == 0 { OKAY } else { GOOD }, &[]);
    }
    for day in ovulation - 2..=ovulation {
        diary.feel(at(day), GOOD, &[Libido]);
    }
}

/// The second half, with symptoms that build up towards the next period.
fn second_half(diary: &mut Diary, n: usize, start: NaiveDate, length: i64) {
    let at = |day: i64| start + Duration::days(day);
    for day in (length - 12..length - 7).step_by(2) {
        diary.feel(at(day), if n % 2 == 0 { OKAY } else { GOOD }, &[]);
    }
    let build_up: [(&str, &[Symptom]); 7] = [
        (OKAY, &[Bloating]),
        (NEUTRAL, &[Bloating, Acne]),
        (OKAY, &[Bloating, Cravings]),
        (NEUTRAL, &[BreastsTenderness, Bloating]),
        (LOW, &[BreastsTenderness, MoodSwings, Headache]),
        (if n % 3 == 1 { SAD } else { LOW }, &[MoodSwings, Fatigue, Cravings]),
        (NEUTRAL, &[Fatigue, Cramps]),
    ];
    for (i, (mood, symptoms)) in build_up.into_iter().enumerate() {
        // Nobody enters something every single day.
        if (i + n) % 6 != 0 {
            diary.feel(at(length - 7 + i as i64), mood, symptoms);
        }
    }
}

/// Following the cycle: a week before the next period. The lengths differ as
/// much as they can while the cycle still counts as regular.
fn cycle(today: NaiveDate) -> Demo {
    let mut diary = Diary::new(today);
    for (n, (start, length)) in cycles(today, 21, &[27, 31, 25, 29, 32, 26, 28]).into_iter().enumerate() {
        first_half(&mut diary, n, start, length);
        second_half(&mut diary, n, start, length);
    }
    diary.demo(Aim::default())
}

/// Getting pregnant: in the fertile days, for five months, with temperature,
/// cervical mucus and tests.
fn conceive(today: NaiveDate) -> Demo {
    const WOBBLE: [i64; 7] = [0, 5, -4, 3, -2, 6, -5];
    let mut diary = Diary::new(today);
    let since = today - Duration::days(150);
    for (n, (start, length)) in cycles(today, 11, &[28, 29, 28, 27, 30, 28, 28]).into_iter().enumerate() {
        let at = |day: i64| start + Duration::days(day);
        let ovulation = length - 14;
        first_half(&mut diary, n, start, length);
        second_half(&mut diary, n, start, length);
        if at(length) <= since {
            continue;
        }
        for day in 0..length {
            if (day + n as i64) % 8 != 5 {
                let base = if day <= ovulation { 3645 } else { 3680 };
                let hundredths = base + WOBBLE[(day as usize * 3 + n) % WOBBLE.len()];
                diary.attr(at(day), TEMPERATURE, hundredths as f64 / 100.0);
            }
            let mucus = match day - ovulation {
                d if day >= 6 && d < -7 => "dry",
                -7 | -6 | 1 => "sticky",
                -5 | -4 => "creamy",
                -3..=0 => "stretchy",
                3 | 6 => "dry",
                _ => continue,
            };
            diary.attr(at(day), MUCUS, mucus);
        }
        for before in 1..=4 {
            let result = if before == 1 { POSITIVE } else { NEGATIVE };
            diary.attr(at(ovulation - before), OVULATION_TEST, result);
        }
        for day in [ovulation - 5, ovulation - 3, ovulation - 1, ovulation + 5] {
            diary.attr(at(day), SEX, true);
        }
        if length >= 29 {
            diary.attr(at(length - 1), PREGNANCY_TEST, NEGATIVE);
        }
    }
    diary.demo(Aim { purpose: Purpose::Conceive, since: Some(since), ..Aim::default() })
}

/// Not getting pregnant: with the pill, so bleeding comes like clockwork, is
/// lighter and brings few symptoms. Today's pill is still to be marked.
fn prevent(today: NaiveDate) -> Demo {
    let mut diary = Diary::new(today);
    for (n, (start, length)) in cycles(today, 17, &[28; 7]).into_iter().enumerate() {
        let at = |day: i64| start + Duration::days(day);
        let light = [Flow::Light, Flow::Moderate, Flow::Light, Flow::Spotting];
        diary.bleed(start, &light[..4 - n % 2]);
        diary.feel(at(0), OKAY, if n % 2 == 0 { &[Cramps] } else { &[Headache] });
        diary.feel(at(1), NEUTRAL, &[Cramps]);
        diary.feel(at(2), OKAY, &[]);
        for day in (5 + n as i64 % 3..length - 3).step_by(3) {
            diary.feel(at(day), if day % 2 == 0 { GOOD } else { OKAY }, &[]);
        }
        diary.feel(at(length - 2), NEUTRAL, if n % 3 == 0 { &[Headache, Fatigue] } else { &[Fatigue] });
        // Bleeding starts in the week without pills.
        for day in 4..length - 3 {
            if at(day) < today {
                diary.attr(at(day), PILL, true);
            }
        }
    }
    let prevention = Prevention { method: Some(Method::Pill), ..Prevention::default() };
    diary.demo(Aim { purpose: Purpose::Prevent, prevention, ..Aim::default() })
}

/// Being pregnant: 14 weeks and 2 days, after three cycles.
fn pregnant(today: NaiveDate) -> Demo {
    let mut diary = Diary::new(today);
    let all = cycles(today, 14 * 7 + 2, &[28, 29, 28, 28]);
    let (last, _) = all[all.len() - 1];
    for (n, &(start, length)) in all.iter().enumerate() {
        first_half(&mut diary, n, start, length);
        if start != last {
            second_half(&mut diary, n, start, length);
        }
    }
    let at = |day: i64| last + Duration::days(day);
    let tested = at(30);
    diary.feel(at(26), OKAY, &[BreastsTenderness]);
    diary.feel(at(28), NEUTRAL, &[BreastsTenderness, Fatigue]);
    diary.feel(tested, GOOD, &[BreastsTenderness, Fatigue]);
    diary.attr(tested, PREGNANCY_TEST, POSITIVE);
    // Nausea and tiredness are strongest up to week 12 and then fade.
    for day in (32..=14 * 7 + 1).step_by(2) {
        let (mood, symptoms): (_, &[Symptom]) = match (day / 7, day % 3) {
            (..=5, 0) => (OKAY, &[Fatigue, BreastsTenderness]),
            (..=5, _) => (NEUTRAL, &[Fatigue, Nausea]),
            (6..=9, 0) => (LOW, &[Nausea, Fatigue, MoodSwings]),
            (6..=9, 1) => (NEUTRAL, &[Nausea, Fatigue]),
            (6..=9, _) => (OKAY, &[Nausea, BreastsTenderness]),
            (10..=11, 0) => (OKAY, &[Nausea, Fatigue]),
            (10..=11, _) => (OKAY, &[Fatigue, Cravings]),
            (_, 0) => (OKAY, &[Cravings]),
            _ => (GOOD, &[]),
        };
        diary.feel(at(day), mood, symptoms);
    }
    let pregnancy = Some(Pregnancy::new(tested, Some(last)));
    diary.demo(Aim { purpose: Purpose::Pregnant, pregnancy, ..Aim::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use menstrual_core::predictions::{period_starts, predict_forecast, Confidence, Typical};
    use menstrual_core::pregnancy::{bled_lately, mark_runs, Progress};
    use menstrual_core::purpose::conceiving;

    const ALL: [Purpose; 4] = [Purpose::Cycle, Purpose::Conceive, Purpose::Prevent, Purpose::Pregnant];

    /// The turn of the year and a leap day are in between.
    fn some_days() -> [NaiveDate; 3] {
        [(2026, 12, 27), (2028, 3, 1), (2027, 7, 15)].map(|(y, m, d)| NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    #[test]
    fn every_purpose_has_about_six_months_up_to_today() {
        for today in some_days() {
            for purpose in ALL {
                let demo = demo(purpose, today);
                assert_eq!(demo.aim.purpose, purpose);
                assert!(demo.logs.iter().all(|l| l.date <= today), "{purpose:?} has future days");
                let days = (today - demo.logs[0].date).num_days();
                assert!((175..=195).contains(&days), "{purpose:?} covers {days} days");
                assert!(demo.logs.len() > 70, "{purpose:?} has {} entries", demo.logs.len());
                for log in &demo.logs {
                    assert_eq!(log.bleeding, log.flow != Flow::None, "{}", log.date);
                    let known = crate::calendar::mood_options().iter().any(|(_, key)| *key == log.mood);
                    assert!(known || log.mood.is_empty(), "{}", log.mood);
                }
            }
        }
    }

    #[test]
    fn following_the_cycle_has_a_good_forecast() {
        let today = some_days()[0];
        let logs = cycle(today).logs;
        assert_eq!(period_starts(&logs).len(), 7);
        let forecast = predict_forecast(&logs, &Typical::default(), today).unwrap();
        assert_eq!(forecast.confidence, Confidence::High);
        assert!((5..=9).contains(&(forecast.next_period - today).num_days()));
    }

    #[test]
    fn getting_pregnant_is_in_the_fertile_days_and_brings_no_advice_yet() {
        for today in some_days() {
            let Demo { logs, aim } = conceive(today);
            let forecast = predict_forecast(&logs, &Typical::default(), today).unwrap();
            assert!(forecast.fertile_window_start.unwrap() <= today);
            assert!(today <= forecast.fertile_window_end.unwrap());
            let now = conceiving(&logs, Some(&forecast), aim.since, today);
            assert_eq!((now.advice, now.test), (None, None));
            for key in [TEMPERATURE, MUCUS, OVULATION_TEST, PREGNANCY_TEST, SEX] {
                assert!(logs.iter().any(|l| l.extra.contains_key(key)), "{key}");
            }
        }
    }

    #[test]
    fn on_the_pill_every_bleeding_comes_after_28_days() {
        let today = some_days()[0];
        let Demo { logs, aim } = prevent(today);
        let starts = period_starts(&logs);
        assert!(starts.windows(2).all(|w| (w[1] - w[0]).num_days() == 28));
        assert!(!aim.shows_fertile());
        assert!(!aim.prevention.missed_yesterday(&logs, today));
        assert!(!logs.iter().any(|l| l.date == today && l.pill_taken()), "still to be entered");
        assert!(logs.iter().any(|l| l.date == today - Duration::days(1) && l.pill_taken()));
    }

    #[test]
    fn being_pregnant_has_three_cycles_and_no_bleeding_since() {
        let today = some_days()[0];
        let Demo { mut logs, aim } = pregnant(today);
        let pregnancy = aim.pregnant().unwrap();
        assert_eq!(pregnancy.progress(today), Progress::Week { weeks: 14, days: 2 });
        mark_runs(&mut logs, &[], Some(pregnancy.paused_from()));
        assert_eq!(period_starts(&logs).len(), 4);
        assert!(logs.iter().all(|l| l.run.is_some() || !l.bleeding));
        assert!(!bled_lately(&logs, today, Flow::None));
    }
}
