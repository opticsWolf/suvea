//! The doctor's report: what was entered in a time span, summed up for a
//! medical appointment.
//!
//! It holds entries and what can be counted from them. Forecasts and estimates
//! are left out, and nothing is judged. How it looks is up to the app.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, Months, NaiveDate};

use crate::model::{DayLog, Flow};
use crate::predictions::{completed_cycle_spans, finished_periods, mood_score, period_clusters, PeriodCluster};
use crate::pregnancy::{Pregnancy, Progress, PREGNANCY_DAYS};
use crate::purpose::{Aim, Method, TEMPERATURE};
use crate::symptom::{Group, Severity, Symptom};

/// Longest row of [`Report::cycles`]. Bleeding after it is listed by date.
pub const ROW_DAYS: i64 = 60;
/// Entries of a symptom from which on it is looked for a time in the cycle.
const ENOUGH_ENTRIES: usize = 3;
/// A symptom has a time in the cycle if so many days in a row hold six of ten
/// entries or more.
const WINDOW_DAYS: u32 = 7;

/// What the user can put in or leave out. Lengths are always in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topic {
    Bleeding,
    Symptoms,
    Mood,
    Tests,
    Contraception,
    Sex,
    Notes,
}

impl Topic {
    pub const ALL: [Topic; 7] = [
        Topic::Bleeding,
        Topic::Symptoms,
        Topic::Mood,
        Topic::Tests,
        Topic::Contraception,
        Topic::Sex,
        Topic::Notes,
    ];

    /// Chosen until the user says otherwise. The rest is more personal.
    pub fn on_by_default(self) -> bool {
        matches!(self, Topic::Bleeding | Topic::Symptoms)
    }

    fn of(symptom: Symptom) -> Self {
        use Symptom::*;
        match symptom {
            ClotsSmall | ClotsLarge | ClotsAny => Topic::Bleeding,
            MucusDry | MucusSticky | MucusCreamy | MucusWatery | MucusStretchy | OvulationPositive
            | OvulationNegative | PregnancyPositive | PregnancyNegative | PregnancyFaint => Topic::Tests,
            PillOnTime | PillLate | PillMissed | PatchChanged | EmergencyContraception => {
                Topic::Contraception
            }
            Sex | SexProtected | SexUnprotected | SexWithdrawal | Insemination | LibidoHigh
            | LibidoLow => Topic::Sex,
            Calm | Hopeful | Sensitive | Irritable | Anxious | MoodSwings => Topic::Mood,
            _ => Topic::Symptoms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    /// So many months up to today.
    Months(u32),
    /// The current pregnancy from its first counted day.
    Pregnancy,
}

/// Lengths in days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lengths {
    pub count: usize,
    pub average: u32,
    pub shortest: u32,
    pub longest: u32,
}

impl Lengths {
    fn of(days: &[u32]) -> Option<Self> {
        let (shortest, longest) = (*days.iter().min()?, *days.iter().max()?);
        let average = (days.iter().sum::<u32>() as f64 / days.len() as f64).round() as u32;
        Some(Self { count: days.len(), average, shortest, longest })
    }
}

/// One cycle, from the first day of a period on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleRow {
    pub start: NaiveDate,
    /// `None` for the current cycle, and when a period in between seems to be
    /// missing in the entries.
    pub length: Option<u32>,
    /// The bleeding on each day, at most [`ROW_DAYS`].
    pub days: Vec<Flow>,
}

/// When in the cycle or pregnancy something was entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Mostly on these days of the cycle, first and last.
    CycleDays(u32, u32),
    /// On no particular days.
    Spread,
    /// Weeks of pregnancy with entries, first and last.
    Weeks(u32, u32),
}

/// Everything about one kind of entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub symptom: Symptom,
    /// The days on which it was entered, oldest first.
    pub dates: Vec<NaiveDate>,
    /// What exactly it was, with the number of days, if that was entered.
    pub kinds: Vec<(Symptom, usize)>,
    /// Days on which it was mild, moderate and severe.
    pub strengths: [usize; 3],
    /// `None` with too few entries.
    pub when: Option<When>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Temperatures {
    pub count: usize,
    /// Otherwise in °C, also if both were entered.
    pub fahrenheit: bool,
    pub lowest: f64,
    pub highest: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expecting {
    pub progress: Progress,
    pub due: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub span: Span,
    /// Days with an entry in the time span.
    pub days_logged: usize,
    pub pregnancy: Option<Expecting>,
    pub cycle_lengths: Option<Lengths>,
    pub period_lengths: Option<Lengths>,
    /// First day of the last period, also if it was before the time span.
    pub last_period: Option<NaiveDate>,
    /// Day of the cycle on which bleeding is heaviest on average.
    pub heaviest_day: Option<u32>,
    pub cycles: Vec<CycleRow>,
    /// Bleeding that is in none of the [`cycles`](Self::cycles).
    pub other_bleeding: Vec<(NaiveDate, Flow)>,
    pub clots: Vec<Row>,
    pub symptoms: Vec<Row>,
    /// Keys of the moods with the number of days, best first.
    pub moods: Vec<(String, usize)>,
    pub feelings: Vec<Row>,
    pub temperatures: Option<Temperatures>,
    pub tests: Vec<Row>,
    /// The method and since when, if that is what the app is used for.
    pub method: Option<(Method, Option<NaiveDate>)>,
    pub contraception: Vec<Row>,
    pub sex: Vec<Row>,
    pub notes: Vec<(NaiveDate, String)>,
}

impl Report {
    /// Everything in the time span. `history` holds all entries.
    pub fn new(history: &[DayLog], aim: &Aim, span: Span, today: NaiveDate) -> Self {
        let pregnancy = aim.pregnant();
        let from = match span {
            Span::Months(months) => today.checked_sub_months(Months::new(months)).unwrap_or(today),
            Span::Pregnancy => pregnancy.map_or(today, first_day),
        };
        let entered: Vec<DayLog> =
            history.iter().filter(|log| !log.predicted && log.date <= today).cloned().collect();

        let clusters = period_clusters(&entered);
        let in_period = |log: &DayLog, period: &PeriodCluster| {
            log.run.is_some() && (period.first_bleed..=period.last_bleed).contains(&log.date)
        };
        // The weeks count from the last period, but its bleeding and cramps would
        // read like those of a pregnancy.
        let logs: Vec<&DayLog> = entered
            .iter()
            .filter(|log| log.date >= from)
            .filter(|log| span != Span::Pregnancy || !clusters.iter().any(|p| in_period(log, p)))
            .collect();
        let counted: BTreeMap<NaiveDate, NaiveDate> = completed_cycle_spans(&clusters).collect();
        let shown = |start: NaiveDate| span != Span::Pregnancy && start >= from;
        let cycles = cycle_rows(&entered, &clusters, &counted, shown, aim.paused(), today);
        let lengths: Vec<u32> = cycles.iter().filter_map(|row| row.length).collect();
        let finished: Vec<PeriodCluster> =
            finished_periods(&clusters, today).filter(|p| shown(p.start)).copied().collect();
        let periods: Vec<u32> = finished.iter().map(PeriodCluster::bleeding_length_days).collect();

        let mut rows: BTreeMap<Symptom, Row> = BTreeMap::new();
        for log in &logs {
            for symptom in entries(log) {
                let row = rows.entry(symptom).or_insert_with(|| Row {
                    symptom,
                    dates: Vec::new(),
                    kinds: Vec::new(),
                    strengths: [0; 3],
                    when: None,
                });
                row.dates.push(log.date);
                for kind in log.symptoms.iter().filter(|s| **s != symptom && s.kind_of() == symptom) {
                    match row.kinds.iter_mut().find(|(known, _)| known == kind) {
                        Some((_, days)) => *days += 1,
                        None => row.kinds.push((*kind, 1)),
                    }
                }
                let group = Group::ALL.iter().find(|group| group.base() == Some(symptom));
                match group.and_then(|group| log.severity(*group)) {
                    Some(Severity::Mild) => row.strengths[0] += 1,
                    Some(Severity::Moderate) => row.strengths[1] += 1,
                    Some(Severity::Severe) => row.strengths[2] += 1,
                    None => {}
                }
            }
        }
        for row in rows.values_mut() {
            row.dates.sort_unstable();
            row.kinds.sort_by_key(|(kind, days)| (std::cmp::Reverse(*days), *kind));
            row.when = match (span, pregnancy) {
                (Span::Pregnancy, Some(pregnancy)) => weeks(&row.dates, pregnancy),
                _ => time_in_cycle(&row.dates, &cycles),
            };
        }
        let mut of = |topic| -> Vec<Row> {
            let symptoms: Vec<Symptom> = rows.keys().copied().filter(|s| Topic::of(*s) == topic).collect();
            symptoms.into_iter().filter_map(|s| rows.remove(&s)).collect()
        };
        let mut symptoms = of(Topic::Symptoms);
        symptoms.sort_by_key(|row| (std::cmp::Reverse(row.dates.len()), row.symptom));

        let mut moods: BTreeMap<&str, usize> = BTreeMap::new();
        for log in logs.iter().filter(|log| mood_score(&log.mood).is_some()) {
            *moods.entry(&log.mood).or_default() += 1;
        }
        let mut moods: Vec<_> = moods.into_iter().map(|(mood, days)| (mood.to_string(), days)).collect();
        moods.sort_by(|a, b| mood_score(&b.0).partial_cmp(&mood_score(&a.0)).unwrap_or(a.0.cmp(&b.0)));

        let mut degrees: Vec<f64> =
            logs.iter().filter_map(|log| log.extra.get(TEMPERATURE)?.as_f64()).collect();
        // As in the entry, where no body temperature fits both scales.
        let is_fahrenheit = |value: &f64| *value > 60.0;
        let fahrenheit = degrees.iter().all(is_fahrenheit);
        if !fahrenheit {
            for value in degrees.iter_mut().filter(|value| is_fahrenheit(value)) {
                *value = ((*value - 32.0) / 1.8 * 10.0).round() / 10.0;
            }
        }
        let temperatures = (!degrees.is_empty()).then(|| Temperatures {
            count: degrees.len(),
            fahrenheit,
            lowest: degrees.iter().copied().fold(f64::INFINITY, f64::min),
            highest: degrees.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        });

        let earlier: Vec<&PeriodCluster> = clusters.iter().filter(|p| !shown(p.start)).collect();
        let other_bleeding = logs
            .iter()
            .filter(|log| log.bleeding)
            .filter(|log| {
                let in_row = cycles
                    .iter()
                    .any(|row| (0..row.days.len() as i64).contains(&(log.date - row.start).num_days()));
                !in_row && !earlier.iter().any(|p| in_period(log, p))
            })
            .map(|log| (log.date, flow_of(log)))
            .collect();

        Self {
            from,
            to: today,
            span,
            days_logged: logs.len(),
            pregnancy: pregnancy.map(|p| Expecting { progress: p.progress(today), due: p.due_date() }),
            cycle_lengths: Lengths::of(&lengths),
            period_lengths: Lengths::of(&periods),
            last_period: match (span, pregnancy) {
                (Span::Pregnancy, Some(p)) => p.last_period,
                _ => clusters.last().map(|p| p.start),
            },
            heaviest_day: heaviest_day(&entered, &finished),
            cycles,
            other_bleeding,
            clots: of(Topic::Bleeding),
            symptoms,
            moods,
            feelings: of(Topic::Mood),
            temperatures,
            tests: of(Topic::Tests),
            method: aim.preventing().and_then(|p| Some((p.method?, p.since))),
            contraception: of(Topic::Contraception),
            sex: of(Topic::Sex),
            notes: logs
                .iter()
                .filter(|log| !log.notes.trim().is_empty())
                .map(|log| (log.date, log.notes.trim().to_string()))
                .collect(),
        }
    }

    /// Whether there is anything to say about `topic`.
    pub fn has(&self, topic: Topic) -> bool {
        match topic {
            Topic::Bleeding => {
                !(self.cycles.is_empty() && self.other_bleeding.is_empty() && self.clots.is_empty())
            }
            Topic::Symptoms => !self.symptoms.is_empty(),
            Topic::Mood => !(self.moods.is_empty() && self.feelings.is_empty()),
            Topic::Tests => self.temperatures.is_some() || !self.tests.is_empty(),
            Topic::Contraception => self.method.is_some() || !self.contraception.is_empty(),
            Topic::Sex => !self.sex.is_empty(),
            Topic::Notes => !self.notes.is_empty(),
        }
    }

    /// The report without everything that was not chosen.
    pub fn only(mut self, topics: &BTreeSet<Topic>) -> Self {
        for topic in Topic::ALL.into_iter().filter(|topic| !topics.contains(topic)) {
            match topic {
                Topic::Bleeding => {
                    self.cycles.clear();
                    self.other_bleeding.clear();
                    self.clots.clear();
                    self.heaviest_day = None;
                }
                Topic::Symptoms => self.symptoms.clear(),
                Topic::Mood => {
                    self.moods.clear();
                    self.feelings.clear();
                }
                Topic::Tests => {
                    self.temperatures = None;
                    self.tests.clear();
                }
                Topic::Contraception => {
                    self.method = None;
                    self.contraception.clear();
                }
                Topic::Sex => self.sex.clear(),
                Topic::Notes => self.notes.clear(),
            }
        }
        self
    }
}

/// The day from which a pregnancy is counted, or on which it was entered.
fn first_day(pregnancy: &Pregnancy) -> NaiveDate {
    pregnancy.due_date().map_or(pregnancy.since, |due| due - Duration::days(PREGNANCY_DAYS))
}

/// What was entered on a day, each once: symptoms as Insights count them,
/// everything else as it is. A day with any entry on sex is a day with sex.
fn entries(log: &DayLog) -> BTreeSet<Symptom> {
    use Symptom::*;
    let mut all = log.counted();
    all.extend(log.symptoms.iter().copied().filter(|s| !s.is_bodily()));
    if log.has_any(&[SexProtected, SexUnprotected, SexWithdrawal]) {
        all.insert(Sex);
    }
    all
}

/// Bleeding without a strength counts as moderate, as when a period is entered
/// by its first day.
fn flow_of(log: &DayLog) -> Flow {
    match (log.bleeding, log.flow) {
        (false, _) => Flow::None,
        (true, Flow::None) => Flow::Moderate,
        (true, flow) => flow,
    }
}

fn cycle_rows(
    logs: &[DayLog],
    clusters: &[PeriodCluster],
    counted: &BTreeMap<NaiveDate, NaiveDate>,
    shown: impl Fn(NaiveDate) -> bool,
    paused: bool,
    today: NaiveDate,
) -> Vec<CycleRow> {
    let flows: BTreeMap<NaiveDate, Flow> = logs.iter().map(|log| (log.date, flow_of(log))).collect();
    let rows = clusters.iter().enumerate().filter(|(_, period)| shown(period.start));
    rows.map(|(index, period)| {
        // The day after the last one of the row. A pregnancy ends the cycle on a
        // day nobody knows, so only the period itself is shown before one.
        let after_period = period.last_bleed + Duration::days(1);
        let end = match clusters.get(index + 1) {
            Some(next) if next.run == period.run => next.start,
            None if !paused => today + Duration::days(1),
            _ => after_period,
        };
        let days = (end - period.start).num_days().clamp(1, ROW_DAYS);
        CycleRow {
            start: period.start,
            length: counted.get(&period.start).map(|end| (*end - period.start).num_days() as u32),
            days: (0..days)
                .map(|day| flows.get(&(period.start + Duration::days(day))).copied().unwrap_or_default())
                .collect(),
        }
    })
    .collect()
}

fn heaviest_day(logs: &[DayLog], periods: &[PeriodCluster]) -> Option<u32> {
    if periods.len() < 2 {
        return None;
    }
    let mut totals: BTreeMap<i64, i64> = BTreeMap::new();
    for log in logs.iter().filter(|log| log.is_period()) {
        let period = periods.iter().find(|p| (p.start..=p.last_bleed).contains(&log.date));
        if let Some(period) = period {
            *totals.entry((log.date - period.start).num_days() + 1).or_default() += flow_of(log) as i64;
        }
    }
    let most = totals.values().max()?;
    totals.iter().find(|(_, total)| *total == most).map(|(day, _)| *day as u32)
}

fn time_in_cycle(dates: &[NaiveDate], cycles: &[CycleRow]) -> Option<When> {
    let mut days: Vec<u32> = dates
        .iter()
        .filter_map(|date| {
            let row = cycles.iter().rev().find(|row| row.start <= *date)?;
            let day = (*date - row.start).num_days();
            (day < row.days.len() as i64).then_some(day as u32 + 1)
        })
        .collect();
    days.sort_unstable();
    if days.len() < ENOUGH_ENTRIES {
        return None;
    }
    let needed = (days.len() * 6).div_ceil(10);
    let shortest = days
        .windows(needed)
        .map(|window| (window[0], window[needed - 1]))
        .min_by_key(|(first, last)| last - first)?;
    if shortest.1 - shortest.0 < WINDOW_DAYS {
        Some(When::CycleDays(shortest.0, shortest.1))
    } else {
        Some(When::Spread)
    }
}

fn weeks(dates: &[NaiveDate], pregnancy: &Pregnancy) -> Option<When> {
    let week = |date: &NaiveDate| pregnancy.day(*date).map(|day| (day / 7) as u32);
    Some(When::Weeks(week(dates.first()?)?, week(dates.last()?)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pregnancy::mark_runs;
    use crate::purpose::Purpose;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn log(date: NaiveDate, symptoms: &[Symptom]) -> DayLog {
        let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
        log.symptoms = symptoms.to_vec();
        log
    }

    fn period(start: NaiveDate, flows: &[Flow]) -> Vec<DayLog> {
        (0..)
            .zip(flows)
            .map(|(n, flow)| {
                let mut log = log(start + Duration::days(n), &[]);
                log.set_flow(*flow);
                log
            })
            .collect()
    }

    const FLOWS: [Flow; 4] = [Flow::Moderate, Flow::Heavy, Flow::Light, Flow::Spotting];

    /// Periods on 1 March, 29 March (28 days) and 28 April (30 days).
    fn three() -> Vec<DayLog> {
        [day(3, 1), day(3, 29), day(4, 28)].into_iter().flat_map(|start| period(start, &FLOWS)).collect()
    }

    fn report(logs: &[DayLog], months: u32, today: NaiveDate) -> Report {
        Report::new(logs, &Aim::default(), Span::Months(months), today)
    }

    #[test]
    fn lengths_and_rows() {
        let report = report(&three(), 6, day(5, 10));
        let lengths = Lengths { count: 2, average: 29, shortest: 28, longest: 30 };
        assert_eq!(report.cycle_lengths, Some(lengths));
        assert_eq!(report.period_lengths.unwrap().average, 4);
        assert_eq!((report.last_period, report.heaviest_day), (Some(day(4, 28)), Some(2)));
        let rows: Vec<_> = report.cycles.iter().map(|row| (row.length, row.days.len())).collect();
        assert_eq!(rows, [(Some(28), 28), (Some(30), 30), (None, 13)]);
        assert_eq!(report.cycles[0].days[..5], [FLOWS[0], FLOWS[1], FLOWS[2], FLOWS[3], Flow::None]);
        assert!(report.other_bleeding.is_empty());
    }

    #[test]
    fn a_period_that_began_before_the_time_span_is_left_out() {
        // From 30 March on: the period of 29 March is not complete.
        let report = report(&three(), 1, day(4, 30));
        assert_eq!(report.from, day(3, 30));
        assert_eq!(report.cycles.len(), 1);
        assert!(report.other_bleeding.is_empty());
        assert_eq!(report.cycle_lengths, None);
    }

    #[test]
    fn a_missing_period_gives_no_length() {
        let mut logs = three();
        logs.extend(period(day(6, 25), &FLOWS));
        let report = report(&logs, 6, day(7, 1));
        let lengths: Vec<_> = report.cycles.iter().map(|row| row.length).collect();
        assert_eq!(lengths, [Some(28), Some(30), None, None]);
        assert_eq!(report.cycles[2].days.len(), 58);
    }

    #[test]
    fn symptoms_with_kinds_strength_and_time() {
        use Symptom::*;
        let mut logs = three();
        for log in logs.iter_mut().filter(|log| log.flow == Flow::Heavy) {
            log.symptoms = vec![Cramps, PelvicCramps, ClotsLarge];
            log.set_severity(Group::Cramps, Some(Severity::Severe));
        }
        logs.push(log(day(3, 10), &[Headache]));
        logs.push(log(day(3, 24), &[Headache, Migraine]));
        logs.push(log(day(4, 12), &[Headache]));
        let report = report(&logs, 6, day(5, 10));
        let [cramps, headache] = &report.symptoms[..] else { panic!("{:?}", report.symptoms) };
        assert_eq!((cramps.symptom, cramps.dates.len(), cramps.strengths), (Cramps, 3, [0, 0, 3]));
        assert_eq!((cramps.when, &cramps.kinds[..]), (Some(When::CycleDays(2, 2)), &[(PelvicCramps, 3)][..]));
        assert_eq!((headache.when, &headache.kinds[..]), (Some(When::CycleDays(10, 15)), &[(Migraine, 1)][..]));
        assert_eq!(report.clots[0].dates.len(), 3);
    }

    #[test]
    fn a_symptom_all_over_the_cycle_has_no_time() {
        let mut logs = three();
        logs.extend([9, 14, 20, 26].map(|d| log(day(3, d), &[Symptom::Headache])));
        assert_eq!(report(&logs, 6, day(5, 10)).symptoms[0].when, Some(When::Spread));
        logs.retain(|log| log.symptoms.is_empty() || log.date < day(3, 15));
        assert_eq!(report(&logs, 6, day(5, 10)).symptoms[0].when, None);
    }

    #[test]
    fn every_entry_is_in_one_topic_and_only_chosen_ones_stay() {
        use Symptom::*;
        for symptom in Symptom::ALL {
            let report = report(&[log(day(3, 5), &[*symptom])], 6, day(5, 1));
            let topics: Vec<_> = Topic::ALL.into_iter().filter(|topic| report.has(*topic)).collect();
            assert_eq!(topics, [Topic::of(*symptom)], "{symptom:?}");
        }
        let mut full = three();
        let mut other = log(day(3, 20), &[Cramps, Calm, OvulationPositive, PillMissed, SexUnprotected]);
        other.notes = " private ".into();
        other.mood = "mood.low".into();
        other.set_attr(TEMPERATURE, serde_json::json!(36.7));
        full.push(other);
        let report = report(&full, 6, day(5, 10));
        assert!(Topic::ALL.into_iter().all(|topic| report.has(topic)));
        assert_eq!(report.notes, [(day(3, 20), "private".to_string())]);
        assert_eq!(report.sex.iter().map(|row| row.symptom).collect::<Vec<_>>(), [Sex, SexUnprotected]);
        for chosen in Topic::ALL {
            let only = report.clone().only(&BTreeSet::from([chosen]));
            assert!(Topic::ALL.into_iter().all(|topic| only.has(topic) == (topic == chosen)));
            assert!(only.cycle_lengths.is_some(), "lengths are always in");
        }
    }

    #[test]
    fn a_pregnancy_counts_in_weeks_and_lists_bleeding_by_date() {
        let mut logs = three();
        logs.push(log(day(6, 15), &[Symptom::Nausea]));
        logs.push(log(day(7, 6), &[Symptom::Nausea]));
        logs.extend(period(day(6, 20), &[Flow::Spotting]));
        logs.sort_by_key(|log| log.date);
        for log in logs.iter_mut().filter(|log| [day(4, 29), day(6, 20)].contains(&log.date)) {
            log.symptoms = vec![Symptom::ClotsSmall, Symptom::Cramps];
        }
        let aim = Aim::default().switched(Purpose::Pregnant, day(6, 1), Some(day(4, 28)));
        mark_runs(&mut logs, &[], aim.pregnancy.map(|p| p.paused_from()));

        let report = Report::new(&logs, &aim, Span::Pregnancy, day(7, 7));
        assert_eq!((report.from, report.last_period), (day(4, 28), Some(day(4, 28))));
        assert_eq!(report.pregnancy.unwrap().progress, Progress::Week { weeks: 10, days: 0 });
        assert!(report.cycles.is_empty() && report.cycle_lengths.is_none());
        assert_eq!(report.other_bleeding, [(day(6, 20), Flow::Spotting)]);
        assert_eq!(report.symptoms[0].when, Some(When::Weeks(6, 9)));
        // Clots and cramps of the last period do not count as those of a pregnancy.
        assert_eq!((report.clots.len(), &report.clots[0].dates[..]), (1, &[day(6, 20)][..]));
        assert_eq!(report.symptoms[1].dates, [day(6, 20)]);

        // The months before show the cycles too, the last one only as a period.
        let months = Report::new(&logs, &aim, Span::Months(6), day(7, 7));
        let rows: Vec<_> = months.cycles.iter().map(|row| (row.length, row.days.len())).collect();
        assert_eq!(rows, [(Some(28), 28), (Some(30), 30), (None, 4)]);
        assert_eq!(months.other_bleeding, [(day(6, 20), Flow::Spotting)]);
    }

    #[test]
    fn temperatures_have_one_scale() {
        let with = |values: &[f64]| {
            let logs: Vec<_> = (1..)
                .zip(values)
                .map(|(d, value)| {
                    let mut log = log(day(3, d), &[]);
                    log.set_attr(TEMPERATURE, serde_json::json!(value));
                    log
                })
                .collect();
            report(&logs, 3, day(3, 20)).temperatures.unwrap()
        };
        let found = with(&[97.9, 98.6]);
        assert_eq!((found.fahrenheit, found.lowest, found.highest), (true, 97.9, 98.6));
        let found = with(&[36.4, 98.6, 36.9]);
        assert_eq!((found.fahrenheit, found.lowest, found.highest), (false, 36.4, 37.0));
    }

    #[test]
    fn nothing_entered() {
        let report = report(&[], 3, day(5, 10));
        assert_eq!(report.days_logged, 0);
        assert!(Topic::ALL.into_iter().all(|topic| !report.has(topic)));
        assert_eq!((report.cycle_lengths, report.last_period), (None, None));
    }
}
