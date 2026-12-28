//! What Insights say about the entries beyond the cycle itself: when a symptom
//! usually comes, what a pregnancy looks like so far, and what is worth a note.
//!
//! Everything here counts the user's own entries. Nothing is a diagnosis or a
//! chance.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, NaiveDate};

use crate::model::{DayLog, Flow};
use crate::predictions::{
    completed_cycle_spans, cycle_ring_state, finished_periods, mood_score, period_clusters, test_of_cycle,
    CyclePhase, CycleRingState, Typical,
};
use crate::pregnancy::Pregnancy;
use crate::symptom::Symptom::{self, *};

/// So many of the latest cycles in a row must have it.
const PATTERN_CYCLES: usize = 3;
/// It must begin within so many days of the cycle.
const PATTERN_WIDTH: u32 = 4;
/// How far the forecast looks.
const FORECAST_DAYS: u32 = 7;
const FORECAST_ROWS: usize = 3;

/// A symptom that began around the same days in the latest cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymptomForecast {
    pub symptom: Symptom,
    pub in_days: u32,
    /// Days of the cycle on which it began.
    pub from_day: u32,
    pub to_day: u32,
    /// The latest cycles in a row that had it.
    pub cycles: usize,
}

/// Which symptoms usually come within the next days, soonest first.
pub fn symptom_forecast(history: &[DayLog], typical: &Typical, today: NaiveDate) -> Vec<SymptomForecast> {
    let past: Vec<DayLog> = history.iter().filter(|l| l.date <= today).cloned().collect();
    let CycleRingState::Active(ring) = cycle_ring_state(&past, typical, today) else {
        return Vec::new();
    };
    if ring.days_late > 0 {
        return Vec::new();
    }
    // Only the cycles since the last pregnancy, latest first.
    let clusters = period_clusters(&past);
    let Some(since) = clusters.last().and_then(|last| clusters.iter().find(|c| c.run == last.run)) else {
        return Vec::new();
    };
    let mut cycles: Vec<_> = completed_cycle_spans(&clusters).filter(|(start, _)| *start >= since.start).collect();
    cycles.reverse();
    if cycles.len() < PATTERN_CYCLES {
        return Vec::new();
    }

    let mut dates: BTreeMap<Symptom, BTreeSet<NaiveDate>> = BTreeMap::new();
    for log in past.iter().filter(|l| l.run.is_some()) {
        for symptom in log.counted() {
            dates.entry(symptom).or_default().insert(log.date);
        }
    }
    let now = ring.today_cycle_day;
    let mut found: Vec<SymptomForecast> = dates
        .iter()
        .filter_map(|(&symptom, days)| {
            let begins = |start: NaiveDate, end: NaiveDate| -> Vec<u32> {
                days.range(start..end)
                    .filter(|day| !days.contains(&(**day - Duration::days(1))))
                    .map(|day| (*day - start).num_days() as u32 + 1)
                    .collect()
            };
            let per_cycle: Vec<Vec<u32>> = cycles.iter().map(|&(start, end)| begins(start, end)).collect();
            let current = begins(ring.cycle_start, today + Duration::days(1));
            windows(&per_cycle)
                .into_iter()
                .filter_map(|w| {
                    let in_days = if w.to >= now {
                        // It is already there.
                        if current.iter().any(|day| (w.from.saturating_sub(PATTERN_WIDTH)..=w.to).contains(day)) {
                            return None;
                        }
                        w.middle.saturating_sub(now)
                    } else {
                        ring.expected_cycle_days.saturating_sub(now) + w.middle
                    };
                    (in_days <= FORECAST_DAYS).then_some(SymptomForecast {
                        symptom,
                        in_days,
                        from_day: w.from,
                        to_day: w.to,
                        cycles: w.cycles,
                    })
                })
                .min_by_key(|f| f.in_days)
        })
        .collect();
    found.sort_by_key(|f| (f.in_days, std::cmp::Reverse(f.cycles), f.symptom));
    found.truncate(FORECAST_ROWS);
    found
}

struct Window {
    from: u32,
    to: u32,
    middle: u32,
    cycles: usize,
}

/// Days of the cycle around which it began in each of the latest cycles.
/// `begins` has the days for each cycle, latest cycle first.
fn windows(begins: &[Vec<u32>]) -> Vec<Window> {
    let candidates: BTreeSet<u32> = begins.iter().take(PATTERN_CYCLES).flatten().copied().collect();
    let mut found: Vec<Window> = Vec::new();
    for from in candidates {
        if found.last().is_some_and(|w| from <= w.to) {
            continue;
        }
        let range = from..from + PATTERN_WIDTH;
        let mut days: Vec<u32> = begins
            .iter()
            .map_while(|cycle| cycle.iter().copied().find(|day| range.contains(day)))
            .collect();
        if days.len() < PATTERN_CYCLES {
            continue;
        }
        days.sort_unstable();
        found.push(Window {
            from: days[0],
            to: days[days.len() - 1],
            middle: days[days.len() / 2],
            cycles: days.len(),
        });
    }
    found
}

const SHORT_AFTER_TEST: u32 = 10;

/// Days from the positive ovulation test of a cycle to the next period, oldest
/// first. Cycles without a test are left out.
pub fn test_to_period(history: &[DayLog], today: NaiveDate) -> Vec<u32> {
    let past: Vec<DayLog> = history.iter().filter(|l| l.date <= today).cloned().collect();
    let clusters = period_clusters(&past);
    completed_cycle_spans(&clusters)
        .filter_map(|(start, end)| Some((end - test_of_cycle(&past, start, end)?).num_days() as u32))
        .collect()
}

/// Whether that time was short in several cycles, up to the latest.
pub fn short_after_test(days: &[u32]) -> bool {
    days.len() >= 2 && days[days.len() - 2..].iter().all(|d| *d < SHORT_AFTER_TEST)
}

/// On how many estimated fertile days of this cycle something was logged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FertileDays {
    pub sex: usize,
    pub insemination: usize,
    pub either: usize,
    /// All of them lie behind.
    pub over: bool,
}

/// `None` before the first fertile day, or without an estimate.
pub fn fertile_days(history: &[DayLog], ring: &CycleRingState, today: NaiveDate) -> Option<FertileDays> {
    let CycleRingState::Active(ring) = ring else { return None };
    let arc = ring.arcs.iter().find(|arc| arc.phase == CyclePhase::Fertile)?;
    let date = |day: u32| ring.cycle_start + Duration::days(day as i64 - 1);
    let (first, last) = (date(arc.from_day), date(arc.to_day));
    if today < first {
        return None;
    }
    let mut found = FertileDays { over: today > last, ..FertileDays::default() };
    for log in history.iter().filter(|l| l.date >= first && l.date <= last.min(today)) {
        let (sex, insemination) = (had_sex(log), log.has(Insemination));
        found.sex += usize::from(sex);
        found.insemination += usize::from(insemination);
        found.either += usize::from(sex || insemination);
    }
    Some(found)
}

/// Sex that can lead to a pregnancy. The tile alone counts as long as no detail
/// says otherwise.
fn had_sex(log: &DayLog) -> bool {
    log.has_any(&[SexUnprotected, SexWithdrawal])
        || (log.has(Sex) && !log.has_any(&[SexProtected, Insemination, EmergencyContraception]))
}

/// Heavy bleeding with large clots in at least two of the last three periods.
pub fn heavy_with_clots(history: &[DayLog], today: NaiveDate) -> bool {
    let past: Vec<DayLog> = history.iter().filter(|l| l.date <= today).cloned().collect();
    let clusters = period_clusters(&past);
    let heavy = finished_periods(&clusters, today).rev().take(3).filter(|period| {
        let days = || past.iter().filter(|l| l.date >= period.first_bleed && l.date <= period.last_bleed);
        days().any(|l| l.flow as i64 >= Flow::Heavy as i64) && days().any(|l| l.has(ClotsLarge))
    });
    heavy.count() >= 2
}

/// Side effects are mentioned for so long after a hormonal method was chosen.
const SETTLING_DAYS: i64 = 92;

/// Whether typical side effects were entered on several of the last days, in the
/// first months with a hormonal method that was chosen on `since`. Migraine and
/// leg pain are left out on purpose: they must never be called harmless.
pub fn may_be_side_effects(history: &[DayLog], since: NaiveDate, today: NaiveDate) -> bool {
    const TYPICAL: [Symptom; 4] = [Nausea, Breasts, Headache, Bloating];
    if (today - since).num_days() > SETTLING_DAYS {
        return false;
    }
    let days = history.iter().filter(|l| {
        l.date >= since
            && l.date <= today
            && (today - l.date).num_days() < 14
            && !l.has_any(&[Migraine, LegAche])
            && (l.has(MoodSwings) || l.counted().iter().any(|s| TYPICAL.contains(s)))
    });
    days.count() >= 3
}

/// Vomiting on at least two of three days up to `day`.
pub fn repeated_vomiting(history: &[DayLog], day: NaiveDate) -> bool {
    let days: BTreeSet<_> = history
        .iter()
        .filter(|l| (0..3).contains(&(day - l.date).num_days()) && l.has(Vomiting))
        .map(|l| l.date)
        .collect();
    days.len() >= 2
}

const RECENT_DAYS: i64 = 28;
const RECENT_ROWS: usize = 4;

/// How often something was logged lately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub symptom: Symptom,
    /// Logged days in each of the last weeks, oldest first.
    pub weeks: Vec<u32>,
}

impl Recent {
    pub fn days(&self) -> u32 {
        self.weeks.iter().sum()
    }
}

/// What was logged during a pregnancy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PregnancyInsights {
    /// How many days `recent` looks back: 28, fewer at the beginning.
    pub days: u32,
    pub recent: Vec<Recent>,
    pub feelings: Vec<Recent>,
    /// Logged days per trimester. Empty without a date to count from.
    pub trimesters: Vec<(Symptom, [usize; 3])>,
    /// Mean mood per completed week, only with a date to count from.
    pub mood: Vec<(u32, f64)>,
    pub mood_entries: usize,
}

impl PregnancyInsights {
    pub fn is_empty(&self) -> bool {
        self.recent.is_empty() && self.feelings.is_empty() && self.trimesters.is_empty() && self.mood_entries == 0
    }

    /// A curve needs entries from two weeks at least.
    pub fn enough_mood(&self) -> bool {
        self.mood.len() >= 2 && self.mood_entries >= 3
    }
}

/// Completed weeks 0 to 13, 14 to 27, and from 28 on (ACOG).
fn trimester(week: u32) -> usize {
    match week {
        0..=13 => 0,
        14..=27 => 1,
        _ => 2,
    }
}

pub fn pregnancy_insights(history: &[DayLog], pregnancy: &Pregnancy, today: NaiveDate) -> PregnancyInsights {
    let start = pregnancy.paused_from();
    let days = ((today - start).num_days() + 1).clamp(1, RECENT_DAYS);
    let weeks = (days as usize).div_ceil(7);
    let logs = || history.iter().filter(|l| l.date >= start && l.date <= today);
    let week_of = |date| pregnancy.day(date).map(|day| (day / 7) as u32);

    let recent = |of: &dyn Fn(&DayLog) -> BTreeSet<Symptom>| -> Vec<Recent> {
        let mut counts: BTreeMap<Symptom, Vec<u32>> = BTreeMap::new();
        for log in logs().filter(|l| (today - l.date).num_days() < days) {
            let index = weeks - 1 - (today - log.date).num_days() as usize / 7;
            for symptom in of(log) {
                counts.entry(symptom).or_insert_with(|| vec![0; weeks])[index] += 1;
            }
        }
        let mut rows: Vec<_> = counts.into_iter().map(|(symptom, weeks)| Recent { symptom, weeks }).collect();
        rows.sort_by_key(|row| (std::cmp::Reverse(row.days()), row.symptom));
        rows.truncate(RECENT_ROWS);
        rows
    };
    let feelings = |log: &DayLog| log.symptoms.iter().copied().filter(|s| s.is_feeling()).collect();

    let mut by_trimester: BTreeMap<Symptom, [usize; 3]> = BTreeMap::new();
    let mut moods: BTreeMap<u32, (f64, usize)> = BTreeMap::new();
    let mut mood_entries = 0;
    for log in logs() {
        let score = mood_score(&log.mood);
        mood_entries += usize::from(score.is_some());
        let Some(week) = week_of(log.date) else { continue };
        for symptom in log.counted() {
            by_trimester.entry(symptom).or_default()[trimester(week)] += 1;
        }
        if let Some(score) = score {
            let entry = moods.entry(week).or_default();
            *entry = (entry.0 + score, entry.1 + 1);
        }
    }
    let mut trimesters: Vec<_> = by_trimester.into_iter().collect();
    trimesters.sort_by_key(|(symptom, counts)| (std::cmp::Reverse(counts.iter().sum::<usize>()), *symptom));
    trimesters.truncate(RECENT_ROWS);

    PregnancyInsights {
        days: days as u32,
        recent: recent(&DayLog::counted),
        feelings: recent(&feelings),
        trimesters,
        mood: moods.into_iter().map(|(week, (sum, n))| (week, sum / n as f64)).collect(),
        mood_entries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symptom::{Group, Severity};

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn log(date: NaiveDate, symptoms: &[Symptom]) -> DayLog {
        let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
        log.symptoms = symptoms.to_vec();
        log
    }

    /// Periods of four days every 28 days from 1 January, and on some days of
    /// each cycle something more.
    fn cycles(n: i64, more: &[(i64, Symptom)]) -> Vec<DayLog> {
        let mut logs: BTreeMap<NaiveDate, DayLog> = BTreeMap::new();
        for cycle in 0..n {
            let start = day(1, 1) + Duration::days(28 * cycle);
            for i in 0..4 {
                let date = start + Duration::days(i);
                logs.entry(date).or_insert_with(|| log(date, &[])).set_flow(Flow::Moderate);
            }
            for (at, symptom) in more {
                let date = start + Duration::days(at - 1);
                logs.entry(date).or_insert_with(|| log(date, &[])).symptoms.push(*symptom);
            }
        }
        logs.into_values().collect()
    }

    fn on(cycle: i64, at: i64) -> NaiveDate {
        day(1, 1) + Duration::days(28 * cycle + at - 1)
    }

    #[test]
    fn a_symptom_is_expected_when_every_recent_cycle_had_it() {
        let mut logs = cycles(5, &[(1, Cramps), (24, Headache), (25, Headache)]);
        let typical = Typical::default();
        logs.retain(|l| l.date <= on(4, 4));
        let forecast = |logs: &[DayLog], at| symptom_forecast(logs, &typical, on(4, at));
        assert!(forecast(&logs, 10).is_empty(), "too far away");
        let soon = forecast(&logs, 21);
        let headache = SymptomForecast { symptom: Headache, in_days: 3, from_day: 24, to_day: 24, cycles: 4 };
        assert_eq!(soon, [headache]);
        // The next period brings the cramps.
        let both = forecast(&logs, 23);
        assert_eq!(both[1].symptom, Cramps);
        assert_eq!((both[1].in_days, both[1].from_day), (6, 1));
        // Once it is there, it needs no forecast.
        logs.push(log(on(4, 23), &[Headache]));
        assert!(forecast(&logs, 23).iter().all(|f| f.symptom != Headache));
    }

    #[test]
    fn one_cycle_without_it_ends_the_pattern() {
        let mut logs = cycles(5, &[(24, Headache)]);
        logs.retain(|l| l.date != on(3, 24) && l.date <= on(4, 4));
        assert!(symptom_forecast(&logs, &Typical::default(), on(4, 22)).is_empty());
        let mut few = cycles(3, &[(24, Headache)]);
        few.retain(|l| l.date <= on(2, 4));
        assert!(symptom_forecast(&few, &Typical::default(), on(2, 22)).is_empty(), "two cycles only");
    }

    #[test]
    fn the_time_after_a_test_needs_a_test_and_a_period() {
        let mut logs = cycles(4, &[(15, OvulationPositive), (16, OvulationPositive)]);
        assert_eq!(test_to_period(&logs, on(3, 5)), [14, 14, 14]);
        assert!(!short_after_test(&[14, 9]) && !short_after_test(&[9]) && short_after_test(&[14, 9, 8]));
        logs.retain(|l| l.date < on(1, 10) || l.date > on(1, 20));
        assert_eq!(test_to_period(&logs, on(3, 5)), [14, 14]);
    }

    #[test]
    fn fertile_days_count_what_can_lead_to_a_pregnancy() {
        let mut logs = cycles(3, &[]);
        let ring = |logs: &[DayLog], at| cycle_ring_state(logs, &Typical::default(), on(2, at));
        let CycleRingState::Active(active) = ring(&logs, 20) else { panic!("active") };
        let arc = active.arcs.iter().find(|a| a.phase == CyclePhase::Fertile).unwrap();
        let first = arc.from_day as i64;
        logs.push(log(on(2, first), &[Sex]));
        logs.push(log(on(2, first + 1), &[Sex, SexProtected]));
        logs.push(log(on(2, first + 2), &[Sex, Insemination]));
        logs.push(log(on(2, first + 3), &[SexUnprotected, Insemination]));
        let count = |at| fertile_days(&logs, &ring(&logs, at), on(2, at));
        assert_eq!(count(first - 1), None);
        assert_eq!(count(first), Some(FertileDays { sex: 1, insemination: 0, either: 1, over: false }));
        let end = arc.to_day as i64 + 1;
        assert_eq!(count(end), Some(FertileDays { sex: 2, insemination: 2, either: 3, over: true }));
    }

    #[test]
    fn heavy_periods_need_large_clots_more_than_once() {
        let mut logs = cycles(3, &[(2, ClotsLarge)]);
        assert!(!heavy_with_clots(&logs, on(2, 10)), "not heavy");
        for l in &mut logs {
            if l.has(ClotsLarge) {
                l.flow = Flow::Heavy;
            }
        }
        assert!(heavy_with_clots(&logs, on(2, 10)));
        assert!(!heavy_with_clots(&logs, on(0, 10)), "one period");
    }

    #[test]
    fn a_migraine_is_no_harmless_side_effect() {
        let logs = |s: Symptom| -> Vec<_> { (1..4).map(|d| log(day(5, d), &[s])).collect() };
        assert!(may_be_side_effects(&logs(Headache), day(4, 20), day(5, 4)));
        assert!(!may_be_side_effects(&logs(Migraine), day(4, 20), day(5, 4)));
        assert!(!may_be_side_effects(&logs(Headache), day(1, 1), day(5, 4)), "long since used to it");
        assert!(!may_be_side_effects(&logs(Headache), day(5, 2), day(5, 4)), "before the method");
    }

    #[test]
    fn vomiting_twice_in_three_days_is_repeated() {
        let logs = [log(day(5, 1), &[Vomiting]), log(day(5, 3), &[Vomiting])];
        assert!(repeated_vomiting(&logs, day(5, 3)));
        assert!(!repeated_vomiting(&logs, day(5, 2)) && !repeated_vomiting(&logs, day(5, 4)));
    }

    #[test]
    fn a_pregnancy_is_counted_by_week_and_trimester() {
        let pregnancy = Pregnancy::new(day(2, 1), Some(day(1, 1)));
        let mut logs = vec![log(day(1, 2), &[Cramps])];
        // Weeks 13 and 14.
        for (date, mood) in [(day(4, 8), "mood.low"), (day(4, 9), "mood.good"), (day(4, 10), "mood.good")] {
            let mut l = log(date, &[Nausea, Hopeful, BabyMoves]);
            l.set_severity(Group::Nausea, Some(Severity::Mild));
            l.mood = mood.into();
            logs.push(l);
        }
        let ins = pregnancy_insights(&logs, &pregnancy, day(4, 12));
        assert_eq!(ins.days, 28);
        assert_eq!(ins.recent, [Recent { symptom: Nausea, weeks: vec![0, 0, 0, 3] }]);
        assert_eq!(ins.feelings[0].symptom, Hopeful);
        assert_eq!(ins.trimesters, [(Nausea, [1, 2, 0])], "nothing from the last period");
        assert_eq!(ins.mood, [(13, 2.0), (14, 5.0)]);
        assert!(ins.enough_mood());

        // Without a date there are no weeks, and at first fewer than 28 days.
        let undated = Pregnancy::new(day(4, 5), None);
        let ins = pregnancy_insights(&logs, &undated, day(4, 15));
        assert_eq!((ins.days, ins.recent[0].weeks.clone()), (11, vec![1, 2]));
        assert!(ins.trimesters.is_empty() && !ins.enough_mood() && !ins.is_empty());
        assert!(pregnancy_insights(&[], &undated, day(4, 14)).is_empty());
    }
}
