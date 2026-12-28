//! Forecast display formatting helpers (shared by Today, Calendar, and Insights).

use std::borrow::Cow;

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::DayLog;
use menstrual_core::purpose::{Aim, Purpose};
use menstrual_core::symptom::Symptom;
use menstrual_core::predictions::{
    cycle_ring_state, predict_forecast, Confidence, CycleRingState, Forecast, ForecastMethod,
    ForecastSpan, SpanKind, Typical, HIGH_CONFIDENCE_MIN_CYCLES, REGULAR_CYCLE_MAX_SPREAD_DAYS,
};

use crate::i18n::{day_unit, format_date, format_decimal, format_range, t, t_plural_count, t_plural_small};
use crate::ui::today::short_day_month;

/// `Based on 1 period` / `Based on N periods` (localized singular/plural).
pub(crate) fn based_display(locale: &str, periods: usize) -> String {
    t_plural_count(
        locale,
        "forecast.based_one",
        "forecast.based_one_n",
        "forecast.based_few",
        "forecast.based",
        periods as u64,
    )
}

/// Why the dates are what they are, while a positive ovulation test decides.
pub(crate) fn from_test_display(locale: &str, f: &Forecast) -> Option<String> {
    let date = short_day_month(locale, f.ovulation_test?);
    Some(t(locale, "forecast.from_test").replace("{date}", &date))
}

/// Localized confidence label. The German card uses the `Zuverlässigkeit`
/// scale `Hoch` / `Mittel` / `Gering`.
pub(crate) fn confidence_label(locale: &str, c: Confidence) -> String {
    let key = match c {
        Confidence::Low => "confidence.low",
        Confidence::Medium => "confidence.medium",
        Confidence::High => "confidence.high",
    };
    t(locale, key)
}

/// Confidence in its own colour, with one to three filled bars so that it can
/// be told apart without seeing colours.
#[component]
pub(crate) fn ConfidenceTag(locale: String, confidence: Confidence) -> Element {
    let (class, level) = match confidence {
        Confidence::Low => ("conf conf-low", 1),
        Confidence::Medium => ("conf conf-med", 2),
        Confidence::High => ("conf conf-high", 3),
    };
    rsx! {
        span { class: "{class}", "data-testid": "confidence",
            svg { class: "conf-bars", view_box: "0 0 14 12", "aria-hidden": "true",
                for i in 0..3u32 {
                    rect {
                        key: "{i}",
                        x: "{i * 5}", y: "{8 - i * 4}", width: "4", height: "{4 + i * 4}", rx: "1.4",
                        opacity: if i < level { "1" } else { "0.28" },
                    }
                }
            }
            "{confidence_label(&locale, confidence)}"
        }
    }
}

/// Why the forecast has this confidence: names the regular-cycle rule value
/// (`REGULAR_CYCLE_MAX_SPREAD_DAYS`) and the high-confidence cycle minimum.
pub(crate) fn confidence_reason(locale: &str, f: &Forecast) -> String {
    match f.confidence {
        Confidence::High => t_plural_count(
            locale,
            "forecast.why.high_one_n",
            "forecast.why.high_one_n",
            "forecast.why.high_few",
            "forecast.why.high",
            f.cycles_analyzed as u64,
        )
        .replace("{spread}", &REGULAR_CYCLE_MAX_SPREAD_DAYS.to_string()),
        Confidence::Medium if f.method == ForecastMethod::KnausOgino => {
            t(locale, "forecast.why.irregular")
                .replace("{spread}", &REGULAR_CYCLE_MAX_SPREAD_DAYS.to_string())
        }
        Confidence::Medium => t_plural_small(
            locale,
            "forecast.why.medium_one",
            "forecast.why.medium_few",
            "forecast.why.medium",
            f.cycles_analyzed as u64,
        )
        .replace("{need}", &HIGH_CONFIDENCE_MIN_CYCLES.to_string()),
        Confidence::Low if f.method == ForecastMethod::StatedCycle => t(locale, "forecast.why.stated"),
        Confidence::Low => t(locale, "forecast.why.cold"),
    }
}

/// `N days late` / `1 day late` (localized).
pub(crate) fn late_text(locale: &str, days_late: u32) -> String {
    t_plural_count(
        locale,
        "forecast.late_one",
        "forecast.late_one_n",
        "forecast.late_few",
        "forecast.late",
        days_late as u64,
    )
}

/// Next-period date or range, with `N days late` appended when the expected
/// date has passed. The expected date itself is never moved.
pub(crate) fn next_period_display(locale: &str, f: &Forecast, today: NaiveDate) -> String {
    if f.stale {
        return String::new();
    }
    let base = match f.next_period_range {
        Some((start, end)) => format_range(locale, start, end, today),
        None => format_date(locale, f.next_period, today),
    };
    if f.days_late > 0 {
        format!("{base} · {}", late_text(locale, f.days_late))
    } else {
        base
    }
}

/// The entries that the estimates rest on. In "Not getting pregnant" ovulation
/// tests are left out: a test must never take a fertile day away there.
pub(crate) fn estimate_from<'a>(logs: &'a [DayLog], aim: &Aim) -> Cow<'a, [DayLog]> {
    let test = Symptom::OvulationPositive;
    if aim.purpose != Purpose::Prevent || !logs.iter().any(|l| l.has(test)) {
        return Cow::Borrowed(logs);
    }
    let mut logs = logs.to_vec();
    for log in &mut logs {
        log.symptoms.retain(|s| *s != test);
    }
    Cow::Owned(logs)
}

/// The forecast as far as it fits the purpose: without fertile days and
/// ovulation if they say nothing, and none at all while no cycle runs.
pub(crate) fn forecast_for(
    logs: &[DayLog],
    typical: &Typical,
    today: NaiveDate,
    aim: &Aim,
) -> Option<Forecast> {
    let forecast = predict_forecast(&estimate_from(logs, aim), typical, today).filter(|_| !aim.paused())?;
    Some(if aim.shows_fertile() { forecast } else { forecast.without_fertile() })
}

/// The days after the running cycle, in the same way.
pub(crate) fn outlook_for(
    forecast: Option<&Forecast>,
    today: NaiveDate,
    aim: &Aim,
) -> Vec<ForecastSpan> {
    let mut spans = forecast.map(|f| f.outlook(today)).unwrap_or_default();
    spans.retain(|s| aim.shows_fertile() || s.kind == SpanKind::Period);
    spans
}

/// The ring on Today, in the same way.
pub(crate) fn ring_for(
    logs: &[DayLog],
    typical: &Typical,
    today: NaiveDate,
    aim: &Aim,
) -> CycleRingState {
    if aim.paused() {
        return CycleRingState::NoData;
    }
    let ring = cycle_ring_state(&estimate_from(logs, aim), typical, today);
    if aim.shows_fertile() { ring } else { ring.without_fertile() }
}

pub(crate) fn ovulation_display(locale: &str, f: &Forecast, today: NaiveDate) -> String {
    if f.stale {
        return String::new();
    }
    match f.ovulation {
        Some(d) => format_date(locale, d, today),
        None => "—".to_string(),
    }
}

pub(crate) fn fertile_display(locale: &str, f: &Forecast, today: NaiveDate) -> String {
    if f.stale {
        return String::new();
    }
    match (f.fertile_window_start, f.fertile_window_end) {
        (Some(start), Some(end)) => format_range(locale, start, end, today),
        _ => "—".to_string(),
    }
}

/// Explanation shown under a missing ovulation date. A late period hides
/// both estimates; an irregular cycle can instead have a still-running
/// fertile window whose ovulation estimate already passed — that case must
/// not claim the period is late.
pub(crate) fn ovulation_missing_note(locale: &str, f: &Forecast) -> Option<String> {
    if f.stale || f.ovulation.is_some() {
        return None;
    }
    if f.days_late > 0 {
        Some(t(locale, "forecast.ovulation_missing"))
    } else if f.fertile_window_start.is_some() || f.fertile_window_end.is_some() {
        Some(t(locale, "forecast.ovulation_missing_window"))
    } else {
        None
    }
}

pub(crate) fn fertile_missing_note(locale: &str, f: &Forecast) -> Option<String> {
    if f.stale || (f.fertile_window_start.is_some() && f.fertile_window_end.is_some()) {
        return None;
    }
    if f.days_late > 0 {
        Some(t(locale, "forecast.fertile_missing"))
    } else {
        None
    }
}

pub(crate) fn mean_cycle_display(locale: &str, f: &Forecast) -> String {
    format!(
        "{} {}",
        format_decimal(locale, f.mean_cycle_length_days, 1),
        day_unit(locale, f.mean_cycle_length_days)
    )
}

pub(crate) fn period_length_display(locale: &str, f: &Forecast) -> String {
    format!(
        "{} {}",
        f.period_length_days,
        day_unit(locale, f.period_length_days as f64)
    )
}

/// Rendered mean cycle length (`28.0 days` / `28,0 Tage`).
pub(crate) fn cycle_mean_txt(locale: &str, mean: f64) -> String {
    format!("{} {}", format_decimal(locale, mean, 1), day_unit(locale, mean))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn cycle_mean_uses_german_decimal_comma_and_day_singular() {
        assert_eq!(cycle_mean_txt("en", 28.5), "28.5 days");
        assert_eq!(cycle_mean_txt("de", 28.5), "28,5 Tage");
        assert_eq!(cycle_mean_txt("en", 1.0), "1.0 day");
        assert_eq!(cycle_mean_txt("de", 1.0), "1,0 Tag");
        assert_eq!(based_display("en", 1), "Based on 1 period");
        assert_eq!(based_display("en", 2), "Based on 2 periods");
        assert_eq!(based_display("de", 1), "Basierend auf 1 Periode");
        assert_eq!(based_display("de", 2), "Basierend auf 2 Perioden");
    }

    fn forecast_fixture() -> Forecast {
        Forecast {
            period_starts_analyzed: 3,
            cycles_analyzed: 2,
            mean_cycle_length_days: 30.0,
            period_length_days: 1,
            next_period: NaiveDate::from_ymd_opt(2025, 3, 2).unwrap(),
            next_period_end: NaiveDate::from_ymd_opt(2025, 3, 2).unwrap(),
            next_period_range: None,
            ovulation: None,
            fertile_window_start: None,
            fertile_window_end: None,
            days_late: 0,
            stale: false,
            confidence: Confidence::Medium,
            method: ForecastMethod::KnausOgino,
            irregular: None,
            ovulation_test: None,
            pregnancy_test_from: NaiveDate::from_ymd_opt(2025, 3, 2).unwrap(),
        }
    }

    #[test]
    fn an_ovulation_test_moves_nothing_while_preventing() {
        let day = |n| NaiveDate::from_ymd_opt(2025, 3, 1).unwrap() + chrono::Duration::days(n);
        let mut period = DayLog::new(day(0), chrono::NaiveDateTime::default());
        period.bleeding = true;
        let mut test = DayLog::new(day(18), chrono::NaiveDateTime::default());
        test.toggle(Symptom::OvulationPositive);
        let logs = [period, test];
        let ovulation = |purpose| {
            let aim = Aim { purpose, ..Aim::default() };
            let CycleRingState::Active(ring) = ring_for(&logs, &Typical::default(), day(18), &aim) else {
                panic!("active")
            };
            let next = forecast_for(&logs, &Typical::default(), day(18), &aim).unwrap().next_period;
            (ring.ovulation_day, next)
        };
        assert_eq!(ovulation(Purpose::Prevent), (Some(15), day(28)));
        assert_eq!(ovulation(Purpose::Conceive), (Some(20), day(33)));
        assert_eq!(ovulation(Purpose::Cycle), (Some(20), day(33)));
    }

    #[test]
    fn late_label_uses_singular_day() {
        assert_eq!(late_text("en", 1), "1 day late");
        assert_eq!(late_text("en", 3), "3 days late");
        assert_eq!(late_text("de", 1), "1 Tag überfällig");
        assert_eq!(late_text("de", 3), "3 Tage überfällig");
    }

    #[test]
    fn period_length_display_uses_singular_day() {
        let f = forecast_fixture();
        assert_eq!(period_length_display("en", &f), "1 day");
        assert_eq!(period_length_display("de", &f), "1 Tag");
        let mut two = f.clone();
        two.period_length_days = 2;
        assert_eq!(period_length_display("en", &two), "2 days");
        assert_eq!(period_length_display("de", &two), "2 Tage");
    }

    #[test]
    fn running_fertile_window_missing_ovulation_uses_non_late_note() {
        let mut f = forecast_fixture();
        f.cycles_analyzed = 2;
        f.days_late = 0;
        f.ovulation = None;
        f.fertile_window_start = Some(NaiveDate::from_ymd_opt(2025, 2, 12).unwrap());
        f.fertile_window_end = Some(NaiveDate::from_ymd_opt(2025, 3, 1).unwrap());
        let note = ovulation_missing_note("en", &f).unwrap();
        assert!(note.contains("still running"), "note was {note}");
        assert!(!note.to_lowercase().contains("late"), "note was {note}");
        assert_eq!(fertile_missing_note("en", &f), None);

        // A genuinely late period uses the late note instead.
        f.days_late = 3;
        f.fertile_window_start = None;
        f.fertile_window_end = None;
        assert!(ovulation_missing_note("en", &f).unwrap().contains("late"));
        assert!(fertile_missing_note("en", &f).unwrap().contains("late"));
    }

    #[test]
    fn confidence_reason_drops_prefix_and_uses_singular_cycle() {
        let mut f = forecast_fixture();
        f.cycles_analyzed = 1;
        f.confidence = Confidence::Medium;
        f.method = ForecastMethod::RegularMean;
        let en = confidence_reason("en", &f);
        assert!(!en.contains("Medium confidence:"), "prefix repeated: {en}");
        assert!(en.starts_with("1 regular cycle"), "singular missing: {en}");
        let de = confidence_reason("de", &f);
        assert!(!de.contains("Mittleres Vertrauen:"), "prefix repeated: {de}");
        assert!(de.contains("1 regelmäßiger Zyklus"), "singular missing: {de}");
        assert!(de.contains("Zuverlässigkeit"), "German wording: {de}");
        f.confidence = Confidence::High;
        f.cycles_analyzed = 6;
        assert!(!confidence_reason("en", &f).starts_with("High confidence"));
        assert!(!confidence_reason("de", &f).starts_with("Hohes Vertrauen"));
    }

    #[test]
    fn stale_forecast_has_no_display_dates() {
        let mut f = forecast_fixture();
        f.stale = true;
        let today = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();
        assert_eq!(next_period_display("en", &f, today), "");
        assert_eq!(ovulation_display("en", &f, today), "");
        assert_eq!(fertile_display("en", &f, today), "");
        assert_eq!(ovulation_missing_note("en", &f), None);
    }
}
