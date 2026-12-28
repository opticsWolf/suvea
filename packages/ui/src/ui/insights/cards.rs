use chrono::Datelike;
use dioxus::prelude::*;
use menstrual_core::model::Flow;
use menstrual_core::patterns::{FertileDays, Recent, SymptomForecast};
use menstrual_core::predictions::{
    BleedingProfile, CycleInsights, CyclePhase, CycleRingState, LengthJudgement, LengthTrend, SymptomPhaseCounts,
};
use menstrual_core::symptom::Symptom;

use super::range_txt;
use crate::i18n::{short_month_key, t, t_plural_count};
use crate::ui::art::{Art, Illustration};
use crate::ui::learn::{find_subject, localized, ArticleLink};
use crate::ui::symptoms::{symptom_art, symptom_name};
use crate::views::{cycle_mean_txt, late_text};

pub(super) fn glance(ins: &CycleInsights, locale: &str) -> Element {
    let length = |trend: &LengthTrend| {
        let days = i64::from(trend.points.last().expect("trend has data").days);
        range_txt(locale, days, days)
    };
    let current = match &ins.ring_state {
        CycleRingState::Active(cycle) if cycle.days_late > 0 => Some(late_text(locale, cycle.days_late)),
        CycleRingState::Active(cycle) => Some(
            t(locale, "insights.day_n").replace("{n}", &cycle.today_cycle_day.to_string()),
        ),
        _ => None,
    };
    let tiles = [
        ("insights.glance.last_cycle", ins.cycle_trend.as_ref().map(length)),
        ("insights.glance.last_period", ins.period_trend.as_ref().map(length)),
        ("insights.glance.this_cycle", current),
    ];
    if tiles.iter().all(|(_, value)| value.is_none()) {
        return VNode::empty();
    }
    rsx! {
        dl { class: "ins-glance", "data-testid": "ins-glance",
            for (key, value) in tiles.into_iter().filter_map(|(key, value)| Some((key, value?))) {
                div { key: "{key}", class: "card",
                    dt { class: "mu", "{t(locale, key)}" }
                    dd { "{value}" }
                }
            }
        }
    }
}

pub(super) fn lengths(
    ins: &CycleInsights,
    locale: &str,
    compare: bool,
    mut show_period: Signal<bool>,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let (cycle, period) = (ins.cycle_trend.as_ref(), ins.period_trend.as_ref());
    let is_period = period.is_some() && (cycle.is_none() || show_period());
    let Some(trend) = (if is_period { period } else { cycle }) else {
        return VNode::empty();
    };
    let kind = if is_period { "phase.period" } else { "insights.cycle" };
    let band = t(locale, "insights.trend.band")
        .replace("{from}", &trend.usual.0.to_string())
        .replace("{to}", &trend.usual.1.to_string());
    let note = compare
        .then(|| length_note(locale, trend.judgement, is_period, &band, on_open_story));
    rsx! {
        section { class: "card ins-added", "data-testid": "ins-lengths",
            h2 { class: "h", "{t(locale, \"insights.trend.title\")}" }
            div { class: "ins-length-switch", role: "radiogroup",
                aria_label: "{t(locale, \"insights.trend.switch\")}",
                for (key, value, available) in [("insights.cycle", false, cycle.is_some()),
                                               ("phase.period", true, period.is_some())] {
                    label { key: "{key}",
                        input {
                            r#type: "radio",
                            name: "insights-length-kind",
                            checked: is_period == value,
                            disabled: !available,
                            onchange: move |_| show_period.set(value),
                        }
                        span { "{t(locale, key)}" }
                    }
                }
            }
            {length_chart(locale, kind, trend, compare)}
            dl { class: "ins-length-summary",
                div {
                    dt { "{t(locale, \"insights.average\")}" }
                    dd { "{cycle_mean_txt(locale, trend.average)}" }
                }
                if let Some((from, to)) = trend.typical {
                    div { class: "ins-typical",
                        dt { "{t(locale, \"insights.trend.typical\")}" }
                        dd { "{range_txt(locale, from.into(), to.into())}" }
                    }
                }
            }
            {note}
        }
    }
}

/// A line through all points without overshooting.
fn smooth_path(points: &[(f64, f64)]) -> String {
    let mut path = format!("M{:.3} {:.3}", points[0].0, points[0].1);
    for pair in points.windows(2) {
        let [(prev_x, prev_y), (x, y)] = [pair[0], pair[1]];
        let mid = (prev_x + x) / 2.0;
        path.push_str(&format!(" C{mid:.3} {prev_y:.3} {mid:.3} {y:.3} {x:.3} {y:.3}"));
    }
    path
}

/// Half a place further on both sides: the points lie in the middle of theirs.
fn to_the_edges(points: &[(f64, f64)], places: usize) -> Vec<(f64, f64)> {
    let half = 50.0 / places as f64;
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut all = vec![(first.0 - half, first.1)];
    all.extend_from_slice(points);
    all.push((last.0 + half, last.1));
    all
}

fn length_chart(locale: &str, kind: &str, trend: &LengthTrend, compare: bool) -> Element {
    let (min, max) = trend.axis;
    // Pad both extremes so dots are fully inside the plotting area.
    let y = |days: f64| 92.0 - (days - f64::from(min)) / f64::from(max - min) * 84.0;
    let count = trend.points.len();
    let dots: Vec<_> = trend.points.iter().enumerate().map(|(index, point)| {
        ((index as f64 + 0.5) * 100.0 / count as f64, y(point.days.into()))
    }).collect();
    // The average as it moved along, and what was typical at each point.
    let averages: Vec<_> = dots.iter().zip(&trend.moving).map(|(dot, m)| (dot.0, y(m.average))).collect();
    let average = to_the_edges(&averages, count);
    // Half a day to either side at least, so that equal lengths are still a band.
    // The first lengths have no range of their own yet and get just that.
    let (upper, lower): (Vec<_>, Vec<_>) = dots.iter().zip(&trend.moving).map(|(dot, m)| {
        let (from, to) = m.typical.unwrap_or((m.average, m.average));
        let (from, to) = (from.min(m.average - 0.5), to.max(m.average + 0.5));
        ((dot.0, y(to.min(max.into()))), (dot.0, y(from.max(min.into()))))
    }).unzip();
    let typical = trend.typical.is_some().then(|| {
        let mut lower = to_the_edges(&lower, count);
        lower.reverse();
        format!("{} L{} Z", smooth_path(&to_the_edges(&upper, count)), &smooth_path(&lower)[1..])
    });
    let usual = format!("top:{:.3}%;height:{:.3}%", y(trend.usual.1.into()),
        y(trend.usual.0.into()) - y(trend.usual.1.into()));
    let days = trend.points.iter().map(|point| point.days.to_string()).collect::<Vec<_>>().join(", ");
    let aria = t(locale, "insights.trend.chart_aria")
        .replace("{kind}", &t(locale, kind))
        .replace("{days}", &days);
    rsx! {
        figure { class: "ins-trend",
            div { class: "ins-trend-plot", role: "img", aria_label: "{aria}",
                if compare {
                    div { class: "ins-band", style: "{usual}" }
                }
                svg { view_box: "0 0 100 100", preserve_aspect_ratio: "none", "aria-hidden": "true",
                    if let Some(typical) = typical {
                        path { class: "ins-band-own", d: "{typical}" }
                    }
                    path { class: "ins-mean", d: "{smooth_path(&average)}",
                        "vector-effect": "non-scaling-stroke" }
                    if count >= 3 {
                        path { class: "ins-curve", d: "{smooth_path(&dots)}",
                            "vector-effect": "non-scaling-stroke" }
                    }
                }
                svg { "aria-hidden": "true",
                    for (index, (x, y)) in dots.iter().enumerate() {
                        circle { key: "{index}", cx: "{x:.3}%", cy: "{y:.3}%", r: "5" }
                    }
                }
            }
            ol { class: "ins-trend-labels", role: "list",
                for point in &trend.points {
                    li { key: "{point.start}",
                        b { "{point.days}" }
                        time { datetime: "{point.start}", "{t(locale, short_month_key(point.start.month()))}" }
                    }
                }
            }
        }
    }
}

fn length_note(
    locale: &str,
    judgement: LengthJudgement,
    is_period: bool,
    band: &str,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let varies = |days| t_plural_count(
        locale,
        "insights.trend.varies_one_n",
        "insights.trend.varies_one_n",
        "insights.trend.varies_few",
        "insights.trend.varies",
        u64::from(days),
    );
    let (headline, spread, explanation) = match judgement {
        LengthJudgement::TooFew => {
            let key = if is_period {
                "insights.trend.too_early_period"
            } else {
                "insights.trend.too_early_cycle"
            };
            return rsx! {
                p { class: "mu sm", "{t(locale, key)} {band}" }
            };
        }
        LengthJudgement::Usual => (t(locale, "insights.trend.usual"), None, None),
        LengthJudgement::Varies(days) =>
            (varies(days), None, Some("insights.trend.varies_more")),
        LengthJudgement::Outside { shorter, longer, cycle_spread } => {
            let key = match (is_period, shorter, longer) {
                (true, true, true) => "insights.trend.period_both",
                (true, true, false) => "insights.trend.period_shorter",
                (true, false, _) => "insights.trend.period_longer",
                (false, true, true) => "insights.trend.cycle_both",
                (false, true, false) => "insights.trend.cycle_shorter",
                (false, false, _) => "insights.trend.cycle_longer",
            };
            (t(locale, key), cycle_spread.map(varies), Some("insights.trend.outside_more"))
        }
    };
    let (id, label) = if judgement == LengthJudgement::Usual {
        ("a03-normal-cycle", "insights.trend.link_usual")
    } else {
        ("c03-irregular-cycles", "insights.trend.link_varies")
    };
    rsx! {
        div { class: "ins-note ins-dot", "data-usual": (judgement == LengthJudgement::Usual).to_string(),
            p {
                strong { "{headline}" }
                if let Some(spread) = spread { " {spread}" }
                span { class: "mu",
                    " {band} "
                    if let Some(key) = explanation { "{t(locale, key)} " }
                }
                button { class: "ins-article", r#type: "button",
                    onclick: move |_| on_open_story.call(ArticleLink { id: id.into(), chapter: None }),
                    "{t(locale, label)}"
                }
            }
        }
    }
}

pub(super) fn bleeding(profile: Option<&BleedingProfile>, locale: &str) -> Element {
    let Some(profile) = profile else { return VNode::empty() };
    let based = t(locale, "insights.flow.based").replace("{n}", &profile.periods.to_string());
    let strongest = profile.strongest_day
        .map(|day| t(locale, "insights.flow.strongest").replace("{day}", &day.to_string()));
    rsx! {
        section { class: "card ins-added", "data-testid": "ins-bleeding", style: "container-type:inline-size;",
            h2 { class: "h", "{t(locale, \"insights.flow.title\")}" }
            ol { class: "ins-flow-days", role: "list", "data-days": "{profile.days.len()}",
                for day in &profile.days {
                    {
                        let (key, size, art) = match day.flow {
                            None => ("insights.flow.unknown", 0, None),
                            Some(Flow::None) => ("flow.none", 16, Some(Art::FlowNone)),
                            Some(Flow::Spotting) => ("flow.spotting", 26, Some(Art::SymBleedingSpotting)),
                            Some(Flow::Light) => ("flow.light", 21, Some(Art::FlowDrop)),
                            Some(Flow::Moderate) => ("flow.moderate", 26, Some(Art::FlowDrop)),
                            Some(Flow::Heavy) => ("flow.heavy", 31, Some(Art::FlowDrop)),
                            Some(Flow::VeryHeavy) => ("flow.very_heavy", 36, Some(Art::FlowDrop)),
                        };
                        let flow = t(locale, key);
                        let day_label = day.day.to_string();
                        let mut aria = t(locale, "insights.flow.day_aria")
                            .replace("{day}", &day_label).replace("{flow}", &flow);
                        if day.less_common {
                            aria.push_str(". ");
                            aria.push_str(&t(locale, "insights.flow.less_common"));
                        }
                        rsx! {
                            li { key: "{day.day}", "data-less-common": day.less_common.to_string(),
                                span { class: "ins-drop", aria_hidden: "true", style: "--drop-size:{size}px",
                                    if let Some(art) = art {
                                        Illustration { art, class: "ins-flow-art" }
                                    } else { "–" }
                                }
                                span { class: "ins-sr-only", "{aria}" }
                                b { aria_hidden: "true", "{day_label}" }
                                span { class: "sm", aria_hidden: "true", "{flow}" }
                            }
                        }
                    }
                }
            }
            div { class: "ins-note",
                p {
                    if let Some(strongest) = strongest {
                        strong { "{strongest} " }
                    }
                    "{based}"
                    if profile.days.iter().any(|day| day.less_common) {
                        " {t(locale, \"insights.flow.paler\")}"
                    }
                }
            }
        }
    }
}

pub(super) fn phases(rows: &[SymptomPhaseCounts], locale: &str) -> Element {
    if rows.is_empty() {
        return VNode::empty();
    }
    let headings = PHASE_NAMES.map(|key| t(locale, key));
    let max = rows.iter().flat_map(|row| row.counts).max().unwrap_or(0);
    rsx! {
        section { class: "card ins-added ins-phase-card", "data-testid": "ins-phases",
            h2 { class: "h", id: "ins-phases-title", "{t(locale, \"insights.phases.title\")}" }
            table { class: "ins-phase-table", role: "table",
                aria_labelledby: "ins-phases-title", aria_describedby: "ins-phases-note",
                thead { role: "rowgroup",
                    tr { role: "row",
                        td {}
                        for label in &headings {
                            th { key: "{label}", role: "columnheader", scope: "col", "{label}" }
                        }
                    }
                }
                tbody { role: "rowgroup",
                    for row in rows {
                        tr { key: "{row.symptom:?}", role: "row",
                            {row_name(row.symptom, locale)}
                            for (phase, count) in row.counts.iter().enumerate() {
                                {cell(phase, &headings[phase], *count, tint(*count, max), PHASE_COLOURS[phase])}
                            }
                        }
                    }
                }
            }
            p { class: "mu", id: "ins-phases-note", "{t(locale, \"insights.phases.note\")}" }
        }
    }
}

/// Colours of the four phases, in the order they are counted.
const PHASE_COLOURS: [&str; 4] = ["--p", "--f", "--o", "--l"];
const PHASE_NAMES: [&str; 4] =
    ["phase.period", "insights.phases.before", "insights.phases.fertile", "insights.phases.after"];

/// Background strength of a number in a table, in percent.
fn tint(count: usize, most: usize) -> f64 {
    12.0 + count as f64 / most.max(1) as f64 * 33.0
}

/// Something in the entries that is worth telling a doctor, with an article.
pub(super) fn notice(
    locale: &str,
    id: &'static str,
    urgent: Option<&str>,
    article: &'static str,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let text = |part: &str| t(locale, &format!("note.{id}.{part}"));
    let link = find_subject(article).map(|subject| localized(subject, locale).title.clone());
    rsx! {
        section { class: "card ins-added", "data-testid": "ins-notice-{id}",
            h2 { class: "h", {text("title")} }
            p { {text("body")} }
            if let Some(part) = urgent {
                p { strong { {text(part)} } }
            }
            if let Some(link) = link {
                button { class: "ins-article", r#type: "button",
                    onclick: move |_| on_open_story.call(ArticleLink { id: article.into(), chapter: None }),
                    "{link}"
                }
            }
        }
    }
}

/// What often begins within the next days.
pub(super) fn forecast(rows: &[SymptomForecast], ring: &CycleRingState, locale: &str) -> Element {
    if rows.is_empty() {
        return VNode::empty();
    }
    let colour = |day: u32| {
        let CycleRingState::Active(cycle) = ring else { return "--ac".to_string() };
        match cycle.arcs.iter().find(|arc| (arc.from_day..=arc.to_day).contains(&day)) {
            Some(arc) if arc.phase != CyclePhase::Unestimated => format!("--{}", arc.phase.token_key()),
            _ => "--ac".to_string(),
        }
    };
    let when = |row: &SymptomForecast| {
        let key = match row.in_days {
            0 => "insights.sym_forecast.soon",
            1 => "insights.sym_forecast.in_days_one",
            _ => "insights.sym_forecast.in_days",
        };
        t(locale, key)
            .replace("{symptom}", &symptom_name(locale, row.symptom))
            .replace("{n}", &row.in_days.to_string())
    };
    let basis = |row: &SymptomForecast| {
        let key = if row.from_day == row.to_day {
            "insights.sym_forecast.basis_same_day"
        } else {
            "insights.sym_forecast.basis"
        };
        t(locale, key)
            .replace("{day}", &row.from_day.to_string())
            .replace("{from}", &row.from_day.to_string())
            .replace("{to}", &row.to_day.to_string())
            .replace("{n}", &row.cycles.to_string())
    };
    rsx! {
        section { class: "card ins-added", "data-testid": "ins-forecast",
            h2 { class: "h", "{t(locale, \"insights.sym_forecast.title\")}" }
            ul { class: "ins-rows", role: "list",
                for row in rows {
                    li { key: "{row.symptom.id()}",
                        span { class: "ins-row-icon", style: "--row:var({colour(row.from_day)});",
                            Illustration { art: symptom_art(row.symptom), class: "ins-row-art" }
                        }
                        span { b { "{when(row)}" } span { class: "mu", "{basis(row)}" } }
                    }
                }
            }
            p { class: "mu", "{t(locale, \"insights.sym_forecast.note\")}" }
        }
    }
}

/// A row with small bars; `text` says the same.
fn bar_row(symptom: Symptom, name: String, text: String, bars: Vec<(f64, &'static str, bool)>) -> Element {
    rsx! {
        li { key: "{symptom.id()}",
            Illustration { art: symptom_art(symptom), class: "ins-row-plain" }
            span { b { "{name}" } span { class: "mu", "{text}" } }
            span { class: "ins-bars", aria_hidden: "true",
                for (index, (share, colour, strong)) in bars.into_iter().enumerate() {
                    i {
                        key: "{index}",
                        style: "height:{share * 100.0:.0}%;background:var({colour});",
                        "data-strong": strong,
                        "data-none": share == 0.0,
                    }
                }
            }
        }
    }
}

/// In which phase feelings and low energy are logged most often.
pub(super) fn feelings(rows: &[SymptomPhaseCounts], locale: &str) -> Element {
    if rows.is_empty() {
        return VNode::empty();
    }
    let most = rows.iter().flat_map(|row| row.counts).max().unwrap_or(0).max(1) as f64;
    rsx! {
        section { class: "card ins-added", "data-testid": "ins-feelings",
            h2 { class: "h", "{t(locale, \"insights.feelings.title\")}" }
            ul { class: "ins-rows ins-rows-bars", role: "list",
                for row in rows {
                    if let Some(phase) = row.most_often() {
                        {bar_row(
                            row.symptom,
                            symptom_name(locale, row.symptom),
                            t(locale, "insights.feelings.most_often").replace("{phase}", &t(locale, PHASE_NAMES[phase])),
                            (0..4).map(|i| (row.counts[i] as f64 / most, PHASE_COLOURS[i], i == phase)).collect(),
                        )}
                    }
                }
            }
            p { class: "mu", "{t(locale, \"insights.feelings.note\")}" }
        }
    }
}

/// Getting pregnant: the time from a positive ovulation test to the next period,
/// and on how many of the fertile days something was logged.
pub(super) fn after_test(days: &[u32], timing: Option<FertileDays>, locale: &str) -> Element {
    let average = (!days.is_empty()).then(|| days.iter().sum::<u32>() as f64 / days.len() as f64).map(|x| x.round() as u32);
    let (from, to) = (days.iter().min().copied().unwrap_or(0), days.iter().max().copied().unwrap_or(0));
    let fill = |key: &str, n: usize| {
        t(locale, key)
            .replace("{n}", &n.to_string())
            .replace("{from}", &from.to_string())
            .replace("{to}", &to.to_string())
    };
    rsx! {
        if let Some(average) = average {
            section { class: "card ins-added", "data-testid": "ins-luteal",
                h2 { class: "h", "{t(locale, \"insights.luteal.title\")}" }
                p { class: "mu", "{t(locale, \"insights.luteal.sub\")}" }
                if days.len() == 1 {
                    div { class: "ins-big", {fill("insights.luteal.single", average as usize)} }
                } else {
                    div { class: "ins-big",
                        {fill(if average == 1 { "insights.luteal.value_one" } else { "insights.luteal.value" }, average as usize)}
                    }
                    if from != to {
                        p { class: "mu", {fill("insights.luteal.range", days.len())} }
                    }
                }
                p { class: "mu", "{t(locale, \"insights.luteal.note\")}" }
            }
        }
        if let Some(text) = timing.and_then(|timing| timing_text(timing, locale)) {
            section { class: "card ins-added", "data-testid": "ins-timing", p { b { "{text}" } } }
        }
    }
}

/// `None` while the fertile days still go on and nothing was logged yet.
pub(super) fn timing_text(timing: FertileDays, locale: &str) -> Option<String> {
    let (what, n) = match (timing.sex, timing.insemination) {
        (0, 0) => return timing.over.then(|| t(locale, "insights.conceive_timing.none")),
        (n, 0) => ("sex", n),
        (0, n) => ("insemination", n),
        _ => ("both", timing.either),
    };
    let one = if n == 1 { "_one" } else { "" };
    Some(t(locale, &format!("insights.conceive_timing.{what}{one}")).replace("{n}", &n.to_string()))
}

/// The bars always stand for four weeks.
const WEEKS: usize = 4;

/// What was logged most often in the last weeks of a pregnancy.
pub(super) fn recent(title: &str, id: &str, rows: &[Recent], days: u32, locale: &str) -> Element {
    if rows.is_empty() {
        return VNode::empty();
    }
    let most = rows.iter().flat_map(|row| &row.weeks).max().map_or(1, |n| (*n).max(1)) as f64;
    let count = |n: u32| {
        let key = if days == 1 { "insights.pregnant.recent_count_one_total" } else { "insights.pregnant.recent_count" };
        t(locale, key).replace("{n}", &n.to_string()).replace("{total}", &days.to_string())
    };
    rsx! {
        section { class: "card ins-added", "data-testid": "{id}",
            h2 { class: "h", "{t(locale, title)}" }
            ul { class: "ins-rows ins-rows-bars", role: "list",
                for row in rows {
                    {bar_row(
                        row.symptom,
                        symptom_name(locale, row.symptom),
                        count(row.days()),
                        std::iter::repeat(&0)
                            .take(WEEKS.saturating_sub(row.weeks.len()))
                            .chain(&row.weeks)
                            .enumerate()
                            .map(|(i, n)| (*n as f64 / most, "--ac", i == WEEKS - 1))
                            .collect(),
                    )}
                }
            }
            p { class: "mu", "{t(locale, \"insights.pregnant.recent_note\")}" }
        }
    }
}

pub(super) fn trimesters(rows: &[(Symptom, [usize; 3])], locale: &str) -> Element {
    if rows.is_empty() {
        return VNode::empty();
    }
    let most = rows.iter().flat_map(|(_, counts)| *counts).max().unwrap_or(0);
    let names: [(String, String); 3] = [1, 2, 3].map(|n| {
        (t(locale, &format!("insights.pregnant.tri_{n}")), t(locale, &format!("insights.pregnant.tri_{n}_aria")))
    });
    rsx! {
        section { class: "card ins-added ins-phase-card", "data-testid": "ins-trimesters",
            h2 { class: "h", id: "ins-trimesters-title", "{t(locale, \"insights.pregnant.trimester_title\")}" }
            table { class: "ins-phase-table ins-three", role: "table",
                aria_labelledby: "ins-trimesters-title", aria_describedby: "ins-trimesters-note",
                thead { role: "rowgroup",
                    tr { role: "row",
                        td {}
                        for (short, long) in &names {
                            th { key: "{long}", role: "columnheader", scope: "col", aria_label: "{long}", "{short}" }
                        }
                    }
                }
                tbody { role: "rowgroup",
                    for (symptom, counts) in rows {
                        tr { key: "{symptom.id()}", role: "row",
                            {row_name(*symptom, locale)}
                            for (index, count) in counts.iter().enumerate() {
                                {cell(index, &names[index].0, *count, tint(*count, most), "--ac")}
                            }
                        }
                    }
                }
            }
            p { class: "mu", id: "ins-trimesters-note", "{t(locale, \"insights.pregnant.trimester_note\")}" }
        }
    }
}

fn row_name(symptom: Symptom, locale: &str) -> Element {
    rsx! {
        th { role: "rowheader", scope: "row",
            span { class: "ins-phase-name",
                Illustration { art: symptom_art(symptom), class: "sym-art" }
                span { "{symptom_name(locale, symptom)}" }
            }
        }
    }
}

fn cell(index: usize, label: &str, count: usize, tint: f64, colour: &str) -> Element {
    rsx! {
        td { key: "{index}", role: "cell",
            span { class: "ins-phase-label", aria_hidden: "true", "{label}" }
            if count == 0 {
                b { class: "none", span { class: "ins-sr-only", "0" } }
            } else {
                b { style: "--phase-tint:{tint:.1}%;--phase:var({colour});", "{count}" }
            }
        }
    }
}
