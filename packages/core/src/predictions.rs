//! Cycle forecasting.
//!
//! Only period **start dates** are required. The model is deliberately simple
//! and transparent (see `docs/06-cycle-domain.md` for the biology):
//!
//! - No logged period at all → no forecast (never invent dates).
//! - The **luteal phase is ~constant at 14 days**, so `ovulation ≈ next period
//!   start − 14`.
//! - **Fertile window** ≈ ovulation −5 … ovulation.
//! - **Regular cycles** → use the mean cycle length.
//! - **Irregular cycles** → Knaus–Ogino range from the shortest/longest cycles.
//! - **Cold start** (< 3 period starts) → the cycle length the user named, else
//!   the 28-day default, reported as `Low` confidence.
//! - Expected bleeding lasts the user's average logged period length, else the
//!   length the user named, else [`DEFAULT_PERIOD_LENGTH_DAYS`]. A single logged
//!   day only marks the start and does not measure a length.
//! - A gap that looks like one or more whole missed cycles is left out of the
//!   average instead of counting as one very long cycle; no data is invented.
//! - A **positive ovulation test** replaces the calendar in its own cycle:
//!   ovulation is expected the day after it, see [`FERTILE_AFTER_TEST`].
//! - A passed expected period start is reported as late, never moved; while
//!   late, ovulation/fertile estimates are not shown.

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::model::{DayLog, Flow};
use crate::symptom::Symptom;

/// How much we trust a forecast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confidence {
    /// Too few observations for a personal cycle estimate (or a cold start).
    Low,
    /// Either irregular cycles, or fewer than six regular cycles.
    Medium,
    /// At least [`HIGH_CONFIDENCE_MIN_CYCLES`] regular cycles.
    High,
}

impl Confidence {
    /// Months from today at which estimates have faded out completely.
    pub fn outlook_months(self) -> u32 {
        match self {
            Confidence::Low => 4,
            Confidence::Medium => 7,
            Confidence::High => 10,
        }
    }
}

/// Why a forecast was computed the way it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForecastMethod {
    /// Fewer than 3 period starts; 28-day default.
    ColdStart28Day,
    /// Fewer than 3 period starts; the cycle length the user named.
    StatedCycle,
    /// Regular cycles; mean cycle length.
    RegularMean,
    /// Irregular cycles; Knaus–Ogino range.
    KnausOgino,
}

/// Maximum spread (days) between the shortest and longest logged cycle for
/// the cycles to count as *regular*. Seven days (about ±3.5 days around the
/// mean) allows ordinary month-to-month variation while treating wider
/// swings as irregular.
pub const REGULAR_CYCLE_MAX_SPREAD_DAYS: i64 = 7;
/// NHS, "Periods and fertility in the menstrual cycle" (common adult lengths).
pub const USUAL_CYCLE_LENGTH_DAYS: (u32, u32) = (21, 35);
/// NHS, "Periods" (duration of bleeding).
pub const USUAL_PERIOD_LENGTH_DAYS: (u32, u32) = (2, 7);
/// Number of regular cycles required before confidence is [`Confidence::High`].
pub const HIGH_CONFIDENCE_MIN_CYCLES: usize = 6;
/// Cycle length until the user names one or enough periods are logged. NHS:
/// "around every 28 days", commonly 21 to 35; large app studies average 29.
pub const DEFAULT_CYCLE_LENGTH_DAYS: u32 = 28;
/// Lengths the user can name.
pub const CYCLE_LENGTH_CHOICES: std::ops::RangeInclusive<u32> = 18..=60;
pub const PERIOD_LENGTH_CHOICES: std::ops::RangeInclusive<u32> = 1..=10;

/// What the user says is usual for them. It fills in until enough periods are
/// logged to measure it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typical {
    #[serde(default)]
    pub cycle_days: Option<u32>,
    #[serde(default)]
    pub period_days: Option<u32>,
}

impl Typical {
    /// Drops lengths outside the choices, such as from a damaged import.
    pub fn checked(self) -> Self {
        Self {
            cycle_days: self.cycle_days.filter(|d| CYCLE_LENGTH_CHOICES.contains(d)),
            period_days: self.period_days.filter(|d| PERIOD_LENGTH_CHOICES.contains(d)),
        }
    }
}

/// Expected bleeding length when no finished period can be measured and the
/// user has not named one. NHS: "usually about 5 days", between 2 and 7.
pub const DEFAULT_PERIOD_LENGTH_DAYS: u32 = 5;
/// A forecast is paused once the expected period is more than this many
/// typical cycle lengths late (one full cycle past the expected date/range).
pub const STALE_AFTER_LATE_CYCLES: u32 = 1;

/// A forecast for the upcoming part of the cycle. `next_period` is the
/// expected start date even when it is already in the past (`days_late > 0`);
/// it is never silently moved. Ovulation/fertile dates are for the same cycle
/// and are the next ones still ahead or running; they are `None` once the
/// period is late. When `stale` is true the gap is too long for a meaningful
/// forecast: there are no forecast dates/late count (`days_late == 0`), no
/// predicates or reminders are shown, and the UI asks the user to log the
/// next period to restart it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    /// Number of period-start records that went into this forecast.
    pub period_starts_analyzed: usize,
    /// Number of real (non-missed) cycle lengths used.
    pub cycles_analyzed: usize,
    /// Mean cycle length in days (named or default length on cold start).
    pub mean_cycle_length_days: f64,
    /// Expected bleeding length in days (user average, or default).
    pub period_length_days: u32,
    /// Expected next period start (may be in the past when late).
    pub next_period: NaiveDate,
    /// Expected last day of the next period.
    pub next_period_end: NaiveDate,
    /// Earliest/latest expected start when logged cycle lengths vary.
    pub next_period_range: Option<(NaiveDate, NaiveDate)>,
    /// Expected ovulation day still ahead/running; `None` if the period is late.
    pub ovulation: Option<NaiveDate>,
    /// Inclusive fertile-window start still ahead/running; `None` if late.
    pub fertile_window_start: Option<NaiveDate>,
    /// Inclusive fertile-window end still ahead/running; `None` if late.
    pub fertile_window_end: Option<NaiveDate>,
    /// Days past the expected period start/range; 0 when not late or stale.
    pub days_late: u32,
    /// True after a long break (more than [`STALE_AFTER_LATE_CYCLES`] typical
    /// cycles late): the forecast is paused and no dates/reminders apply.
    pub stale: bool,
    /// Confidence in the forecast (not shown while `stale`).
    pub confidence: Confidence,
    /// Which method produced this forecast.
    pub method: ForecastMethod,
    /// Shortest and longest cycle, if they vary too much for the mean.
    pub irregular: Option<(i64, i64)>,
    /// The positive ovulation test that this cycle's dates follow.
    pub ovulation_test: Option<NaiveDate>,
    /// First day on which a pregnancy test is reliable: the last day on which
    /// the period can be expected. An ovulation test can also react to a
    /// pregnancy, so one that comes late does not move this day.
    pub pregnancy_test_from: NaiveDate,
}

/// What a [`ForecastSpan`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Period,
    Fertile,
}

/// Expected days in this or a later cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct ForecastSpan {
    pub kind: SpanKind,
    pub from: NaiveDate,
    /// Last day, inclusive.
    pub to: NaiveDate,
    /// Ovulation estimate that belongs to a fertile window.
    pub ovulation: Option<NaiveDate>,
    /// 1 for the coming month, then evenly less down to 0.
    pub strength: f64,
}

/// Mean length of a calendar month in days.
const DAYS_PER_MONTH: f64 = 365.25 / 12.0;
/// Weaker estimates cannot be seen and are left out.
const MIN_STRENGTH: f64 = 0.05;

impl Forecast {
    /// The same forecast without fertile days and ovulation, for people whose
    /// contraception makes them meaningless.
    pub fn without_fertile(self) -> Self {
        Self { ovulation: None, fertile_window_start: None, fertile_window_end: None, ..self }
    }

    /// All expected periods and fertile windows until the estimates have faded
    /// out. The further ahead and the lower the confidence, the weaker they
    /// are. Empty while the period is late or the forecast is paused.
    pub fn outlook(&self, today: NaiveDate) -> Vec<ForecastSpan> {
        if self.stale || self.days_late > 0 {
            return Vec::new();
        }
        let months = self.confidence.outlook_months() as f64;
        let strength = |from: NaiveDate| {
            let ahead = (from - today).num_days() as f64 / DAYS_PER_MONTH;
            ((months - ahead) / (months - 1.0)).clamp(0.0, 1.0)
        };
        let mean = self.mean_cycle_length_days.max(1.0);
        let mut spans = Vec::new();
        for n in 0.. {
            let cycle = estimated_cycle(self.next_period, mean, self.irregular, self.ovulation_test, n);
            if strength(cycle.next_start) < MIN_STRENGTH && strength(cycle.fertile_start) < MIN_STRENGTH {
                break;
            }
            if cycle.fertile_end >= today {
                spans.push(ForecastSpan {
                    kind: SpanKind::Fertile,
                    from: cycle.fertile_start,
                    to: cycle.fertile_end,
                    ovulation: Some(cycle.ovulation).filter(|ov| *ov >= today),
                    strength: strength(cycle.fertile_start),
                });
            }
            spans.push(ForecastSpan {
                kind: SpanKind::Period,
                from: cycle.next_start,
                to: cycle.next_start + (self.next_period_end - self.next_period),
                ovulation: None,
                strength: strength(cycle.next_start),
            });
        }
        spans.retain(|s| s.strength >= MIN_STRENGTH);
        spans
    }
}

/// One estimated cycle: its fertile days and the period that ends it.
struct EstimatedCycle {
    fertile_start: NaiveDate,
    fertile_end: NaiveDate,
    ovulation: NaiveDate,
    next_start: NaiveDate,
}

/// The cycle `n` cycles after the one that ends with `next_period`. Counts with
/// the exact mean, because a rounded one drifts by days over some months.
/// `shortest_longest` is given for irregular cycles, which have a wider window.
/// A positive ovulation `test` only says something about its own cycle.
fn estimated_cycle(
    next_period: NaiveDate,
    mean: f64,
    shortest_longest: Option<(i64, i64)>,
    test: Option<NaiveDate>,
    n: i64,
) -> EstimatedCycle {
    if let Some(test) = test.filter(|_| n == 0) {
        return EstimatedCycle {
            fertile_start: test - Duration::days(FERTILE_BEFORE_TEST),
            fertile_end: test + Duration::days(FERTILE_AFTER_TEST),
            ovulation: test + Duration::days(TEST_TO_OVULATION_DAYS),
            next_start: next_period,
        };
    }
    let last_start = next_period - Duration::days(mean.round() as i64);
    let start = |n: i64| last_start + Duration::days((mean * n as f64).round() as i64);
    let next_start = start(n + 1);
    let ovulation = next_start - Duration::days(LUTEAL_PHASE_DAYS);
    let (fertile_start, fertile_end) = match shortest_longest {
        Some((shortest, longest)) => {
            (start(n) + Duration::days(shortest - 18), start(n) + Duration::days(longest - 11))
        }
        None => (ovulation - Duration::days(FERTILE_DAYS_BEFORE_OVULATION), ovulation),
    };
    EstimatedCycle { fertile_start, fertile_end, ovulation, next_start }
}

/// Gap (days) after the previous bleeding day beyond which a bleeding day
/// opens a new period. Periods last up to ~8 days and cycles run 21+ days,
/// so 10 splits distinct periods while tolerating a skipped logging day
/// mid-period.
pub(crate) const NEW_PERIOD_GAP_DAYS: i64 = 10;
/// Luteal phase length used to place ovulation before the next period.
const LUTEAL_PHASE_DAYS: i64 = 14;
/// Fertile days before ovulation (inclusive).
const FERTILE_DAYS_BEFORE_OVULATION: i64 = 5;
/// Minimum period starts before a personal cycle length is estimated.
const MIN_PERIOD_STARTS_FOR_PERSONAL: usize = 3;

/// Ovulation is expected the day after the first positive test. FDA: "1 to 1½
/// days"; best predicted within 24 hours (Leiva et al. 2017).
const TEST_TO_OVULATION_DAYS: i64 = 1;
/// The fertile days end two days after the test: ovulation "may occur any time
/// within the 2 days thereafter" (ASRM 2021).
const FERTILE_AFTER_TEST: i64 = 2;
/// They begin five days before the expected ovulation.
const FERTILE_BEFORE_TEST: i64 = FERTILE_DAYS_BEFORE_OVULATION - TEST_TO_OVULATION_DAYS;
/// Earlier tests in a cycle are left out. The surge begins between day 9 and 26
/// (Park et al. 2007), and testing makes sense from day 7 (Leiva et al. 2017).
const FIRST_TEST_DAY: i64 = 7;
/// Positive tests up to so many days apart belong to one surge, which lasts for
/// days and can dip in between (Park et al. 2007).
const SAME_SURGE_DAYS: i64 = 3;
/// Days from the test to the next period, until enough were measured. The time
/// after ovulation is 12.4 ± 2.4 days (Bull et al. 2019), 14 to 15 days counted
/// from the surge (Guermandi et al. 2001).
const TEST_TO_PERIOD_DAYS: i64 = TEST_TO_OVULATION_DAYS + LUTEAL_PHASE_DAYS;
/// So many days earlier or later are ordinary, about one standard deviation.
const TEST_TO_PERIOD_SPREAD: i64 = 2;
/// Measured times outside of this are not used: 95% of luteal phases last 7 to
/// 17 days (Bull et al. 2019).
const USUAL_TEST_TO_PERIOD: std::ops::RangeInclusive<i64> = 8..=18;
const MIN_TESTED_CYCLES: usize = 3;
/// So long after a test, another positive one can also mean a pregnancy.
const MAY_BE_PREGNANT_DAYS: i64 = 10;
/// A positive ovulation test comes at most so long before the next period.
/// Otherwise ovulation did not follow it.
const LONGEST_AFTER_TEST: i64 = 20;

/// The first positive test of each surge from `start` until before `end`.
fn surges(history: &[DayLog], start: NaiveDate, end: NaiveDate) -> Vec<NaiveDate> {
    let mut days: Vec<NaiveDate> = history
        .iter()
        .filter(|l| l.date < end && (l.date - start).num_days() + 1 >= FIRST_TEST_DAY)
        .filter(|l| l.has(Symptom::OvulationPositive))
        .map(|l| l.date)
        .collect();
    days.sort_unstable();
    let mut last = None;
    days.retain(|day| {
        let same = last.is_some_and(|last: NaiveDate| (*day - last).num_days() <= SAME_SURGE_DAYS);
        last = Some(*day);
        !same
    });
    days
}

/// The test that ovulation followed in the finished cycle from `start` to `end`.
/// After several surges it is the last one, except right before the period.
pub(crate) fn test_of_cycle(history: &[DayLog], start: NaiveDate, end: NaiveDate) -> Option<NaiveDate> {
    let surges = surges(history, start, end);
    surges
        .iter()
        .rfind(|test| (end - **test).num_days() >= *USUAL_TEST_TO_PERIOD.start())
        .or(surges.last())
        .copied()
        .filter(|test| (end - *test).num_days() <= LONGEST_AFTER_TEST)
}

/// What the tests of the running cycle say.
struct Tests {
    /// The first positive test of each surge, never empty.
    surges: Vec<NaiveDate>,
    /// Usual, shortest and longest time until the period.
    to_period: i64,
    shortest: i64,
    longest: i64,
}

fn tests_of_running_cycle(history: &[DayLog], clusters: &[PeriodCluster], today: NaiveDate) -> Option<Tests> {
    let start = clusters.last()?.start;
    // After a positive pregnancy test, an ovulation test only reacts to that.
    let pregnant = history
        .iter()
        .filter(|l| l.date >= start && l.has(Symptom::PregnancyPositive))
        .map(|l| l.date)
        .min();
    let end = pregnant.into_iter().chain([today + Duration::days(1)]).min()?;
    let surges = surges(history, start, end);
    if surges.is_empty() {
        return None;
    }
    let own: Vec<i64> = completed_cycle_spans(clusters)
        .filter_map(|(start, end)| Some((end - test_of_cycle(history, start, end)?).num_days()))
        .filter(|days| USUAL_TEST_TO_PERIOD.contains(days))
        .collect();
    let to_period = if own.len() >= MIN_TESTED_CYCLES {
        (own.iter().sum::<i64>() as f64 / own.len() as f64).round() as i64
    } else {
        TEST_TO_PERIOD_DAYS
    };
    let (shortest, longest) = (to_period - TEST_TO_PERIOD_SPREAD, to_period + TEST_TO_PERIOD_SPREAD);
    Some(Tests {
        surges,
        to_period,
        shortest: own.iter().copied().min().map_or(shortest, |own| own.min(shortest)),
        longest: own.iter().copied().max().map_or(longest, |own| own.max(longest)),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PeriodCluster {
    /// Day 1: first full-flow day (or first bleeding day for spotting-only).
    pub start: NaiveDate,
    pub first_bleed: NaiveDate,
    pub last_bleed: NaiveDate,
    /// See [`DayLog::run`].
    pub run: u32,
}

impl PeriodCluster {
    /// Bleeding length in days, inclusive of the first and last bleeding day.
    pub(crate) fn bleeding_length_days(&self) -> u32 {
        ((self.last_bleed - self.first_bleed).num_days().max(0) as u32) + 1
    }

    /// Only one day is logged, so when the bleeding ended is not known.
    fn is_start_only(&self) -> bool {
        self.first_bleed == self.last_bleed
    }
}

/// Group bleeding days into periods (clusters separated by more than
/// [`NEW_PERIOD_GAP_DAYS`] days). Bleeding in and after a pregnancy is none.
pub(crate) fn period_clusters(history: &[DayLog]) -> Vec<PeriodCluster> {
    period_clusters_from_logs(history.iter())
}

fn period_clusters_from_logs<'a>(logs: impl Iterator<Item = &'a DayLog>) -> Vec<PeriodCluster> {
    let mut bleeds: Vec<(NaiveDate, Flow, u32)> = logs
        .filter(|l| l.bleeding)
        .filter_map(|l| Some((l.date, l.flow, l.run?)))
        .collect();
    bleeds.sort_by_key(|(d, ..)| *d);
    bleeds.dedup_by(|a, b| a.0 == b.0);

    let mut out = Vec::new();
    let mut cluster: Vec<(NaiveDate, Flow, u32)> = Vec::new();
    let flush = |cluster: &mut Vec<(NaiveDate, Flow, u32)>,
                 out: &mut Vec<PeriodCluster>| {
        if cluster.is_empty() {
            return;
        }
        // Day 1 = first full-flow day; spotting-only clusters use day 1.
        let day1 = cluster
            .iter()
            .find(|(_, f, _)| *f != Flow::None && *f != Flow::Spotting)
            .map(|(d, ..)| *d)
            .unwrap_or(cluster[0].0);
        let first_bleed = cluster[0].0;
        let last_bleed = cluster[cluster.len() - 1].0;
        out.push(PeriodCluster {
            start: day1,
            first_bleed,
            last_bleed,
            run: cluster[0].2,
        });
        cluster.clear();
    };
    for (date, flow, run) in bleeds {
        if let Some((last, _, last_run)) = cluster.last() {
            if (date - *last).num_days() > NEW_PERIOD_GAP_DAYS || run != *last_run {
                flush(&mut cluster, &mut out);
            }
        }
        cluster.push((date, flow, run));
    }
    flush(&mut cluster, &mut out);
    out
}

/// Build a chronological list of period-start dates (day 1s) from logs.
///
/// Consecutive bleeding days belong to one period: dates are clustered so a
/// gap of more than [`NEW_PERIOD_GAP_DAYS`] days opens a new cluster, and
/// each cluster contributes a single start — the first day of full flow
/// (spotting-only onsets don't count as day 1; a spotting-only cluster
/// falls back to its first day so the period isn't missed entirely).
/// See `docs/06-cycle-domain.md` §7.2: cycle length runs day 1 → day 1.
pub fn period_starts(history: &[DayLog]) -> Vec<NaiveDate> {
    period_clusters(history).into_iter().map(|c| c.start).collect()
}

/// Lower median of a sorted non-empty slice (the smaller middle for even
/// lengths). Using the lower median keeps a short normal cycle as the
/// reference when one missed-period gap sits beside it.
fn lower_median(sorted: &[i64]) -> i64 {
    sorted[(sorted.len() - 1) / 2]
}

/// Tolerance (days) for a gap to count as a whole number of missed cycles.
fn missed_gap_tolerance(typical_cycle_days: i64) -> i64 {
    (typical_cycle_days / 10).max(2)
}

/// Whether `gap` looks like one or more missed (unlogged) periods rather
/// than a real long cycle: it is close to an integer multiple (≥ 2) of the
/// typical logged cycle. Real long cycles (e.g. 40–60 days) are kept when
/// they are the user's usual length or not near such a multiple.
fn looks_like_missed_gap(gap_days: i64, typical_cycle_days: i64) -> bool {
    if gap_days <= 0 || typical_cycle_days <= 0 {
        return false;
    }
    let multiple = (gap_days as f64 / typical_cycle_days as f64).round() as i64;
    if multiple < 2 {
        return false;
    }
    let expected = multiple * typical_cycle_days;
    (gap_days - expected).abs() <= missed_gap_tolerance(typical_cycle_days)
}

/// The cycles between the periods, except across a pregnancy.
pub(crate) fn completed_cycle_spans(periods: &[PeriodCluster]) -> impl Iterator<Item = (NaiveDate, NaiveDate)> + '_ {
    let pairs = || periods.windows(2).filter(|w| w[0].run == w[1].run).map(|w| (w[0].start, w[1].start));
    let mut gaps: Vec<i64> = pairs()
        .map(|(start, end)| (end - start).num_days())
        .filter(|&g| g > 0)
        .collect();
    gaps.sort_unstable();
    let typical = (gaps.len() >= 2).then(|| lower_median(&gaps));
    pairs().filter(move |(start, end)| {
        let gap = (*end - *start).num_days();
        gap > 0 && !typical.is_some_and(|days| looks_like_missed_gap(gap, days))
    })
}

/// The periods since the last pregnancy: the forecast starts anew after one.
fn current_run(mut periods: Vec<PeriodCluster>) -> Vec<PeriodCluster> {
    if let Some(run) = periods.last().map(|p| p.run) {
        periods.retain(|p| p.run == run);
    }
    periods
}

fn cycle_lengths_between(periods: &[PeriodCluster]) -> Vec<i64> {
    completed_cycle_spans(periods)
        .map(|(start, end)| (end - start).num_days())
        .collect()
}

/// Logged cycle lengths (days between consecutive period starts) with gaps
/// that look like missed/unlogged periods excluded, so a missed month is
/// not counted as one very long cycle. No period starts are invented.
pub fn cycle_lengths(history: &[DayLog]) -> Vec<i64> {
    cycle_lengths_between(&period_clusters(history))
}

/// Bleeding lengths of the periods that are finished. A period whose last
/// bleeding day is today or yesterday may still be running, so it is left out,
/// and so is a single logged day: it marks the start, not a length.
fn finished_lengths(clusters: &[PeriodCluster], today: NaiveDate) -> Vec<u32> {
    finished_periods(clusters, today)
        .map(PeriodCluster::bleeding_length_days)
        .collect()
}

pub(crate) fn finished_periods(
    clusters: &[PeriodCluster],
    today: NaiveDate,
) -> impl DoubleEndedIterator<Item = &PeriodCluster> {
    clusters
        .iter()
        .filter(move |c| (today - c.last_bleed).num_days() >= 2 && !c.is_start_only())
}

/// Lengths in days of the logged periods that are finished, oldest first.
pub fn period_lengths(history: &[DayLog], today: NaiveDate) -> Vec<u32> {
    finished_lengths(&period_clusters_through(history, today), today)
}

fn period_clusters_through(history: &[DayLog], today: NaiveDate) -> Vec<PeriodCluster> {
    period_clusters_from_logs(history.iter().filter(|log| log.date <= today))
}

/// Expected bleeding length from the finished periods. With nothing to
/// measure, the length the user named or the default is returned.
fn period_length_for_clusters(clusters: &[PeriodCluster], typical: &Typical, today: NaiveDate) -> u32 {
    let lengths = finished_lengths(clusters, today);
    if lengths.is_empty() {
        return typical.period_days.unwrap_or(DEFAULT_PERIOD_LENGTH_DAYS);
    }
    ((lengths.iter().sum::<u32>() as f64 / lengths.len() as f64).round() as u32).max(1)
}

/// User's average finished logged bleeding length in days (inclusive
/// first-to-last bleeding day), or the named or default length when no
/// finished period can be measured. A period ending today or yesterday is excluded
/// because it may still be running.
pub fn average_period_length_days(history: &[DayLog], typical: &Typical, today: NaiveDate) -> u32 {
    period_length_for_clusters(&period_clusters(history), typical, today)
}

#[allow(clippy::too_many_arguments)]
fn build_forecast(
    period_starts_analyzed: usize,
    cycles_analyzed: usize,
    mean_cycle_length_days: f64,
    cycle_days: i64,
    shortest_longest: Option<(i64, i64)>,
    period_length_days: u32,
    last_start: NaiveDate,
    confidence: Confidence,
    method: ForecastMethod,
    tests: Option<&Tests>,
    today: NaiveDate,
) -> Forecast {
    let cycle_days = cycle_days.max(1);
    let mut next_period = last_start + Duration::days(cycle_days);
    let mut raw_next_period_range = shortest_longest.and_then(|(shortest, longest)| {
        if shortest == longest {
            None
        } else {
            Some((
                last_start + Duration::days(shortest),
                last_start + Duration::days(longest),
            ))
        }
    });
    // Once cycles vary, wait until the latest date of the range before
    // calling the period late; otherwise use the single expected date.
    let mut due_date = raw_next_period_range
        .map(|(_, latest)| latest)
        .unwrap_or(next_period);
    let mut pregnancy_test_from = None;
    let mut ovulation_test = None;
    if let Some(tests) = tests {
        for &test in &tests.surges {
            let late = ovulation_test.is_some_and(|last: NaiveDate| (test - last).num_days() >= MAY_BE_PREGNANT_DAYS);
            if late || test > due_date {
                pregnancy_test_from.get_or_insert(due_date);
            }
            let after = |days| test + Duration::days(days);
            next_period = after(tests.to_period);
            raw_next_period_range = Some((after(tests.shortest), after(tests.longest)));
            due_date = after(tests.longest);
            ovulation_test = Some(test);
        }
    }
    let next_period_end = next_period + Duration::days(period_length_days.max(1) as i64 - 1);
    let irregular = shortest_longest.filter(|_| method == ForecastMethod::KnausOgino);
    let raw_days_late = if today > due_date {
        (today - due_date).num_days().max(0) as u32
    } else {
        0
    };
    // Stop counting once the period is later than one typical cycle of the
    // user (day before the limit still counts; day after is stale/paused).
    let stale = raw_days_late > (cycle_days as u32).saturating_mul(STALE_AFTER_LATE_CYCLES);
    let days_late = if stale { 0 } else { raw_days_late };
    let next_period_range = if stale { None } else { raw_next_period_range };
    let (ovulation, fertile_window_start, fertile_window_end) =
        if stale || days_late > 0 {
            // Stale forecast or late period: show no ovulation/fertile guesses.
            (None, None, None)
        } else {
            // The fertile window and the ovulation estimate must describe the
            // same cycle: the first one whose window has not finished. If its
            // estimated ovulation day has already passed (irregular cycles),
            // show the window and no ovulation date.
            let mean = mean_cycle_length_days.max(1.0);
            let cycle = (0..)
                .map(|n| estimated_cycle(next_period, mean, irregular, ovulation_test, n))
                .find(|c| c.fertile_end >= today)
                .expect("later cycles always reach today");
            (
                Some(cycle.ovulation).filter(|ov| *ov >= today),
                Some(cycle.fertile_start),
                Some(cycle.fertile_end),
            )
        };
    Forecast {
        period_starts_analyzed,
        cycles_analyzed,
        mean_cycle_length_days,
        period_length_days,
        next_period,
        next_period_end,
        next_period_range,
        ovulation,
        fertile_window_start,
        fertile_window_end,
        days_late,
        stale,
        confidence,
        method,
        irregular,
        ovulation_test,
        pregnancy_test_from: pregnancy_test_from.unwrap_or(due_date),
    }
}

/// Forecast upcoming period / ovulation / fertile window from logged history.
///
/// Returns `None` when no period has been logged (no invented forecast).
/// `next_period` is still the expected date when it has passed; `today`
/// determines `days_late` and whether ovulation/fertile dates are hidden.
pub fn predict_forecast(history: &[DayLog], typical: &Typical, today: NaiveDate) -> Option<Forecast> {
    let clusters = current_run(period_clusters(history));
    if clusters.is_empty() {
        return None;
    }
    let starts: Vec<NaiveDate> = clusters.iter().map(|c| c.start).collect();
    let period_length = period_length_for_clusters(&clusters, typical, today);
    let last = *starts.last()?;
    let tests = tests_of_running_cycle(history, &clusters, today);
    let (cold_days, cold_method) = match typical.cycle_days {
        Some(days) => (days, ForecastMethod::StatedCycle),
        None => (DEFAULT_CYCLE_LENGTH_DAYS, ForecastMethod::ColdStart28Day),
    };

    // Cold start: fewer than 3 period starts.
    if starts.len() < MIN_PERIOD_STARTS_FOR_PERSONAL {
        return Some(build_forecast(
            starts.len(),
            0,
            cold_days as f64,
            cold_days as i64,
            None,
            period_length,
            last,
            Confidence::Low,
            cold_method,
            tests.as_ref(),
            today,
        ));
    }

    let lengths = cycle_lengths_between(&clusters);
    if lengths.is_empty() {
        // Defensive fallback: no usable cycle length.
        return Some(build_forecast(
            starts.len(),
            0,
            cold_days as f64,
            cold_days as i64,
            None,
            period_length,
            last,
            Confidence::Low,
            cold_method,
            tests.as_ref(),
            today,
        ));
    }
    let mean = lengths.iter().sum::<i64>() as f64 / lengths.len() as f64;
    let shortest = *lengths.iter().min().unwrap();
    let longest = *lengths.iter().max().unwrap();
    let regular = (longest - shortest) <= REGULAR_CYCLE_MAX_SPREAD_DAYS;
    let (method, confidence) = if regular {
        (
            ForecastMethod::RegularMean,
            if lengths.len() >= HIGH_CONFIDENCE_MIN_CYCLES {
                Confidence::High
            } else {
                Confidence::Medium
            },
        )
    } else {
        (ForecastMethod::KnausOgino, Confidence::Medium)
    };
    Some(build_forecast(
        starts.len(),
        lengths.len(),
        mean,
        mean.round() as i64,
        Some((shortest, longest)),
        period_length,
        last,
        confidence,
        method,
        tests.as_ref(),
        today,
    ))
}

/// Biological phase shown on the Today cycle ring.
///
/// Only observed bleeding days (`Period` with `estimated = false`) are facts;
/// all other phases are model estimates, and while a period is late no phase
/// is invented (`Late` / `Unestimated`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CyclePhase {
    Period,
    Follicular,
    Fertile,
    Luteal,
    /// Period is overdue: do not invent a follicular, fertile or luteal phase.
    Late,
    /// Intermediate days of a late cycle after the logged period ended.
    Unestimated,
}

impl CyclePhase {
    /// Short CSS token key matching prototype v3 (`p`, `f`, `o`, `l`), or `rest`.
    pub fn token_key(self) -> &'static str {
        match self {
            CyclePhase::Period => "p",
            CyclePhase::Follicular => "f",
            CyclePhase::Fertile => "o",
            CyclePhase::Luteal => "l",
            CyclePhase::Late => "p",
            CyclePhase::Unestimated => "rest",
        }
    }

    /// Whether this phase is inherently an estimate (note: a running period's
    /// future expected days also carry `CycleArc::estimated == true`).
    pub fn is_estimate(self) -> bool {
        matches!(
            self,
            CyclePhase::Follicular | CyclePhase::Fertile | CyclePhase::Luteal
        )
    }
}

/// One contiguous arc on the cycle ring (1-indexed inclusive cycle days).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CycleArc {
    pub from_day: u32,
    pub to_day: u32,
    pub phase: CyclePhase,
    pub estimated: bool,
}

impl CycleArc {
    /// Whether this arc represents a model estimate rather than observed data.
    pub fn is_estimate(&self) -> bool {
        self.estimated || self.phase.is_estimate()
    }
}

/// Cycle ring state when an active (non-stale) cycle exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveCycle {
    /// Day 1 of the current cycle (most recent period start on or before today).
    pub cycle_start: NaiveDate,
    /// Today's 1-indexed cycle day (`>= 1`).
    pub today_cycle_day: u32,
    /// Total days around the ring (personal cycle length, extended to
    /// `today_cycle_day` when inside a wider Knaus–Ogino window or when late).
    pub ring_days: u32,
    /// Expected length of this cycle before any overdue extension.
    pub expected_cycle_days: u32,
    /// True when the user logged bleeding in the current period cluster and
    /// today is still within or immediately following it.
    pub period_running: bool,
    /// Days past the expected period start/range (`0` when on time).
    pub days_late: u32,
    /// True when fewer than 3 period starts exist (named or default lengths).
    pub is_cold_start: bool,
    /// Ordered, non-overlapping phase arcs covering `1..=ring_days`.
    pub arcs: Vec<CycleArc>,
    /// 1-indexed cycle day of estimated ovulation within this cycle, if known
    /// and not late.
    pub ovulation_day: Option<u32>,
    /// Underlying forecast used to derive this ring.
    pub forecast: Forecast,
}

impl ActiveCycle {
    /// Look up the phase and whether it is estimated for a 1-indexed cycle day.
    pub fn phase_for_day(&self, cycle_day: u32) -> (CyclePhase, bool) {
        if let Some(arc) = self
            .arcs
            .iter()
            .find(|a| cycle_day >= a.from_day && cycle_day <= a.to_day)
        {
            return (arc.phase, arc.estimated);
        }
        if self.days_late > 0 {
            (CyclePhase::Late, false)
        } else {
            (CyclePhase::Luteal, true)
        }
    }

    /// Calendar date corresponding to a 1-indexed cycle day.
    pub fn date_for_day(&self, cycle_day: u32) -> NaiveDate {
        self.cycle_start + Duration::days(cycle_day.saturating_sub(1) as i64)
    }
}

/// Complete state needed to render the Today cycle ring honestly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CycleRingState {
    /// No periods have been logged on or before today.
    NoData,
    /// Forecast is paused after a long break (`forecast.stale == true`).
    Paused { last_period_start: NaiveDate },
    /// Active cycle with real cycle length and phase arcs.
    Active(ActiveCycle),
}

impl CycleRingState {
    /// Only the period, without the estimated phases between two of them.
    pub fn without_fertile(self) -> Self {
        match self {
            CycleRingState::Active(cycle) => CycleRingState::Active(ActiveCycle {
                arcs: without_phases(&cycle.arcs),
                ovulation_day: None,
                forecast: cycle.forecast.without_fertile(),
                ..cycle
            }),
            other => other,
        }
    }
}

/// The estimated phases, which all rest on the ovulation estimate, as one
/// piece without a name.
fn without_phases(arcs: &[CycleArc]) -> Vec<CycleArc> {
    let mut out: Vec<CycleArc> = Vec::new();
    for arc in arcs {
        let mut arc = *arc;
        if arc.phase.is_estimate() {
            arc = CycleArc { phase: CyclePhase::Unestimated, estimated: false, ..arc };
            if let Some(last) = out.last_mut().filter(|a| a.phase == CyclePhase::Unestimated) {
                last.to_day = arc.to_day;
                continue;
            }
        }
        out.push(arc);
    }
    out
}

/// Compute the Today cycle ring from logged history and `today`.
///
/// Uses the user's own cycle length and period length rather than a fixed
/// 28-day ring. Never invents phases when there is no period history, when
/// the forecast is paused (`stale`), or when the period is late (`days_late > 0`).
pub fn cycle_ring_state(history: &[DayLog], typical: &Typical, today: NaiveDate) -> CycleRingState {
    // Only past/today entries determine the current cycle.
    let past_history: Vec<DayLog> = history
        .iter()
        .filter(|l| l.date <= today)
        .cloned()
        .collect();
    let clusters = current_run(period_clusters(&past_history));
    let Some(last_cluster) = clusters.last() else {
        return CycleRingState::NoData;
    };
    let Some(forecast) = predict_forecast(&past_history, typical, today) else {
        return CycleRingState::NoData;
    };
    if forecast.stale {
        return CycleRingState::Paused {
            last_period_start: last_cluster.start,
        };
    }

    let cycle_start = last_cluster.start;
    let today_cycle_day = ((today - cycle_start).num_days().max(0) as u32) + 1;
    let expected_cycle_days = ((forecast.next_period - cycle_start).num_days().max(1)) as u32;
    let ring_days = expected_cycle_days.max(today_cycle_day).max(1);

    // Did this cycle's period end already, or is it still running?
    // A period whose last bleeding day is today (or yesterday when today is
    // still inside the expected bleeding length) counts as running. When only
    // the start is logged, it runs for the expected length.
    let observed_period_end = ((last_cluster.last_bleed - cycle_start).num_days().max(0) as u32) + 1;
    let period_running = last_cluster.last_bleed == today
        || ((today - last_cluster.last_bleed).num_days() == 1
            && today_cycle_day <= forecast.period_length_days)
        || (last_cluster.is_start_only() && today_cycle_day <= forecast.period_length_days);
    // With only the start logged, the days after it stay visible as an
    // estimate for the rest of the cycle.
    let period_arc_end = if period_running
        || (last_cluster.is_start_only() && forecast.days_late == 0)
    {
        observed_period_end
            .max(forecast.period_length_days)
            .min(ring_days)
    } else {
        observed_period_end.min(ring_days)
    };

    let mut arcs = Vec::new();
    if forecast.days_late > 0 {
        // Late period: show the observed bleeding at the start of this cycle,
        // an unestimated span after it, and the overdue tail — never invent
        // follicular, fertile or luteal phases while late.
        arcs.push(CycleArc {
            from_day: 1,
            to_day: period_arc_end,
            phase: CyclePhase::Period,
            estimated: false,
        });
        if period_arc_end < expected_cycle_days {
            arcs.push(CycleArc {
                from_day: period_arc_end + 1,
                to_day: expected_cycle_days,
                phase: CyclePhase::Unestimated,
                estimated: false,
            });
        }
        if today_cycle_day > expected_cycle_days {
            arcs.push(CycleArc {
                from_day: expected_cycle_days + 1,
                to_day: today_cycle_day,
                phase: CyclePhase::Late,
                estimated: false,
            });
        }
        return CycleRingState::Active(ActiveCycle {
            cycle_start,
            today_cycle_day,
            ring_days: today_cycle_day,
            expected_cycle_days,
            period_running,
            days_late: forecast.days_late,
            is_cold_start: matches!(
                forecast.method,
                ForecastMethod::ColdStart28Day | ForecastMethod::StatedCycle
            ),
            arcs,
            ovulation_day: None,
            forecast,
        });
    }

    // Active, on-time cycle: build ordered, non-overlapping phase arcs from
    // this person's real cycle length, period length, and forecast method.
    // Observed bleeding ends at `observed_period_end` (on or before today);
    // any remaining expected days of a running period are split into a
    // separate `estimated: true` arc so future days are never shown as facts.
    let obs_end = observed_period_end.min(today_cycle_day).min(ring_days);
    arcs.push(CycleArc {
        from_day: 1,
        to_day: obs_end,
        phase: CyclePhase::Period,
        estimated: false,
    });
    if period_arc_end > obs_end {
        arcs.push(CycleArc {
            from_day: obs_end + 1,
            to_day: period_arc_end,
            phase: CyclePhase::Period,
            estimated: true,
        });
    }

    // Place this cycle's fertile window & ovulation in 1-indexed cycle days.
    // Ovulation ≈ next_period - 14 => day = expected_cycle_days - 14 + 1.
    let ov_day_raw = expected_cycle_days as i64 - LUTEAL_PHASE_DAYS + 1;
    let (raw_fert_start, raw_fert_end, raw_ov_day) = if let Some(test) = forecast.ovulation_test {
        let test_day = (test - cycle_start).num_days() + 1;
        (test_day - FERTILE_BEFORE_TEST, test_day + FERTILE_AFTER_TEST, test_day + TEST_TO_OVULATION_DAYS)
    } else if let Some((shortest, longest)) = forecast.irregular {
        ((shortest - 18) + 1, (longest - 11) + 1, ov_day_raw)
    } else {
        (ov_day_raw - FERTILE_DAYS_BEFORE_OVULATION, ov_day_raw, ov_day_raw)
    };
    let ovulation_day =
        (raw_ov_day > period_arc_end as i64 && raw_ov_day <= ring_days as i64).then_some(raw_ov_day as u32);

    let after_period = period_arc_end + 1;
    if after_period <= ring_days {
        let fert_start = (raw_fert_start.max(after_period as i64)) as u32;
        let fert_end = (raw_fert_end.min(ring_days as i64)) as u32;
        if fert_start <= fert_end && fert_end >= after_period {
            if fert_start > after_period {
                arcs.push(CycleArc {
                    from_day: after_period,
                    to_day: fert_start - 1,
                    phase: CyclePhase::Follicular,
                    estimated: true,
                });
            }
            arcs.push(CycleArc {
                from_day: fert_start,
                to_day: fert_end,
                phase: CyclePhase::Fertile,
                estimated: true,
            });
            if fert_end < ring_days {
                arcs.push(CycleArc {
                    from_day: fert_end + 1,
                    to_day: ring_days,
                    phase: CyclePhase::Luteal,
                    estimated: true,
                });
            }
        } else {
            // Very short cycle where estimated ovulation falls inside period:
            // fill remaining days as estimated luteal without inverted arcs.
            arcs.push(CycleArc {
                from_day: after_period,
                to_day: ring_days,
                phase: CyclePhase::Luteal,
                estimated: true,
            });
        }
    }

    CycleRingState::Active(ActiveCycle {
        cycle_start,
        today_cycle_day,
        ring_days,
        expected_cycle_days,
        period_running,
        days_late: 0,
        is_cold_start: matches!(
                forecast.method,
                ForecastMethod::ColdStart28Day | ForecastMethod::StatedCycle
            ),
        arcs,
        ovulation_day,
        forecast,
    })
}

/// One horizontal cycle bar shown on Insights (completed past cycle or the
/// current cycle up to today).
///
/// Only logged bleeding (`phase == CyclePhase::Period && !estimated`) is a fact;
/// all other phase segments are explicitly marked `estimated: true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CycleBar {
    pub start: NaiveDate,
    pub length_days: u32,
    pub is_current: bool,
    pub arcs: Vec<CycleArc>,
}

impl CycleBar {
    /// Look up the `(phase, estimated)` of a 1-indexed cycle day in this bar.
    pub fn phase_for_day(&self, cycle_day: u32) -> Option<(CyclePhase, bool)> {
        self.arcs
            .iter()
            .find(|a| cycle_day >= a.from_day && cycle_day <= a.to_day)
            .map(|a| (a.phase, a.estimated))
    }
}

/// Symptom frequency and cycle-day distribution across logged cycles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymptomPattern {
    pub symptom: Symptom,
    pub total_count: usize,
    /// Sorted, deduplicated 1-indexed cycle days on which this symptom was logged.
    pub cycle_days: Vec<u32>,
}

/// Average mood score on a specific 1-indexed cycle day (`1.0` sad .. `5.0` good).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoodDayPoint {
    pub cycle_day: u32,
    pub mean_score: f64,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LengthPoint {
    pub start: NaiveDate,
    pub days: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LengthJudgement {
    TooFew,
    Usual,
    Varies(u32),
    Outside { shorter: bool, longer: bool, cycle_spread: Option<u32> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LengthTrend {
    /// Up to six points, oldest first. Everything else is worked out from them.
    pub points: Vec<LengthPoint>,
    pub average: f64,
    /// What is typical for this person: the average, one standard deviation to
    /// either side, in whole days. `None` with fewer than three lengths.
    pub typical: Option<(u32, u32)>,
    /// What is common for adults.
    pub usual: (u32, u32),
    pub axis: (u32, u32),
    pub judgement: LengthJudgement,
    /// Average and typical range as they were at each point, within the axis.
    /// The last one is `average` and `typical`, unrounded.
    pub moving: Vec<MovingLength>,
}

/// Worked out from a length and up to five before it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MovingLength {
    pub average: f64,
    /// `None` with fewer than three lengths.
    pub typical: Option<(f64, f64)>,
}

const INSIGHTS_RECENT_LIMIT: usize = 6;

/// The average, and one standard deviation to either side of it.
fn moving_length(points: &[LengthPoint]) -> MovingLength {
    let count = points.len() as f64;
    let average = points.iter().map(|p| f64::from(p.days)).sum::<f64>() / count;
    let typical = (points.len() >= 3).then(|| {
        let squares: f64 = points.iter().map(|p| (f64::from(p.days) - average).powi(2)).sum();
        let deviation = (squares / (count - 1.0)).sqrt();
        let of = |pick: fn(f64, f64) -> f64| points.iter().map(|p| f64::from(p.days)).reduce(pick);
        let (min, max) = (of(f64::min).unwrap_or(average), of(f64::max).unwrap_or(average));
        ((average - deviation).max(min), (average + deviation).min(max))
    });
    MovingLength { average, typical }
}

fn length_trend(mut points: Vec<LengthPoint>, is_cycle: bool) -> Option<LengthTrend> {
    let first = points.len().saturating_sub(INSIGHTS_RECENT_LIMIT);
    let mut moving: Vec<_> = (first..points.len())
        .map(|i| moving_length(&points[(i + 1).saturating_sub(INSIGHTS_RECENT_LIMIT)..=i]))
        .collect();
    points.drain(..first);
    let min = points.iter().map(|p| p.days).min()?;
    let max = points.iter().map(|p| p.days).max()?;
    let MovingLength { average, typical } = *moving.last()?;
    let typical = typical.map(|(from, to)| (from.round() as u32, to.round() as u32));
    let usual = if is_cycle { USUAL_CYCLE_LENGTH_DAYS } else { USUAL_PERIOD_LENGTH_DAYS };
    let shorter = min < usual.0;
    let longer = max > usual.1;
    let axis = (min.min(usual.0), max.max(usual.1));
    // An unusual length before the shown ones must not stretch the picture.
    let within = |days: f64| days.clamp(axis.0.into(), axis.1.into());
    for at in &mut moving {
        at.average = within(at.average);
        at.typical = at.typical.map(|(from, to)| (within(from), within(to)));
    }
    let spread = max - min;
    let cycle_spread = (is_cycle && i64::from(spread) > REGULAR_CYCLE_MAX_SPREAD_DAYS)
        .then_some(spread);
    let judgement = match (points.len(), shorter || longer, cycle_spread) {
        (0..=2, _, _) => LengthJudgement::TooFew,
        (_, true, _) => LengthJudgement::Outside { shorter, longer, cycle_spread },
        (_, false, Some(days)) => LengthJudgement::Varies(days),
        _ => LengthJudgement::Usual,
    };
    Some(LengthTrend {
        points,
        average,
        typical,
        usual,
        axis,
        judgement,
        moving,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleedingDay {
    pub day: u32,
    /// Unknown when every period reaching this day omitted the strength.
    pub flow: Option<Flow>,
    pub less_common: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleedingProfile {
    pub periods: usize,
    pub days: Vec<BleedingDay>,
    pub strongest_day: Option<u32>,
}

fn bleeding_profile(history: &[DayLog], periods: &[&PeriodCluster]) -> Option<BleedingProfile> {
    use std::collections::BTreeMap;

    let periods = &periods[periods.len().saturating_sub(INSIGHTS_RECENT_LIMIT)..];
    if periods.len() < 2 {
        return None;
    }
    let mut flows = BTreeMap::new();
    for log in history.iter().filter(|l| l.bleeding) {
        flows.entry(log.date).or_insert(log.flow);
    }
    let max_length = periods.iter().map(|p| p.bleeding_length_days()).max()?;
    let mut strongest = None;
    let days = (1..=max_length)
        .map(|day| {
            let mut observed = 0;
            let mut measured = 0;
            let mut total = 0;
            for period in periods.iter().filter(|p| p.bleeding_length_days() >= day) {
                let date = period.first_bleed + Duration::days(i64::from(day - 1));
                observed += 1;
                match flows.get(&date) {
                    Some(Flow::None) => continue,
                    Some(flow) => total += *flow as u32,
                    None => {}
                }
                measured += 1;
            }
            let flow = (measured > 0).then(|| {
                let average = f64::from(total) / f64::from(measured);
                if total > 0 && strongest.is_none_or(|(_, max)| average > max) {
                    strongest = Some((day, average));
                }
                Flow::from_i64(average.round() as i64)
            });
            BleedingDay { day, flow, less_common: observed * 2 < periods.len() }
        })
        .collect();
    Some(BleedingProfile { periods: periods.len(), days, strongest_day: strongest.map(|(day, _)| day) })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymptomPhaseCounts {
    pub symptom: Symptom,
    /// Logged days during period, follicular, fertile and luteal phases.
    pub counts: [usize; 4],
}

impl SymptomPhaseCounts {
    /// The phase with the most logged days, if there are enough and one leads.
    pub fn most_often(&self) -> Option<usize> {
        let most = *self.counts.iter().max()?;
        let mut leading = (0..4).filter(|i| self.counts[*i] == most);
        let first = leading.next()?;
        (leading.next().is_none() && self.counts.iter().sum::<usize>() >= 3).then_some(first)
    }
}

const FEELING_ROWS: usize = 4;

fn symptom_phase_index(phase: (CyclePhase, bool)) -> Option<usize> {
    match phase {
        (CyclePhase::Period, false) => Some(0),
        (CyclePhase::Follicular, _) => Some(1),
        (CyclePhase::Fertile, _) => Some(2),
        (CyclePhase::Luteal, _) => Some(3),
        _ => None,
    }
}

/// Complete, honest Insights summary derived from the same core calculations as
/// [`cycle_ring_state`] and [`predict_forecast`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CycleInsights {
    pub cycle_trend: Option<LengthTrend>,
    pub period_trend: Option<LengthTrend>,
    pub bleeding_profile: Option<BleedingProfile>,
    pub symptom_phases: Vec<SymptomPhaseCounts>,
    /// The same for feelings and energy, most frequent first.
    pub feeling_phases: Vec<SymptomPhaseCounts>,
    /// Completed usable cycles observed (used to state how many cycles insights
    /// are based on and avoid pattern claims when data is sparse).
    pub full_cycles: usize,
    /// Width of the cycle-day strip / mood wave (personal cycle length, clamped).
    pub strip_days: u32,
    /// Recent cycles (up to 3 completed + current), oldest first.
    pub bars: Vec<CycleBar>,
    /// Top symptoms by total logged count (up to 5).
    pub symptoms: Vec<SymptomPattern>,
    /// Number of logged days with at least one symptom mapped to a cycle day.
    pub symptom_log_days: usize,
    /// Mean mood score per cycle day (only days with actual logged moods).
    pub mood_points: Vec<MoodDayPoint>,
    /// Number of logged days with a mood mapped to a cycle day.
    pub mood_log_days: usize,
    /// Underlying ring state for the current cycle (single source of truth).
    pub ring_state: CycleRingState,
}

impl CycleInsights {
    /// Only what lies behind: during a pregnancy and until the period is back
    /// no cycle runs.
    pub fn without_current(mut self) -> Self {
        self.bars.retain(|bar| !bar.is_current);
        self.ring_state = CycleRingState::NoData;
        self
    }

    /// Pattern statements (symptom timing / mood curve) require at least 2 full
    /// cycles so single-cycle coincidences are not overstated as patterns.
    pub fn enough_for_patterns(&self) -> bool {
        self.full_cycles >= 2
    }

    /// Without the estimated phases and what is counted by them.
    pub fn without_fertile(mut self) -> Self {
        for bar in &mut self.bars {
            bar.arcs = without_phases(&bar.arcs);
        }
        self.symptom_phases.clear();
        self.feeling_phases.clear();
        self.ring_state = self.ring_state.without_fertile();
        self
    }
}

/// Map a stored mood i18n key to a numeric scale (`1.0` sad .. `5.0` good).
pub fn mood_score(mood_key: &str) -> Option<f64> {
    match mood_key {
        "mood.good" => Some(5.0),
        "mood.okay" => Some(4.0),
        "mood.neutral" => Some(3.0),
        "mood.low" => Some(2.0),
        "mood.sad" => Some(1.0),
        _ => None,
    }
}

/// Build phase arcs for a completed past cycle of `length_days` whose logged
/// bleeding lasted `observed_bleed_days`. Only observed bleeding is factual
/// (`estimated: false`); follicular, fertile and luteal segments are all
/// explicitly `estimated: true`. `test_day` is the day of the cycle with the
/// positive ovulation test.
fn completed_cycle_arcs(length_days: u32, observed_bleed_days: u32, test_day: Option<u32>) -> Vec<CycleArc> {
    let mut arcs = Vec::new();
    let bleed_end = observed_bleed_days.max(1).min(length_days);
    arcs.push(CycleArc {
        from_day: 1,
        to_day: bleed_end,
        phase: CyclePhase::Period,
        estimated: false,
    });
    let after_period = bleed_end + 1;
    if after_period > length_days {
        return arcs;
    }
    let ov_day = length_days as i64 - LUTEAL_PHASE_DAYS + 1;
    let (fert_start, fert_end) = match test_day.map(i64::from) {
        Some(test) => (test - FERTILE_BEFORE_TEST, test + FERTILE_AFTER_TEST),
        None => (ov_day - FERTILE_DAYS_BEFORE_OVULATION, ov_day),
    };
    let fert_start = fert_start.max(after_period as i64) as u32;
    let fert_end = fert_end.clamp(0, length_days as i64) as u32;
    if fert_start <= fert_end && fert_end >= after_period {
        if fert_start > after_period {
            arcs.push(CycleArc {
                from_day: after_period,
                to_day: fert_start - 1,
                phase: CyclePhase::Follicular,
                estimated: true,
            });
        }
        arcs.push(CycleArc {
            from_day: fert_start,
            to_day: fert_end,
            phase: CyclePhase::Fertile,
            estimated: true,
        });
        if fert_end < length_days {
            arcs.push(CycleArc {
                from_day: fert_end + 1,
                to_day: length_days,
                phase: CyclePhase::Luteal,
                estimated: true,
            });
        }
    } else {
        arcs.push(CycleArc {
            from_day: after_period,
            to_day: length_days,
            phase: CyclePhase::Luteal,
            estimated: true,
        });
    }
    arcs
}

/// Clip a ring's arcs to `1..=max_day` so the current cycle bar agrees 100%
/// with `cycle_ring_state` on every day up to today.
fn clip_arcs(arcs: &[CycleArc], max_day: u32) -> Vec<CycleArc> {
    arcs.iter()
        .filter(|a| a.from_day <= max_day)
        .map(|a| CycleArc {
            from_day: a.from_day,
            to_day: a.to_day.min(max_day),
            phase: a.phase,
            estimated: a.estimated,
        })
        .collect()
}

/// Compute honest Insights (cycle bars, symptom patterns, and mood curve)
/// directly from logged history and [`cycle_ring_state`].
pub fn cycle_insights(history: &[DayLog], typical: &Typical, today: NaiveDate) -> CycleInsights {
    use std::collections::{BTreeMap, BTreeSet};

    let past_history: Vec<DayLog> = history
        .iter()
        .filter(|l| l.date <= today)
        .cloned()
        .collect();
    let ring_state = cycle_ring_state(&past_history, typical, today);
    let clusters = period_clusters(&past_history);
    let starts: Vec<NaiveDate> = clusters.iter().map(|c| c.start).collect();
    let mut cycle_spans: Vec<_> = completed_cycle_spans(&clusters).collect();
    let cycle_trend = length_trend(
        cycle_spans.iter().map(|&(start, end)| LengthPoint {
            start,
            days: (end - start).num_days() as u32,
        }).collect(),
        true,
    );
    let finished: Vec<_> = finished_periods(&clusters, today).collect();
    let period_trend = length_trend(
        finished.iter().map(|p| LengthPoint {
            start: p.first_bleed,
            days: p.bleeding_length_days(),
        }).collect(),
        false,
    );
    let bleeding_profile = bleeding_profile(&past_history, &finished);
    let full_cycles = cycle_spans.len();

    let strip_days: u32 = match &ring_state {
        CycleRingState::Active(active) => active.expected_cycle_days.clamp(21, 45),
        _ => cycle_trend.as_ref().map_or_else(
            || typical.cycle_days.unwrap_or(DEFAULT_CYCLE_LENGTH_DAYS),
            |trend| (trend.average.round() as u32).clamp(21, 45),
        ),
    };

    let completed_bars: Vec<CycleBar> = cycle_spans.iter().map(|&(start, end)| {
        let period = &clusters[starts.binary_search(&start).expect("span starts at a period")];
        let len = (end - start).num_days() as u32;
        let bleed_days = ((period.last_bleed - start).num_days().max(0) as u32) + 1;
        let test_day = test_of_cycle(&past_history, start, end).map(|test| (test - start).num_days() as u32 + 1);
        CycleBar {
                start,
                length_days: len,
                is_current: false,
                arcs: completed_cycle_arcs(len, bleed_days, test_day),
        }
    }).collect();

    // Current cycle bar: directly from `ring_state` (single source of truth).
    let mut bars = completed_bars[completed_bars.len().saturating_sub(3)..].to_vec();
    match &ring_state {
        CycleRingState::Active(active) => {
            let cur_len = active.today_cycle_day.max(1);
            bars.push(CycleBar {
                start: active.cycle_start,
                length_days: cur_len,
                is_current: true,
                arcs: clip_arcs(&active.arcs, cur_len),
            });
            if let Some(tomorrow) = today.succ_opt() {
                cycle_spans.push((active.cycle_start, tomorrow));
            }
        }
        CycleRingState::Paused { last_period_start } => {
            if let Some(last) = clusters.last() {
                let cur_len = ((today - *last_period_start).num_days().max(0) as u32) + 1;
                let bleed_days =
                    ((last.last_bleed - last.start).num_days().max(0) as u32 + 1).min(cur_len);
                let mut arcs = vec![CycleArc {
                    from_day: 1,
                    to_day: bleed_days,
                    phase: CyclePhase::Period,
                    estimated: false,
                }];
                if bleed_days < cur_len {
                    arcs.push(CycleArc {
                        from_day: bleed_days + 1,
                        to_day: cur_len,
                        phase: CyclePhase::Unestimated,
                        estimated: false,
                    });
                }
                bars.push(CycleBar {
                    start: *last_period_start,
                    length_days: cur_len,
                    is_current: true,
                    arcs,
                });
            }
        }
        CycleRingState::NoData => {}
    }

    // Helper: map a log date to its 1-indexed cycle day inside a usable cycle.
    let cycle_day_of = |date: NaiveDate| -> Option<u32> {
        for &(s, e) in cycle_spans.iter().rev() {
            if date >= s && date < e {
                let d = ((date - s).num_days() as u32) + 1;
                if d <= strip_days {
                    return Some(d);
                }
            }
        }
        None
    };

    // Aggregate symptoms & mood points from real logs only.
    let mut sym_totals: BTreeMap<Symptom, (usize, BTreeSet<u32>)> = BTreeMap::new();
    let mut phase_days: BTreeMap<(Symptom, usize), BTreeSet<NaiveDate>> = BTreeMap::new();
    let mut symptom_log_days = 0usize;
    let mut mood_acc: BTreeMap<u32, (f64, usize)> = BTreeMap::new();
    let mut mood_log_days = 0usize;

    for log in past_history.iter().filter(|log| log.run.is_some()) {
        let cday = cycle_day_of(log.date);
        if !log.symptoms.is_empty() {
            let phase = match &ring_state {
                _ if full_cycles < 2 => None,
                CycleRingState::Active(active) if log.date >= active.cycle_start => {
                    let day = (log.date - active.cycle_start).num_days() as u32 + 1;
                    symptom_phase_index(active.phase_for_day(day))
                }
                _ => {
                    let index = completed_bars.partition_point(|bar| bar.start <= log.date);
                    index.checked_sub(1).and_then(|i| {
                        let bar = &completed_bars[i];
                        let day = (log.date - bar.start).num_days() as u32 + 1;
                        bar.phase_for_day(day).and_then(symptom_phase_index)
                    })
                }
            };
            let counted = log.counted();
            if cday.is_some() && !counted.is_empty() {
                symptom_log_days += 1;
            }
            if let Some(phase) = phase {
                let feelings = log.symptoms.iter().copied().filter(|s| s.is_feeling());
                for sym in counted.iter().copied().chain(feelings) {
                    phase_days.entry((sym, phase)).or_default().insert(log.date);
                }
            }
            for sym in counted {
                let entry = sym_totals.entry(sym).or_default();
                entry.0 += 1;
                entry.1.extend(cday);
            }
        }
        if let Some(score) = mood_score(&log.mood) {
            if let Some(d) = cday {
                mood_log_days += 1;
                let e = mood_acc.entry(d).or_insert((0.0, 0));
                e.0 += score;
                e.1 += 1;
            }
        }
    }

    let mut symptoms: Vec<SymptomPattern> = sym_totals
        .into_iter()
        .map(|(symptom, (total_count, days))| SymptomPattern {
            symptom,
            total_count,
            cycle_days: days.into_iter().collect(),
        })
        .collect();
    symptoms.sort_by(|a, b| {
        b.total_count
            .cmp(&a.total_count)
            .then_with(|| a.symptom.cmp(&b.symptom))
    });
    symptoms.truncate(5);
    let by_phase = |symptom: Symptom| SymptomPhaseCounts {
        symptom,
        counts: std::array::from_fn(|phase| phase_days.get(&(symptom, phase)).map_or(0, BTreeSet::len)),
    };
    let symptom_phases = if full_cycles >= 2 {
        symptoms.iter().map(|pattern| by_phase(pattern.symptom)).collect()
    } else {
        Vec::new()
    };
    let mut feeling_phases: Vec<SymptomPhaseCounts> = Symptom::ALL
        .iter()
        .filter(|s| s.is_feeling())
        .map(|s| by_phase(*s))
        .filter(|row| row.most_often().is_some())
        .collect();
    feeling_phases.sort_by_key(|row| std::cmp::Reverse(row.counts.iter().sum::<usize>()));
    feeling_phases.truncate(FEELING_ROWS);

    let mood_points: Vec<MoodDayPoint> = mood_acc
        .into_iter()
        .map(|(cycle_day, (sum, count))| MoodDayPoint {
            cycle_day,
            mean_score: sum / count as f64,
            count,
        })
        .collect();

    CycleInsights {
        cycle_trend,
        period_trend,
        bleeding_profile,
        symptom_phases,
        feeling_phases,
        full_cycles,
        strip_days,
        bars,
        symptoms,
        symptom_log_days,
        mood_points,
        mood_log_days,
        ring_state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DayLog, Flow};
    use chrono::{NaiveDate, Utc};

    // Most tests are about logged days alone.
    fn predict_forecast(history: &[DayLog], today: NaiveDate) -> Option<Forecast> {
        super::predict_forecast(history, &Typical::default(), today)
    }
    fn cycle_ring_state(history: &[DayLog], today: NaiveDate) -> CycleRingState {
        super::cycle_ring_state(history, &Typical::default(), today)
    }
    fn average_period_length_days(history: &[DayLog], today: NaiveDate) -> u32 {
        super::average_period_length_days(history, &Typical::default(), today)
    }

    #[test]
    fn outlook_reaches_further_with_more_confidence_and_fades_evenly() {
        for (periods, confidence, months) in
            [(1, Confidence::Low, 4), (4, Confidence::Medium, 7), (7, Confidence::High, 10)]
        {
            let logs = history_apart(28, periods);
            let today = logs.last().unwrap().date + Duration::days(5);
            let f = predict_forecast(&logs, today).unwrap();
            assert_eq!((f.confidence, confidence.outlook_months()), (confidence, months));
            let outlook = f.outlook(today);
            assert_eq!(outlook.iter().find(|s| s.kind == SpanKind::Period).unwrap().from, f.next_period);
            assert_eq!(outlook[0].strength, 1.0);
            assert!(outlook.windows(2).all(|w| w[0].from < w[1].from && w[0].strength >= w[1].strength));
            let ahead = |s: &ForecastSpan| (s.from - today).num_days() as f64 / DAYS_PER_MONTH;
            let last = outlook.last().unwrap();
            assert!(ahead(last) < months as f64 && ahead(last) > months as f64 - 1.0, "{confidence:?}");
            assert!(last.strength < 0.35, "{confidence:?} ends pale, not suddenly");
        }
    }

    #[test]
    fn outlook_starts_with_the_dates_of_the_forecast_on_every_day() {
        // Regular and irregular cycles, both with a mean that is not a whole number.
        for starts in [[0i64, 28, 57, 85], [0, 25, 60, 88]] {
            let first = day(2026, 1, 1);
            let logs: Vec<DayLog> = starts
                .iter()
                .map(|d| DayLog { bleeding: true, flow: Flow::Moderate, ..DayLog::new(first + Duration::days(*d), now()) })
                .collect();
            let last = logs.last().unwrap().date;
            for d in 0..28 {
                let today = last + Duration::days(d);
                let f = predict_forecast(&logs, today).unwrap();
                let outlook = f.outlook(today);
                let fertile = outlook.iter().find(|s| s.kind == SpanKind::Fertile).unwrap();
                assert_eq!(
                    (Some(fertile.from), Some(fertile.to), fertile.ovulation),
                    (f.fertile_window_start, f.fertile_window_end, f.ovulation),
                    "day {d}"
                );
                let period = outlook.iter().find(|s| s.kind == SpanKind::Period).unwrap();
                assert_eq!((period.from, period.to), (f.next_period, f.next_period_end));
            }
        }
    }

    #[test]
    fn later_cycles_do_not_drift_and_a_late_period_has_no_outlook() {
        // Mean 28.5 days: ten cycles are 285 days, not 290.
        let cycle = estimated_cycle(day(2026, 1, 1) + Duration::days(29), 28.5, None, None, 9);
        assert_eq!(cycle.next_start, day(2026, 1, 1) + Duration::days(285));

        let logs = history_apart(28, 4);
        let late = logs.last().unwrap().date + Duration::days(31);
        let f = predict_forecast(&logs, late).unwrap();
        assert!(f.days_late > 0 && f.outlook(late).is_empty());
    }

    fn now() -> chrono::NaiveDateTime {
        Utc::now().naive_utc()
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Period starts N days apart, one bleeding day each.
    fn history_apart(days: i64, count: usize) -> Vec<DayLog> {
        let base = day(2025, 1, 1);
        (0..count)
            .map(|i| {
                let mut log = DayLog::new(base + Duration::days(days * i as i64), now());
                log.bleeding = true;
                log
            })
            .collect()
    }

    /// Period starts at `starts`, one bleeding day each.
    fn history_at(base: NaiveDate, starts: &[i64]) -> Vec<DayLog> {
        starts
            .iter()
            .map(|&offset| {
                let mut log = DayLog::new(base + Duration::days(offset), now());
                log.bleeding = true;
                log
            })
            .collect()
    }

    #[test]
    fn insights_lengths_keep_the_band_and_use_only_completed_history() {
        let start = day(2025, 1, 1);
        let empty = cycle_insights(&[], &Typical::default(), start);
        assert!(empty.cycle_trend.is_none() && empty.period_trend.is_none());
        assert!(empty.bleeding_profile.is_none() && empty.symptom_phases.is_empty());

        let logs = history_at(start, &[0, 27, 55]);
        let ins = cycle_insights(&logs, &Typical::default(), start + Duration::days(54));
        let cycle = ins.cycle_trend.unwrap();
        assert_eq!(cycle.points, [LengthPoint { start, days: 27 }]);
        assert_eq!(cycle.axis, USUAL_CYCLE_LENGTH_DAYS);
        assert_eq!(cycle.judgement, LengthJudgement::TooFew);
        assert!(ins.period_trend.is_none());
    }

    #[test]
    fn trend_uses_only_the_shown_lengths() {
        let start = day(2025, 1, 1);
        let trend = |lengths: &[u32], cycle| {
            length_trend(lengths.iter().map(|&days| LengthPoint { start, days }).collect(), cycle)
                .unwrap()
        };
        assert_eq!(trend(&[21, 28, 22], true).judgement, LengthJudgement::Usual);
        assert_eq!(trend(&[21, 29, 22], true).judgement, LengthJudgement::Varies(8));
        assert_eq!(trend(&[2, 7, 4], false).judgement, LengthJudgement::Usual);
        assert_eq!(trend(&[2, 8, 1], false).judgement,
            LengthJudgement::Outside { shorter: true, longer: true, cycle_spread: None });
        let long = trend(&[27, 28, 101], true);
        assert_eq!(long.axis, (21, 101));
        assert_eq!(long.judgement,
            LengthJudgement::Outside { shorter: false, longer: true, cycle_spread: Some(74) });
        let recent = trend(&[90, 27, 27, 27, 27, 27, 27], true);
        assert_eq!(recent.points.len(), 6);
        assert_eq!(recent.judgement, LengthJudgement::Usual);
        assert_eq!((recent.average, recent.typical), (27.0, Some((27, 27))));
        assert_eq!(recent.axis, USUAL_CYCLE_LENGTH_DAYS);
        assert_eq!(trend(&[29, 28, 31, 27, 30, 28], true).typical, Some((27, 30)));
        assert_eq!(trend(&[5, 4, 5, 6, 5, 4], false).typical, Some((4, 6)));
        assert_eq!(trend(&[27, 28, 101], true).typical, Some((27, 94)));
        assert_eq!(trend(&[27, 31], true).typical, None);
    }

    #[test]
    fn typical_length_moves_along_with_the_cycles() {
        let start = day(2025, 1, 1);
        let trend = |lengths: &[u32]| {
            length_trend(lengths.iter().map(|&days| LengthPoint { start, days }).collect(), true)
                .unwrap()
        };
        // Longer and longer: average and range rise with every cycle.
        let rising = trend(&[26, 26, 27, 27, 28, 29, 30, 31, 32]);
        assert_eq!(rising.moving.len(), rising.points.len());
        assert!(rising.moving.windows(2).all(|w| w[0].average < w[1].average));
        assert!(rising.moving.windows(2).all(|w| w[0].typical.unwrap().0 <= w[1].typical.unwrap().0));
        let last = rising.moving[5];
        assert_eq!(last.average, rising.average);
        let (from, to) = last.typical.unwrap();
        assert_eq!(rising.typical, Some((from.round() as u32, to.round() as u32)));

        // Too few lengths at first: no range yet, but an average.
        let short = trend(&[27, 29, 28, 28]);
        assert_eq!(short.moving.iter().map(|m| m.typical.is_some()).collect::<Vec<_>>(),
            [false, false, true, true]);
        assert_eq!(short.moving[0].average, 27.0);

        // One very long cycle before the shown ones stays within the picture.
        let after = trend(&[90, 90, 27, 27, 27, 27, 27, 27]);
        assert_eq!(after.axis, USUAL_CYCLE_LENGTH_DAYS);
        assert!(after.moving.iter().all(|m| m.average <= 35.0 && m.typical.is_none_or(|t| t.1 <= 35.0)));
    }

    #[test]
    fn bleeding_profile_handles_spotting_gaps_unknown_flow_and_running_periods() {
        let start = day(2025, 1, 1);
        let logs: Vec<_> = [
            (0, Flow::Spotting), (1, Flow::Heavy), (3, Flow::Light),
            (28, Flow::None), (29, Flow::Heavy), (30, Flow::Light),
            (56, Flow::Spotting), (57, Flow::Heavy),
            (84, Flow::VeryHeavy), (85, Flow::VeryHeavy), (86, Flow::VeryHeavy),
        ].into_iter().map(|(offset, flow)| {
            let mut log = DayLog::new(start + Duration::days(offset), now());
            log.bleeding = true;
            log.flow = flow;
            log
        }).collect();
        let ins = cycle_insights(&logs, &Typical::default(), start + Duration::days(85));
        let period = ins.period_trend.unwrap();
        assert_eq!(period.points.iter().map(|point| point.days).collect::<Vec<_>>(), [4, 3, 2]);
        assert_eq!(period.points[0].start, start);
        let flow = ins.bleeding_profile.unwrap();
        assert_eq!(flow.periods, 3);
        assert_eq!(flow.strongest_day, Some(2));
        assert_eq!(flow.days, [
            BleedingDay { day: 1, flow: Some(Flow::Spotting), less_common: false },
            BleedingDay { day: 2, flow: Some(Flow::Heavy), less_common: false },
            BleedingDay { day: 3, flow: Some(Flow::Spotting), less_common: false },
            BleedingDay { day: 4, flow: Some(Flow::Light), less_common: true },
        ]);
        let mut unknown = logs;
        unknown[0].flow = Flow::None;
        let flow = cycle_insights(&unknown, &Typical::default(), start + Duration::days(45))
            .bleeding_profile.unwrap();
        assert_eq!(flow.days[0].flow, None);
        assert!(!flow.days[3].less_common);
    }

    #[test]
    fn symptom_phases_use_elapsed_phases_and_count_dates_once() {
        let start = day(2025, 1, 1);
        let mut logs = history_at(start, &[0, 28, 56, 84]);
        for offset in [0, 4, 10, 21, 21, 57, 62, 67, 82] {
            let mut log = DayLog::new(start + Duration::days(offset), now());
            log.symptoms = vec![Symptom::Cramps, Symptom::Cramps];
            logs.push(log);
        }
        let today = start + Duration::days(65);
        let ins = cycle_insights(&logs, &Typical::default(), today);
        // The current period's predicted extension and future fertile days don't count.
        assert_eq!(ins.symptom_phases[0].counts, [1, 2, 1, 1]);
        let today = start + Duration::days(86);
        logs.retain(|l| l.date != start + Duration::days(84));
        let ins = cycle_insights(&logs, &Typical::default(), today);
        let CycleRingState::Active(active) = &ins.ring_state else { panic!("expected active cycle") };
        assert_eq!(active.days_late, 2);
        assert_eq!(ins.ring_state, cycle_ring_state(&logs, today));
        assert_eq!(ins.symptom_phases[0].counts, [1, 1, 1, 1]);
    }

    /// One realistic 5-day period: spotting onset, heavy middle, taper.
    fn period_cluster(start: NaiveDate, now: chrono::NaiveDateTime) -> Vec<DayLog> {
        let flows = [
            Flow::Spotting,
            Flow::Moderate,
            Flow::Heavy,
            Flow::Moderate,
            Flow::Light,
        ];
        flows
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let mut l = DayLog::new(start + Duration::days(i as i64), now);
                l.bleeding = true;
                l.flow = *f;
                l
            })
            .collect()
    }

    fn bleeding_block(start: NaiveDate, days: i64) -> Vec<DayLog> {
        (0..days)
            .map(|i| {
                let mut l = DayLog::new(start + Duration::days(i), now());
                l.bleeding = true;
                l.flow = Flow::Heavy;
                l
            })
            .collect()
    }

    /// Periods 28 days apart from January 1st, and positive ovulation tests on
    /// the given days after that.
    fn tested(periods: i64, tests: &[i64]) -> Vec<DayLog> {
        let base = day(2026, 1, 1);
        let mut logs: Vec<DayLog> =
            (0..periods).flat_map(|n| bleeding_block(base + Duration::days(28 * n), 5)).collect();
        for test in tests {
            let mut log = DayLog::new(base + Duration::days(*test), now());
            log.toggle(Symptom::OvulationPositive);
            logs.push(log);
        }
        logs
    }

    fn at(n: i64) -> NaiveDate {
        day(2026, 1, 1) + Duration::days(n)
    }

    #[test]
    fn a_positive_ovulation_test_moves_the_running_cycle() {
        // Fourth cycle, tested on its days 20 to 22.
        let logs = tested(4, &[103, 104, 105]);
        let calendar = predict_forecast(&logs, at(102)).unwrap();
        assert_eq!((calendar.ovulation, calendar.next_period), (Some(at(126)), at(112)), "not known yet");
        assert_eq!((calendar.ovulation_test, calendar.pregnancy_test_from), (None, at(112)));

        for today in [103, 104, 105] {
            let f = predict_forecast(&logs, at(today)).unwrap();
            assert_eq!(f.ovulation_test, Some(at(103)), "the first test of the surge");
            assert_eq!(f.ovulation, Some(at(104)).filter(|ov| *ov >= at(today)));
            assert_eq!((f.fertile_window_start, f.fertile_window_end), (Some(at(99)), Some(at(105))));
            assert_eq!((f.next_period, f.next_period_range), (at(118), Some((at(116), at(120)))));
            assert_eq!(f.pregnancy_test_from, at(120));
            let outlook = f.outlook(at(today));
            assert_eq!((outlook[0].from, outlook[0].to), (at(99), at(105)));
            assert_eq!(outlook[1].from, at(118));
            // The next cycle counts from there with the usual length.
            assert_eq!(outlook[2].ovulation, Some(at(118 + 14)));
            assert_eq!(outlook[3].from, at(118 + 28));
        }
        assert_eq!(predict_forecast(&logs, at(120)).unwrap().days_late, 0);
        assert_eq!(predict_forecast(&logs, at(121)).unwrap().days_late, 1);
    }

    #[test]
    fn ring_follows_the_ovulation_test_on_every_day() {
        let logs = tested(4, &[103]);
        for today in 103..=120 {
            let CycleRingState::Active(ring) = cycle_ring_state(&logs, at(today)) else { panic!("active") };
            assert_eq!((ring.ovulation_day, ring.expected_cycle_days), (Some(21), 34));
            let fertile = ring.arcs.iter().find(|a| a.phase == CyclePhase::Fertile).unwrap();
            assert_eq!((fertile.from_day, fertile.to_day), (16, 22));
            assert!(ring.arcs.windows(2).all(|w| w[0].to_day + 1 == w[1].from_day));
            assert_eq!(ring.arcs.last().unwrap().to_day, ring.ring_days);
        }
    }

    #[test]
    fn tests_at_the_wrong_time_are_left_out() {
        let ovulation_test = |logs: &[DayLog], today| predict_forecast(logs, at(today)).unwrap().ovulation_test;
        assert_eq!(ovulation_test(&tested(2, &[28 + 5]), 40), None, "day 6");
        assert_eq!(ovulation_test(&tested(2, &[28 + 6]), 40), Some(at(34)), "day 7");
        assert_eq!(ovulation_test(&tested(2, &[14]), 40), None, "the cycle before");
        // Dips within a surge do not begin a new one, a longer break does.
        assert_eq!(ovulation_test(&tested(1, &[12, 15, 16]), 16), Some(at(12)));
        assert_eq!(ovulation_test(&tested(1, &[12, 18]), 18), Some(at(18)));

        // After a positive pregnancy test it only reacts to the pregnancy.
        let mut logs = tested(1, &[13, 30]);
        let mut positive = DayLog::new(at(29), now());
        positive.toggle(Symptom::PregnancyPositive);
        logs.push(positive);
        assert_eq!(ovulation_test(&logs, 30), Some(at(13)));
    }

    #[test]
    fn a_late_ovulation_test_does_not_put_off_the_pregnancy_test() {
        let f = |tests: &[i64], today| predict_forecast(&tested(1, tests), at(today)).unwrap();
        // The period was due on day 28: late ovulation, or a pregnancy.
        let late = f(&[30], 30);
        assert_eq!((late.days_late, late.ovulation), (0, Some(at(31))));
        assert_eq!(late.pregnancy_test_from, at(28));
        // A second surge soon after the first is a new try, a later one may not be.
        assert_eq!(f(&[12, 18], 18).pregnancy_test_from, at(18 + 17));
        assert_eq!(f(&[12, 24], 24).pregnancy_test_from, at(12 + 17));
        // It also starts a paused forecast again.
        assert!(f(&[], 70).stale);
        assert!(!f(&[70], 70).stale);
    }

    #[test]
    fn the_time_after_the_test_is_the_own_one_once_measured() {
        let next = |tests: &[i64]| {
            let f = predict_forecast(&tested(4, tests), at(110)).unwrap();
            ((f.next_period - at(100)).num_days(), f.next_period_range.map(|(a, b)| (b - a).num_days()))
        };
        assert_eq!(next(&[17, 45, 100]), (15, Some(6)), "two cycles: 15 ± 2, and 11 was possible");
        assert_eq!(next(&[17, 45, 73, 100]), (11, Some(4)));
        assert_eq!(next(&[2 + 8, 28 + 27, 73, 100]).0, 15, "18, 1 and 11 days: only two can be used");
    }

    #[test]
    fn finished_cycles_use_their_test_as_well() {
        let logs = tested(4, &[10, 28 + 18, 28 + 26, 56 + 7]);
        let bars = cycle_insights(&logs, &Typical::default(), at(90)).bars;
        let fertile = |n: usize| {
            let arc = bars[n].arcs.iter().find(|a| a.phase == CyclePhase::Fertile).unwrap();
            (arc.from_day, arc.to_day)
        };
        assert_eq!(fertile(0), (7, 13));
        assert_eq!(fertile(1), (15, 21), "not the one right before the period");
        assert_eq!(fertile(2), (10, 15), "no period within 20 days: calendar");
    }

    #[test]
    fn cold_start_uses_28_day_default() {
        // Only 2 period starts → cold start.
        let h = history_apart(30, 2);
        let base = day(2025, 1, 1);
        let last = base + Duration::days(30);
        let today = last + Duration::days(5);
        let f = predict_forecast(&h, today).unwrap();
        assert_eq!(f.method, ForecastMethod::ColdStart28Day);
        assert_eq!(f.confidence, Confidence::Low);
        assert_eq!(f.mean_cycle_length_days, 28.0);
        assert_eq!(f.period_starts_analyzed, 2);
        assert_eq!(f.cycles_analyzed, 0);
        assert_eq!(f.next_period, last + Duration::days(28));
        assert_eq!(f.next_period_range, None);
        assert_eq!(f.ovulation, Some(last + Duration::days(14)));
        assert_eq!(f.fertile_window_start, Some(last + Duration::days(9)));
        assert_eq!(f.fertile_window_end, Some(last + Duration::days(14)));
        assert_eq!(f.days_late, 0);
    }

    #[test]
    fn regular_cycle_overshadows_cold_start_but_needs_six_for_high() {
        // 3 starts exactly 28 days apart = 2 regular cycles → Medium.
        let base = day(2025, 1, 1);
        let h = history_apart(28, 3);
        let last = base + Duration::days(56);
        let f = predict_forecast(&h, last).unwrap();
        assert_eq!(f.method, ForecastMethod::RegularMean);
        assert_eq!(f.confidence, Confidence::Medium);
        assert_eq!(f.cycles_analyzed, 2);
        assert!((f.mean_cycle_length_days - 28.0).abs() < 1e-9);
        assert_eq!(f.next_period, last + Duration::days(28));
        assert_eq!(f.next_period_range, None);
        assert_eq!(f.ovulation, Some(last + Duration::days(14)));
        assert_eq!(f.fertile_window_end, Some(last + Duration::days(14)));
        assert_eq!(f.fertile_window_start, Some(last + Duration::days(9)));
    }

    #[test]
    fn high_confidence_requires_six_regular_cycles() {
        assert_eq!(HIGH_CONFIDENCE_MIN_CYCLES, 6);
        let base = day(2025, 1, 1);
        // 6 starts = 5 cycles: still Medium.
        let five = history_apart(28, 6);
        let f5 = predict_forecast(&five, base).unwrap();
        assert_eq!(f5.cycles_analyzed, 5);
        assert_eq!(f5.confidence, Confidence::Medium);
        // 7 starts = 6 cycles: High.
        let six = history_apart(28, 7);
        let f6 = predict_forecast(&six, base).unwrap();
        assert_eq!(f6.cycles_analyzed, 6);
        assert_eq!(f6.confidence, Confidence::High);
        assert_eq!(f6.method, ForecastMethod::RegularMean);
    }

    #[test]
    fn regular_constant_is_seven_day_spread() {
        assert_eq!(REGULAR_CYCLE_MAX_SPREAD_DAYS, 7);
        let base = day(2025, 1, 1);
        // Spread exactly 7 days (27..34) is regular.
        let regular = history_at(base, &[0, 27, 61, 95]);
        let fr = predict_forecast(&regular, base).unwrap();
        assert_eq!(fr.method, ForecastMethod::RegularMean);
        assert_eq!(fr.cycles_analyzed, 3);
        // Spread 8 days (26..34) is irregular.
        let irregular = history_at(base, &[0, 26, 60, 94]);
        let fi = predict_forecast(&irregular, base).unwrap();
        assert_eq!(fi.method, ForecastMethod::KnausOgino);
        assert_eq!(fi.confidence, Confidence::Medium);
    }

    #[test]
    fn irregular_cycles_use_knaus_ogino() {
        // Cycle lengths vary a lot (26, 38) → irregular.
        let base = day(2025, 1, 1);
        let h = history_at(base, &[0, 26, 26 + 38]);
        let last = base + Duration::days(26 + 38);
        let f = predict_forecast(&h, last).unwrap();
        assert_eq!(f.method, ForecastMethod::KnausOgino);
        assert_eq!(f.confidence, Confidence::Medium);
        assert_eq!(f.next_period_range, Some((last + Duration::days(26), last + Duration::days(38))));
        assert_eq!(f.next_period, last + Duration::days(32));
        // window_start = last + (shortest - 18); window_end = last + (longest - 11)
        assert_eq!(f.fertile_window_start, Some(last + Duration::days(8)));
        assert_eq!(f.fertile_window_end, Some(last + Duration::days(27)));
        assert_eq!(f.ovulation, Some(last + Duration::days(18)));
    }

    #[test]
    fn multi_day_periods_yield_one_start_each() {
        // Three realistic 5-day periods, 28 days apart → 3 starts on the
        // first full-flow day (spotting onset is not day 1), regular forecast.
        let base = day(2025, 1, 1);
        let mut h = Vec::new();
        for c in 0..3 {
            h.extend(period_cluster(base + Duration::days(28 * c), now()));
        }
        let starts = period_starts(&h);
        assert_eq!(starts.len(), 3);
        assert_eq!(starts[0], base + Duration::days(1));
        assert_eq!(starts[1], base + Duration::days(29));
        assert_eq!(starts[2], base + Duration::days(57));
        let last = starts[2];
        let f = predict_forecast(&h, last).unwrap();
        assert_eq!(f.method, ForecastMethod::RegularMean);
        assert_eq!(f.confidence, Confidence::Medium);
        assert!((f.mean_cycle_length_days - 28.0).abs() < 1e-9);
        assert_eq!(f.period_length_days, 5);
        assert_eq!(f.next_period_end, f.next_period + Duration::days(4));
    }

    #[test]
    fn skipped_logging_day_does_not_split_a_period() {
        // A missed logging day mid-period (2-day gap) stays one cluster.
        let base = day(2025, 3, 1);
        let mut h = Vec::new();
        for c in 0..3 {
            let mut p = period_cluster(base + Duration::days(28 * c), now());
            p.remove(2); // forgot to log the heavy day
            h.extend(p);
        }
        assert_eq!(period_starts(&h).len(), 3);
    }

    #[test]
    fn spotting_only_cluster_still_counts() {
        // A spotting-only bleed still marks a period (falls back to day 1).
        let base = day(2025, 1, 1);
        let mut h = Vec::new();
        for offset in [0, 28, 56] {
            let mut l = DayLog::new(base + Duration::days(offset), now());
            l.bleeding = true;
            l.flow = Flow::Spotting;
            h.push(l);
        }
        let starts = period_starts(&h);
        assert_eq!(starts, vec![base, base + Duration::days(28), base + Duration::days(56)]);
    }

    #[test]
    fn ignores_non_bleeding_and_dedups() {
        let base = day(2025, 1, 1);
        let h = vec![
            DayLog::new(base, now()),
            {
                let mut l = DayLog::new(base + Duration::days(28), now());
                l.bleeding = true;
                l
            },
            {
                let mut l = DayLog::new(base + Duration::days(28), now());
                l.bleeding = true;
                l
            },
            {
                let mut l = DayLog::new(base + Duration::days(56), now());
                l.bleeding = true;
                l
            },
        ];
        assert_eq!(period_starts(&h).len(), 2);
    }

    #[test]
    fn no_logged_period_returns_no_forecast() {
        let today = day(2026, 12, 25);
        assert!(predict_forecast(&[], today).is_none());
        // Non-bleeding observations are not a logged period.
        let mut log = DayLog::new(today, now());
        log.mood = "mood.okay".into();
        assert!(predict_forecast(&[log], today).is_none());
    }

    #[test]
    fn past_period_is_late_not_moved_and_hides_ovulation_fertile() {
        let base = day(2025, 1, 1);
        let h = history_apart(28, 4); // 3 regular cycles
        let last = base + Duration::days(84);
        let expected = last + Duration::days(28);
        let today = expected + Duration::days(3);
        let f = predict_forecast(&h, today).unwrap();
        assert_eq!(f.next_period, expected, "expected date was silently moved");
        assert_eq!(f.days_late, 3);
        assert_eq!(f.ovulation, None);
        assert_eq!(f.fertile_window_start, None);
        assert_eq!(f.fertile_window_end, None);
    }

    #[test]
    fn due_today_is_not_late_but_next_ovulation_is_ahead() {
        let base = day(2025, 1, 1);
        let h = history_apart(28, 4);
        let last = base + Duration::days(84);
        let due = last + Duration::days(28);
        let f = predict_forecast(&h, due).unwrap();
        assert_eq!(f.days_late, 0);
        assert_eq!(f.next_period, due);
        // Base ovulation for this cycle has passed; the next one is ahead.
        assert_eq!(f.ovulation, Some(due + Duration::days(14)));
        assert_eq!(f.fertile_window_start, Some(due + Duration::days(9)));
        assert_eq!(f.fertile_window_end, Some(due + Duration::days(14)));
    }

    #[test]
    fn ovulation_and_fertile_show_next_ahead_or_running() {
        let base = day(2025, 1, 1);
        let h = history_apart(28, 4);
        let last = base + Duration::days(84);
        let next_period = last + Duration::days(28);
        let base_ov = last + Duration::days(14);

        // Still ahead: today before ovulation. Base window shown.
        let f = predict_forecast(&h, base_ov - Duration::days(2)).unwrap();
        assert_eq!(f.ovulation, Some(base_ov));
        let fs = f.fertile_window_start.unwrap();
        let fe = f.fertile_window_end.unwrap();
        assert!(fs <= base_ov - Duration::days(2) && base_ov - Duration::days(2) <= fe);

        // Running: today is the last fertile day (ovulation).
        let f = predict_forecast(&h, base_ov).unwrap();
        assert_eq!(f.ovulation, Some(base_ov));
        assert_eq!(f.fertile_window_end, Some(base_ov));

        // Passed: advance to the next cycle's window, still ahead of today.
        let today = last + Duration::days(20);
        assert!(next_period > today);
        let f = predict_forecast(&h, today).unwrap();
        let ov = f.ovulation.unwrap();
        assert!(ov > today, "ovulation {ov} is not ahead of {today}");
        assert_eq!(ov, base_ov + Duration::days(28));
        assert_eq!(f.fertile_window_end, Some(ov));
    }

    #[test]
    fn range_shown_when_cycles_vary() {
        let base = day(2025, 1, 1);
        let h = history_at(base, &[0, 27, 56]); // gaps 27 and 29
        let last = base + Duration::days(56);
        let today = last + Duration::days(10);
        let f = predict_forecast(&h, today).unwrap();
        assert_eq!(f.method, ForecastMethod::RegularMean);
        assert_eq!(f.confidence, Confidence::Medium);
        assert_eq!(f.next_period_range, Some((last + Duration::days(27), last + Duration::days(29))));
        assert_eq!(f.next_period, last + Duration::days(28));
        assert_eq!(f.days_late, 0);
    }

    #[test]
    fn missed_period_gap_is_excluded_from_average() {
        let base = day(2025, 1, 1);
        // Gaps 28, 28, 56 (the 56-day gap is two missed 28-day cycles).
        let h = history_at(base, &[0, 28, 56, 112]);
        assert_eq!(cycle_lengths(&h), vec![28, 28]);
        let last = base + Duration::days(112);
        let f = predict_forecast(&h, last).unwrap();
        assert_eq!(f.period_starts_analyzed, 4);
        assert_eq!(f.cycles_analyzed, 2);
        assert!(
            (f.mean_cycle_length_days - 28.0).abs() < 1e-9,
            "missed month distorted mean to {}",
            f.mean_cycle_length_days
        );
        assert_eq!(f.method, ForecastMethod::RegularMean);
        assert_eq!(f.next_period, last + Duration::days(28));
        assert_eq!(f.next_period_range, None);

        // Even with only one normal gap beside a missed one (gaps 28, 56),
        // the lower-median reference keeps the 56-day gap from averaging in.
        let h2 = history_at(base, &[0, 28, 84]);
        assert_eq!(cycle_lengths(&h2), vec![28]);
        let f2 = predict_forecast(&h2, base + Duration::days(84)).unwrap();
        assert!((f2.mean_cycle_length_days - 28.0).abs() < 1e-9);
    }

    #[test]
    fn long_cycles_40_to_60_days_are_kept_as_real() {
        let base = day(2025, 1, 1);
        // Consistent long cycles: gaps 45, 50, 55 → all kept.
        let h = history_at(base, &[0, 45, 95, 150]);
        assert_eq!(cycle_lengths(&h), vec![45, 50, 55]);
        let last = base + Duration::days(150);
        let f = predict_forecast(&h, last).unwrap();
        assert_eq!(f.cycles_analyzed, 3);
        assert!((f.mean_cycle_length_days - 50.0).abs() < 1e-9);
        assert_eq!(f.next_period, last + Duration::days(50));
        assert_eq!(
            f.next_period_range,
            Some((last + Duration::days(45), last + Duration::days(55)))
        );
        assert_eq!(f.method, ForecastMethod::KnausOgino);

        // Long cycles within 40–60 are also kept in an irregular sequence.
        let h2 = history_at(base, &[0, 40, 85, 145]); // gaps 40, 45, 60
        assert_eq!(cycle_lengths(&h2), vec![40, 45, 60]);

        // A real 60-day cycle amid 28-day cycles is not close enough to 2×28
        // (±2 days) to be dismissed as a missed month.
        let h3 = history_at(base, &[0, 28, 56, 116, 144]); // gaps 28, 28, 60, 28
        assert_eq!(cycle_lengths(&h3), vec![28, 28, 60, 28]);
    }

    #[test]
    fn period_length_uses_average_or_named_default() {
        assert_eq!(DEFAULT_PERIOD_LENGTH_DAYS, 5);
        let base = day(2025, 1, 1);
        let today = base + Duration::days(62);
        assert_eq!(average_period_length_days(&[], today), DEFAULT_PERIOD_LENGTH_DAYS);
        let mut h = Vec::new();
        h.extend(bleeding_block(base, 3));
        h.extend(bleeding_block(base + Duration::days(28), 4));
        h.extend(bleeding_block(base + Duration::days(56), 5));
        assert_eq!(average_period_length_days(&h, today), 4);
        let f = predict_forecast(&h, today).unwrap();
        assert_eq!(f.period_length_days, 4);
        assert_eq!(f.next_period_end, f.next_period + Duration::days(3));
    }

    #[test]
    fn running_period_is_not_counted_as_finished() {
        let base = day(2025, 1, 1);

        // First day ever logged: the running period is excluded -> default 5.
        let first_day = vec![{
            let mut l = DayLog::new(base, now());
            l.bleeding = true;
            l
        }];
        let f = predict_forecast(&first_day, base).unwrap();
        assert_eq!(f.period_length_days, DEFAULT_PERIOD_LENGTH_DAYS);
        assert_eq!(f.next_period_end, f.next_period + Duration::days(4));

        // A period whose last bleeding day is yesterday is also possibly
        // running, so it is excluded too.
        assert_eq!(
            average_period_length_days(&first_day, base + Duration::days(1)),
            DEFAULT_PERIOD_LENGTH_DAYS
        );

        // Day 2 of a running period after three finished 5-day periods: the
        // running day-2 period must not pull the average down.
        let mut h = Vec::new();
        for start in [0i64, 28, 56] {
            h.extend(bleeding_block(base + Duration::days(start), 5));
        }
        let current = base + Duration::days(84);
        h.extend(bleeding_block(current, 2));
        let today = current + Duration::days(1);
        assert_eq!(average_period_length_days(&h, today), 5);
        let f = predict_forecast(&h, today).unwrap();
        assert_eq!(f.period_length_days, 5);
        assert_eq!(f.next_period_end, f.next_period + Duration::days(4));

        // A single logged day never measures a length, however long ago it was.
        let finished_day = base + Duration::days(2);
        assert_eq!(
            average_period_length_days(&first_day, finished_day),
            DEFAULT_PERIOD_LENGTH_DAYS
        );
    }

    #[test]
    fn named_lengths_fill_in_until_they_can_be_measured() {
        let start = day(2025, 1, 1);
        let named = Typical { cycle_days: Some(33), period_days: Some(4) };
        let first_day = bleeding_block(start, 1);
        let f = super::predict_forecast(&first_day, &named, start + Duration::days(10)).unwrap();
        assert_eq!(f.method, ForecastMethod::StatedCycle);
        assert_eq!(f.confidence, Confidence::Low);
        assert_eq!((f.mean_cycle_length_days, f.period_length_days), (33.0, 4));
        assert_eq!(f.next_period, start + Duration::days(33));
        assert_eq!(f.next_period_end, start + Duration::days(36));
        assert_eq!(f.ovulation, Some(start + Duration::days(19)));

        // Only one of the two named: the other stays at its default.
        let only_period = Typical { cycle_days: None, period_days: Some(3) };
        let f = super::predict_forecast(&first_day, &only_period, start).unwrap();
        assert_eq!((f.method, f.period_length_days), (ForecastMethod::ColdStart28Day, 3));

        // Measured values win: three 5-day periods 28 days apart.
        let mut h = Vec::new();
        for offset in [0i64, 28, 56] {
            h.extend(bleeding_block(start + Duration::days(offset), 5));
        }
        let f = super::predict_forecast(&h, &named, start + Duration::days(70)).unwrap();
        assert_eq!((f.method, f.period_length_days), (ForecastMethod::RegularMean, 5));
        assert_eq!(f.mean_cycle_length_days, 28.0);

        let odd = Typical { cycle_days: Some(400), period_days: Some(0) };
        assert_eq!(odd.checked(), Typical::default());
    }

    #[test]
    fn a_logged_start_runs_for_the_expected_length() {
        let start = day(2025, 1, 1);
        let first_day = bleeding_block(start, 1);
        let ring = |typical: Typical, d: i64| {
            match super::cycle_ring_state(&first_day, &typical, start + Duration::days(d)) {
                CycleRingState::Active(c) => c,
                other => panic!("expected active cycle, got {other:?}"),
            }
        };
        // Day 4 of 5: running, but only day 1 is a fact.
        let c = ring(Typical::default(), 3);
        assert!(c.period_running);
        assert_eq!(c.phase_for_day(1), (CyclePhase::Period, false));
        assert_eq!(c.phase_for_day(4), (CyclePhase::Period, true));
        // Long over, the days after the start are still an estimate.
        let c = ring(Typical::default(), 9);
        assert!(!c.period_running);
        assert_eq!(c.phase_for_day(5), (CyclePhase::Period, true));
        assert_eq!(c.phase_for_day(6).0, CyclePhase::Follicular);
        // Late: only the logged day is shown, nothing is presented as a fact.
        let c = ring(Typical::default(), 30);
        assert_eq!(c.phase_for_day(1), (CyclePhase::Period, false));
        assert_eq!(c.phase_for_day(2).0, CyclePhase::Unestimated);
        // The same day with a named length of 3 days: over.
        let c = ring(Typical { cycle_days: Some(35), period_days: Some(3) }, 3);
        assert!(!c.period_running);
        assert_eq!(c.ring_days, 35);
        assert_eq!(c.phase_for_day(4).0, CyclePhase::Follicular);
    }

    #[test]
    fn long_break_after_one_typical_cycle_pauses_forecast() {
        let base = day(2025, 1, 1);
        // 30-day regular cycles: 4 starts = 3 cycles, mean=30, Medium.
        let h = history_apart(30, 4);
        let last = base + Duration::days(90);
        let expected = last + Duration::days(30);
        let day_before = expected + Duration::days(30);
        let day_after = day_before + Duration::days(1);

        let f = predict_forecast(&h, day_before).unwrap();
        assert!(!f.stale, "day before limit is still an active forecast");
        assert_eq!(f.days_late, 30);
        assert_eq!(f.next_period, expected, "expected date is not moved");
        assert_eq!(f.next_period_range, None);

        let f = predict_forecast(&h, day_after).unwrap();
        assert!(f.stale, "day after one typical cycle late is stale");
        assert_eq!(f.days_late, 0, "lateness stops counting once stale");
        assert_eq!(f.next_period_range, None);
        assert_eq!(f.ovulation, None);
        assert_eq!(f.fertile_window_start, None);
        assert_eq!(f.fertile_window_end, None);
    }

    #[test]
    fn irregular_running_window_and_ovulation_describe_same_cycle() {
        let base = day(2025, 1, 1);
        // Gaps 25 and 35 -> irregular, mean 30.
        let h = history_at(base, &[0, 25, 60]);
        let last = base + Duration::days(60);
        let today = last + Duration::days(20);
        let f = predict_forecast(&h, today).unwrap();
        assert_eq!(f.method, ForecastMethod::KnausOgino);
        assert!(!f.stale);
        assert_eq!(f.days_late, 0);
        assert_eq!(f.next_period, last + Duration::days(30));
        // Window days 7..=24 is still running on day 20.
        assert_eq!(f.fertile_window_start, Some(last + Duration::days(7)));
        assert_eq!(f.fertile_window_end, Some(last + Duration::days(24)));
        // Estimated ovulation day 16 already passed in that same cycle, so
        // it must not jump ahead to the next cycle while the window runs.
        assert_eq!(f.ovulation, None);

        // Once the window ends, both advance together to the next cycle.
        let later = last + Duration::days(26);
        let f2 = predict_forecast(&h, later).unwrap();
        assert_eq!(f2.fertile_window_start, Some(last + Duration::days(37)));
        assert_eq!(f2.fertile_window_end, Some(last + Duration::days(54)));
        assert_eq!(f2.ovulation, Some(last + Duration::days(46)));
    }

    #[test]
    fn ring_no_data_returns_no_data_even_with_non_bleeding_logs() {
        let today = day(2026, 12, 25);
        assert_eq!(cycle_ring_state(&[], today), CycleRingState::NoData);
        let mut mood_only = DayLog::new(today, now());
        mood_only.mood = "mood.good".into();
        assert_eq!(cycle_ring_state(&[mood_only], today), CycleRingState::NoData);
    }

    #[test]
    fn ring_first_period_only_uses_cold_start_28_day_ring() {
        let start = day(2026, 12, 2);
        let mut logs = Vec::new();
        for d in 0..5 {
            let mut l = DayLog::new(start + Duration::days(d), now());
            l.bleeding = true;
            l.flow = Flow::Moderate;
            logs.push(l);
        }
        let today = day(2026, 12, 25); // day 24
        let CycleRingState::Active(c) = cycle_ring_state(&logs, today) else {
            panic!("expected active cycle");
        };
        assert!(c.is_cold_start);
        assert_eq!(c.ring_days, 28);
        assert_eq!(c.today_cycle_day, 24);
        assert!(!c.period_running);
        assert_eq!(c.days_late, 0);
        assert_eq!(c.ovulation_day, Some(15));
        assert_eq!(c.phase_for_day(1), (CyclePhase::Period, false));
        assert_eq!(c.phase_for_day(5), (CyclePhase::Period, false));
        assert_eq!(c.phase_for_day(6), (CyclePhase::Follicular, true));
        assert_eq!(c.phase_for_day(10), (CyclePhase::Fertile, true));
        assert_eq!(c.phase_for_day(15), (CyclePhase::Fertile, true));
        assert_eq!(c.phase_for_day(16), (CyclePhase::Luteal, true));
        assert_eq!(c.phase_for_day(24), (CyclePhase::Luteal, true));
    }

    #[test]
    fn ring_period_running_marks_today_as_observed_period() {
        let start = day(2026, 12, 24);
        let mut logs = Vec::new();
        for d in 0..2 {
            let mut l = DayLog::new(start + Duration::days(d), now());
            l.bleeding = true;
            l.flow = Flow::Heavy;
            logs.push(l);
        }
        let today = day(2026, 12, 25); // day 2, bleeding today
        let CycleRingState::Active(c) = cycle_ring_state(&logs, today) else {
            panic!("expected active cycle");
        };
        assert!(c.period_running);
        assert_eq!(c.today_cycle_day, 2);
        assert_eq!(c.phase_for_day(1), (CyclePhase::Period, false));
        assert_eq!(c.phase_for_day(2), (CyclePhase::Period, false));
        // Future expected days (3..=5) are split into an estimated period arc.
        assert_eq!(c.phase_for_day(3), (CyclePhase::Period, true));
        assert_eq!(c.phase_for_day(5), (CyclePhase::Period, true));
        assert_eq!(c.arcs[0], CycleArc { from_day: 1, to_day: 2, phase: CyclePhase::Period, estimated: false });
        assert!(!c.arcs[0].is_estimate());
        assert_eq!(c.arcs[1], CycleArc { from_day: 3, to_day: 5, phase: CyclePhase::Period, estimated: true });
        assert!(c.arcs[1].is_estimate());
    }

    #[test]
    fn ring_period_late_invents_no_phase_and_stale_pauses() {
        let base = day(2026, 9, 1);
        let mut logs = Vec::new();
        for s in [0i64, 28, 56, 84] {
            for d in 0..4 {
                let mut l = DayLog::new(base + Duration::days(s + d), now());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                logs.push(l);
            }
        }
        let last = base + Duration::days(84);
        let expected = last + Duration::days(28);
        let late_today = expected + Duration::days(4); // day 33, 4 days late
        let CycleRingState::Active(c) = cycle_ring_state(&logs, late_today) else {
            panic!("expected active late cycle");
        };
        assert_eq!(c.days_late, 4);
        assert_eq!(c.today_cycle_day, 33);
        assert_eq!(c.ring_days, 33);
        assert_eq!(c.ovulation_day, None);
        assert_eq!(c.phase_for_day(1), (CyclePhase::Period, false));
        assert_eq!(c.phase_for_day(33), (CyclePhase::Late, false));
        // Must not invent follicular, fertile or luteal arcs when late.
        assert!(c.arcs.iter().all(|a| !matches!(
            a.phase,
            CyclePhase::Follicular | CyclePhase::Fertile | CyclePhase::Luteal
        )));

        // Past one typical cycle late -> Paused (stale).
        let stale_today = expected + Duration::days(29);
        assert_eq!(
            cycle_ring_state(&logs, stale_today),
            CycleRingState::Paused {
                last_period_start: last
            }
        );
    }

    #[test]
    fn ring_adapts_to_very_short_21_day_and_very_long_42_day_cycles() {
        let base = day(2026, 1, 1);
        // Very short: 21-day cycles, 5-day period.
        let mut short_logs = Vec::new();
        for s in [0i64, 21, 42, 63] {
            for d in 0..5 {
                let mut l = DayLog::new(base + Duration::days(s + d), now());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                short_logs.push(l);
            }
        }
        let short_today = base + Duration::days(63 + 10); // day 11
        let CycleRingState::Active(short) = cycle_ring_state(&short_logs, short_today) else {
            panic!("expected active short cycle");
        };
        assert_eq!(short.ring_days, 21);
        assert_eq!(short.ovulation_day, Some(8));
        // Period 1..=5, Fertile 6..=8 (no follicular gap), Luteal 9..=21.
        assert_eq!(short.arcs.len(), 3);
        assert_eq!(short.arcs[0], CycleArc { from_day: 1, to_day: 5, phase: CyclePhase::Period, estimated: false });
        assert_eq!(short.arcs[1], CycleArc { from_day: 6, to_day: 8, phase: CyclePhase::Fertile, estimated: true });
        assert_eq!(short.arcs[2], CycleArc { from_day: 9, to_day: 21, phase: CyclePhase::Luteal, estimated: true });

        // Very long: 42-day cycles, 5-day period.
        let mut long_logs = Vec::new();
        for s in [0i64, 42, 84, 126] {
            for d in 0..5 {
                let mut l = DayLog::new(base + Duration::days(s + d), now());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                long_logs.push(l);
            }
        }
        let long_today = base + Duration::days(126 + 20); // day 21
        let CycleRingState::Active(long) = cycle_ring_state(&long_logs, long_today) else {
            panic!("expected active long cycle");
        };
        assert_eq!(long.ring_days, 42);
        assert_eq!(long.ovulation_day, Some(29));
        assert_eq!(long.arcs.len(), 4);
        assert_eq!(long.arcs[0], CycleArc { from_day: 1, to_day: 5, phase: CyclePhase::Period, estimated: false });
        assert_eq!(long.arcs[1], CycleArc { from_day: 6, to_day: 23, phase: CyclePhase::Follicular, estimated: true });
        assert_eq!(long.arcs[2], CycleArc { from_day: 24, to_day: 29, phase: CyclePhase::Fertile, estimated: true });
        assert_eq!(long.arcs[3], CycleArc { from_day: 30, to_day: 42, phase: CyclePhase::Luteal, estimated: true });
    }

    #[test]
    fn insights_agrees_with_ring_on_current_cycle_and_marks_past_estimates() {
        let base = day(2026, 9, 1);
        let mut logs = Vec::new();
        // Two completed cycles (29d and 27d) plus current cycle on day 20.
        for (start_off, bleed_days) in [(0i64, 5i64), (29, 4), (56, 5)] {
            for d in 0..bleed_days {
                let mut l = DayLog::new(base + Duration::days(start_off + d), now());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                l.symptoms.push(Symptom::Cramps);
                l.mood = "mood.low".into();
                logs.push(l);
            }
            let mut mid = DayLog::new(base + Duration::days(start_off + 13), now());
            mid.symptoms.extend([Symptom::LibidoHigh, Symptom::Calm]);
            mid.mood = "mood.good".into();
            logs.push(mid);
        }
        let today = base + Duration::days(56 + 19); // day 20 of current cycle
        let ins = cycle_insights(&logs, &Typical::default(), today);
        let CycleRingState::Active(ring) = cycle_ring_state(&logs, today) else {
            panic!("expected active ring");
        };

        assert_eq!(ins.full_cycles, 2);
        assert!(ins.enough_for_patterns());
        assert_eq!(ins.bars.len(), 3);

        // Current bar must match `cycle_ring_state` on EVERY day 1..=today_cycle_day.
        let cur_bar = ins.bars.last().unwrap();
        assert!(cur_bar.is_current);
        assert_eq!(cur_bar.length_days, ring.today_cycle_day);
        for d in 1..=ring.today_cycle_day {
            assert_eq!(
                cur_bar.phase_for_day(d),
                Some(ring.phase_for_day(d)),
                "current bar and ring disagreed on day {d}"
            );
        }

        // Completed past bars: ONLY logged bleeding is factual; every other phase is estimated!
        for past in &ins.bars[..2] {
            assert!(!past.is_current);
            for arc in &past.arcs {
                if arc.phase == CyclePhase::Period {
                    assert!(!arc.estimated, "logged period must be factual");
                } else {
                    assert!(arc.estimated, "past {:?} arc must be marked estimated", arc.phase);
                    assert!(arc.is_estimate());
                }
            }
        }

        // Symptoms & mood curve come from real logs only.
        assert_eq!(ins.symptoms[0].symptom, Symptom::Cramps);
        assert!(ins.symptoms.iter().any(|s| s.symptom == Symptom::LibidoHigh && s.cycle_days.contains(&14)));
        assert_eq!(ins.feeling_phases.len(), 1);
        assert_eq!(ins.feeling_phases[0].most_often(), Some(2));
        assert!(ins.mood_points.iter().any(|p| p.cycle_day == 14 && (p.mean_score - 5.0).abs() < 0.01));
        assert!(ins.mood_points.iter().any(|p| p.cycle_day == 1 && (p.mean_score - 2.0).abs() < 0.01));
    }

    #[test]
    fn without_fertile_days_only_the_period_is_left() {
        let logs: Vec<DayLog> = [day(2026, 10, 1), day(2026, 10, 29), day(2026, 11, 26)]
            .into_iter()
            .flat_map(|start| (0..4).map(move |n| start + Duration::days(n)))
            .map(|date| {
                let mut log = DayLog::new(date, now());
                log.bleeding = true;
                log.flow = Flow::Moderate;
                log.symptoms = vec![Symptom::Cramps];
                log
            })
            .collect();
        let today = day(2026, 12, 6);
        let full = cycle_insights(&logs, &Typical::default(), today);
        assert!(!full.symptom_phases.is_empty());
        let ins = full.without_fertile();
        assert!(ins.symptom_phases.is_empty());
        assert!(!ins.symptoms.is_empty());
        let CycleRingState::Active(ring) = &ins.ring_state else { panic!("active") };
        let rest = CycleArc { from_day: 5, to_day: 28, phase: CyclePhase::Unestimated, estimated: false };
        assert_eq!(ring.arcs[1..], [rest]);
        assert_eq!((ring.ovulation_day, ring.forecast.ovulation), (None, None));
        assert_eq!(ring.forecast.next_period, day(2026, 12, 24));
        for bar in &ins.bars {
            assert_eq!(bar.arcs.len(), 2, "{bar:?}");
            assert_eq!(bar.arcs[1].to_day, bar.length_days);
        }
    }

    #[test]
    fn insights_with_sparse_data_reports_few_cycles_and_no_invented_patterns() {
        // Empty log -> 0 full cycles, no bars, no symptoms, no mood points.
        let today = day(2026, 12, 25);
        let empty = cycle_insights(&[], &Typical::default(), today);
        assert_eq!(empty.full_cycles, 0);
        assert!(!empty.enough_for_patterns());
        assert!(empty.bars.is_empty());
        assert!(empty.symptoms.is_empty());
        assert!(empty.mood_points.is_empty());

        // Single period only -> 0 full cycles, not enough for patterns.
        let mut l = DayLog::new(day(2026, 12, 20), now());
        l.bleeding = true;
        l.flow = Flow::Heavy;
        l.mood = "mood.okay".into();
        let single = cycle_insights(&[l], &Typical::default(), today);
        assert_eq!(single.full_cycles, 0);
        assert!(!single.enough_for_patterns());
        assert_eq!(single.bars.len(), 1);
        assert_eq!(single.mood_points.len(), 1);
    }
}
