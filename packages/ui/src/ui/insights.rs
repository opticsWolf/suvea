//! Insights screen for logged cycles, bleeding, symptoms and mood.

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::DayLog;
use menstrual_core::patterns::{
    fertile_days, heavy_with_clots, may_be_side_effects, pregnancy_insights, short_after_test,
    symptom_forecast, test_to_period, PregnancyInsights,
};
use menstrual_core::predictions::{
    cycle_insights, CycleArc, CycleBar, CyclePhase, MoodDayPoint, Typical,
};
use menstrual_core::purpose::{Aim, Method, Purpose};
use menstrual_core::symptom::Symptom;

use crate::i18n::{day_unit, t, t_plural_count};
use crate::ui::art::{Art, Illustration};
use crate::ui::learn::ArticleLink;
use crate::ui::report::ReportCard;
use crate::ui::shell::PageHeader;
use crate::ui::symptoms::{symptom_art, symptom_name};
use crate::ui::today::short_day_month;

mod cards;

/// Days in the colour of the period on which nothing was logged: still
/// expected, or overdue.
fn only_expected(arc: &CycleArc) -> bool {
    arc.phase == CyclePhase::Late || (arc.phase == CyclePhase::Period && arc.estimated)
}

/// Diameters in px of the symptom circles.
const CIRCLE: (f64, f64) = (74.0, 104.0);

/// Diameter of the circle for `count` entries, where `most` and `least` are the
/// largest and smallest number shown.
///
/// The size follows the ratio to the most frequent symptom on a logarithmic
/// scale: half as often looks equally smaller at 4 and at 40 entries. The whole
/// range is only used once the numbers differ threefold, so small differences
/// stay small. One is added to each number because 1 and 2 entries say little.
fn circle_px(count: usize, most: usize, least: usize) -> f64 {
    let ratio = |n: usize| (most as f64 + 1.0) / (n as f64 + 1.0);
    let spread = ratio(least).max(3.0);
    let (small, large) = CIRCLE;
    (large - (large - small) * ratio(count).ln() / spread.ln()).round()
}

/// `27–29 days`, or `28 days` when all are the same.
fn range_txt(locale: &str, shortest: i64, longest: i64) -> String {
    let unit = day_unit(locale, longest as f64);
    if shortest == longest {
        format!("{longest} {unit}")
    } else {
        format!("{shortest}–{longest} {unit}")
    }
}

/// Honest subtitle stating how many completed cycles insights are based on.
pub(crate) fn insights_subtitle(locale: &str, full_cycles: usize) -> String {
    match full_cycles {
        0 => t(locale, "insights.sub.zero"),
        1 => t(locale, "insights.sub.one"),
        2..=5 => t(locale, "insights.sub.early").replace("{n}", &full_cycles.to_string()),
        n => t(locale, "insights.sub.based").replace("{n}", &n.to_string()),
    }
}

/// Accessible text alternative describing one cycle bar (explicitly naming
/// observed bleeding vs estimated phases).
pub(crate) fn cycle_bar_aria(locale: &str, bar: &CycleBar) -> String {
    let start = short_day_month(locale, bar.start);
    let head = if bar.is_current {
        t(locale, "insights.bar.current_aria")
            .replace("{date}", &start)
            .replace("{day}", &bar.length_days.to_string())
    } else {
        t_plural_count(
            locale,
            "insights.bar.past_aria_one_n",
            "insights.bar.past_aria_one_n",
            "insights.bar.past_aria_few",
            "insights.bar.past_aria",
            bar.length_days as u64,
        )
        .replace("{date}", &start)
    };
    let parts: Vec<String> = bar
        .arcs
        .iter()
        .map(|a| {
            let pname = match a.phase {
                CyclePhase::Period => t(locale, "phase.period"),
                CyclePhase::Follicular => t(locale, "phase.follicular"),
                CyclePhase::Fertile => t(locale, "phase.fertile"),
                CyclePhase::Luteal => t(locale, "phase.luteal"),
                CyclePhase::Late => t(locale, "phase.late"),
                CyclePhase::Unestimated => t(locale, "phase.unestimated"),
            };
            let label = if a.is_estimate() {
                t(locale, "phase.estimate_fmt").replace("{phase}", &pname)
            } else {
                pname
            };
            format!("{} {}-{}", label, a.from_day, a.to_day)
        })
        .collect();
    format!("{head}: {}", parts.join(", "))
}

/// Build smooth cubic SVG path `(line_path, fill_path, dots)` from real logged
/// mood points `(day, score)` across `1..=strip_days`.
pub(crate) fn mood_wave_geometry(
    points: &[(u32, f64)],
    strip_days: u32,
) -> (String, String, Vec<(f64, f64)>) {
    if points.is_empty() {
        return (String::new(), String::new(), Vec::new());
    }
    let denom = (strip_days.saturating_sub(1).max(1)) as f64;
    let coords: Vec<(f64, f64)> = points
        .iter()
        .map(|&(day, score)| {
            let x = 8.0 + (day.saturating_sub(1) as f64 / denom) * 284.0;
            // score 5.0 (good) -> y=16, score 1.0 (sad) -> y=94
            let y = 94.0 - ((score - 1.0) / 4.0).clamp(0.0, 1.0) * 78.0;
            ((x * 10.0).round() / 10.0, (y * 10.0).round() / 10.0)
        })
        .collect();

    let mut d = format!("M{:.1} {:.1}", coords[0].0, coords[0].1);
    for w in coords.windows(2) {
        let (x0, y0) = w[0];
        let (x1, y1) = w[1];
        let mx = (x0 + x1) / 2.0;
        d.push_str(&format!(
            " C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
            mx, y0, mx, y1, x1, y1
        ));
    }
    let fill = format!(
        "{d} L{:.1} 108 L{:.1} 108 Z",
        coords.last().unwrap().0,
        coords[0].0
    );
    (d, fill, coords)
}

/// Concise text alternative for the mood curve summarizing lowest and highest
/// logged cycle days.
pub(crate) fn mood_wave_summary(locale: &str, points: &[MoodDayPoint], entries: usize) -> String {
    if points.len() < 3 {
        return t(locale, "insights.mood.too_few");
    }
    let low = points
        .iter()
        .min_by(|a, b| a.mean_score.total_cmp(&b.mean_score))
        .unwrap();
    let high = points
        .iter()
        .max_by(|a, b| a.mean_score.total_cmp(&b.mean_score))
        .unwrap();
    t(locale, "insights.mood.summary")
        .replace("{low}", &low.cycle_day.to_string())
        .replace("{high}", &high.cycle_day.to_string())
        .replace("{n}", &entries.to_string())
}

/// The mood curve, or in `text` what it still needs.
fn mood_card(
    title: String,
    curve: Option<(String, String, Vec<(f64, f64)>)>,
    text: String,
    ends: [String; 2],
) -> Element {
    rsx! {
        div { class: "card", "data-testid": "ins-mood",
            div { class: "h", "{title}" }
            if let Some((line, fill, dots)) = curve {
                div { class: "wave-stage",
                    div { class: "wave-moods", aria_hidden: "true",
                        Illustration { art: Art::MoodGood, class: "mood-art" }
                        Illustration { art: Art::MoodSad, class: "mood-art" }
                    }
                    div { class: "wave-box", role: "img", "aria-label": "{text}",
                        svg {
                            class: "wave",
                            view_box: "0 0 300 110",
                            preserve_aspect_ratio: "none",
                            "aria-hidden": "true",
                            path { d: "{fill}", fill: "var(--ac)", opacity: "0.14" }
                            path { class: "ln", d: "{line}", "vector-effect": "non-scaling-stroke" }
                        }
                        svg { class: "wave-dots", "aria-hidden": "true",
                            for (i, (cx, cy)) in dots.iter().enumerate() {
                                circle {
                                    key: "{i}",
                                    cx: "{cx / 300.0 * 100.0:.3}%",
                                    cy: "{cy / 110.0 * 100.0:.3}%",
                                    r: "3.5",
                                    fill: "var(--solid)",
                                    stroke: "var(--ac)",
                                    stroke_width: "2.2",
                                }
                            }
                        }
                    }
                    div { class: "ins-axis mu sm",
                        span { "{ends[0]}" }
                        span { "{ends[1]}" }
                    }
                }
                p { class: "mu sm", style: "margin:6px 0 0;", "{text}" }
            } else {
                p { class: "mu", style: "margin:8px 0 0;", "{text}" }
            }
        }
    }
}

/// What was logged since the pregnancy began.
fn pregnancy_cards(ins: &PregnancyInsights, locale: &str, two_columns: bool) -> Element {
    if ins.is_empty() {
        return rsx! {
            div { class: "card", "data-testid": "ins-pregnancy-empty",
                p { class: "mu", style: "margin:0;", "{t(locale, \"insights.pregnant.empty\")}" }
            }
        };
    }
    let recent = cards::recent("insights.pregnant.recent_title", "ins-recent", &ins.recent, ins.days, locale);
    let trimesters = cards::trimesters(&ins.trimesters, locale);
    let feelings = cards::recent("insights.feelings.title", "ins-recent-feelings", &ins.feelings, ins.days, locale);
    let (first, last) = (ins.mood.first().map_or(0, |m| m.0), ins.mood.last().map_or(0, |m| m.0));
    let points: Vec<(u32, f64)> = ins
        .mood
        .iter()
        .map(|(week, mean_score)| (week - first + 1, *mean_score))
        .collect();
    let week = |n: u32| t(locale, "insights.pregnant.week_n").replace("{n}", &n.to_string());
    let text = if ins.enough_mood() {
        let by_score = |a: &&(u32, f64), b: &&(u32, f64)| a.1.total_cmp(&b.1);
        let low = ins.mood.iter().min_by(by_score).map_or(0, |m| m.0);
        let high = ins.mood.iter().max_by(by_score).map_or(0, |m| m.0);
        t(locale, "insights.pregnant.mood_summary")
            .replace("{low}", &low.to_string())
            .replace("{high}", &high.to_string())
            .replace("{n}", &ins.mood_entries.to_string())
    } else {
        t(locale, "insights.pregnant.mood_too_few")
    };
    let mood = mood_card(
        t(locale, "insights.pregnant.mood_title"),
        ins.enough_mood().then(|| mood_wave_geometry(&points, last - first + 1)),
        text,
        [week(first), week(last)],
    );
    rsx! {
        if two_columns {
            div { class: "ins-grid",
                div { {recent} {trimesters} }
                div { {feelings} {mood} }
            }
        } else {
            {recent}
            {trimesters}
            {feelings}
            {mood}
        }
    }
}

/// Insights screen component.
#[component]
pub fn InsightsScreen(
    logs: Vec<DayLog>,
    typical: Typical,
    aim: Aim,
    today: NaiveDate,
    locale: String,
    on_settings: Callback<()>,
    on_open_story: Callback<ArticleLink>,
    on_report: Callback<()>,
) -> Element {
    let show_fertile = aim.shows_fertile();
    let compare_lengths = aim.compares_lengths();
    // A pregnancy has cards of its own, the cycles before it stay as they were.
    let pregnancy = aim.pregnant().map(|pregnancy| {
        (pregnancy.paused_from(), pregnancy_insights(&logs, pregnancy, today))
    });
    let logs: Vec<DayLog> = match &pregnancy {
        Some((from, _)) => logs.into_iter().filter(|l| l.date < *from).collect(),
        None => logs,
    };
    let ins = cycle_insights(&crate::views::estimate_from(&logs, &aim), &typical, today);
    let ins = if aim.paused() { ins.without_current() } else { ins };
    let ins = if show_fertile { ins } else { ins.without_fertile() };
    let subtitle = match (aim.paused(), ins.full_cycles) {
        (true, _) if pregnancy.is_some() => String::new(),
        (true, 0) => String::new(),
        (true, _) => t(&locale, "insights.sub.pregnant"),
        (false, n) => insights_subtitle(&locale, n),
    };
    let mut two_columns = use_signal(|| false);
    let show_period = use_signal(|| false);
    let mut selected_sym_idx = use_signal(|| 0usize);

    let active_idx = if ins.symptoms.is_empty() {
        0
    } else {
        selected_sym_idx().min(ins.symptoms.len() - 1)
    };
    let max_bar_len = ins
        .bars
        .iter()
        .map(|b| b.length_days)
        .max()
        .unwrap_or(28)
        .max(1);
    // The core returns the most frequent symptoms, the first being the top one.
    let most = ins.symptoms.first().map_or(0, |s| s.total_count);
    let least = ins.symptoms.last().map_or(0, |s| s.total_count);
    let not_shown = |s: &Symptom| ins.symptoms.iter().all(|p| p.symptom != *s);
    let more = logs.iter().any(|l| l.date <= today && l.counted().iter().any(not_shown));
    let tap_hint = if more {
        "insights.symptoms.top"
    } else {
        "insights.symptoms.tap"
    };

    let show_mood_wave = ins.enough_for_patterns() && ins.mood_points.len() >= 3;
    let too_early_sym_msg = t(&locale, "insights.symptoms.too_early")
        .replace("{n}", &ins.full_cycles.to_string());
    let day_n_label = t(&locale, "insights.day_n")
        .replace("{n}", &ins.strip_days.to_string());

    let cycles = rsx! {
        div { class: "card ins-cycles-card", "data-testid": "ins-cycles",
                div { class: "h", "{t(&locale, \"insights.your_cycles\")}" }
                if ins.bars.is_empty() {
                    p { class: "mu", style: "margin:8px 0 0;",
                        {t(&locale, if aim.paused() { "pregnant.paused" } else { "forecast.empty" })}
                    }
                } else {
                    for (bi, bar) in ins.bars.iter().enumerate() {
                        {
                            let start_str = short_day_month(&locale, bar.start);
                            let label = if bar.is_current {
                                t(&locale, "insights.bar.current_label")
                                    .replace("{date}", &start_str)
                                    .replace("{day}", &bar.length_days.to_string())
                            } else {
                                format!(
                                    "{start_str}, {} {}",
                                    bar.length_days,
                                    day_unit(&locale, bar.length_days as f64)
                                )
                            };
                            let width_pct = ((bar.length_days as f64 / max_bar_len as f64) * 100.0)
                                .clamp(14.0, 100.0);
                            let aria = cycle_bar_aria(&locale, bar);
                            rsx! {
                                div { key: "{bi}-{bar.start}", class: "cy", "data-testid": "ins-cycle-bar-{bi}",
                                    span { class: "mu sm", "{label}" }
                                    div {
                                        class: "cy-bar",
                                        role: "img",
                                        aria_label: "{aria}",
                                        style: "width:{width_pct:.1}%;",
                                        for (ai, arc) in bar.arcs.iter().enumerate() {
                                            {
                                                let span_days = (arc.to_day.saturating_sub(arc.from_day) + 1).max(1);
                                                let tok = arc.phase.token_key();
                                                let col = format!("var(--{tok})");
                                                let est_cls = if only_expected(arc) {
                                                    "cy-seg est"
                                                } else {
                                                    "cy-seg"
                                                };
                                                let delay = (ai as f64) * 0.08 + (bi as f64) * 0.1;
                                                rsx! {
                                                    i {
                                                        key: "{ai}",
                                                        class: "{est_cls}",
                                                        style: "flex:{span_days};--seg:{col};animation-delay:{delay:.2}s;",
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "key ins-key",
                        span { class: "key-item", i { class: "key-swatch key-p", aria_hidden: "true" } "{t(&locale, \"legend.period\")}" }
                        if ins.bars.iter().flat_map(|bar| &bar.arcs).any(only_expected) {
                            span { class: "key-item", i { class: "key-swatch key-est", aria_hidden: "true", style: "--seg:var(--p);" } "{t(&locale, \"cal.legend.expected\")}" }
                        }
                        if show_fertile {
                            for (name, color) in [("phase.follicular", "--f"), ("phase.fertile", "--o"), ("phase.luteal", "--l")] {
                                span { key: "{name}", class: "key-item",
                                    i { class: "key-swatch", aria_hidden: "true", style: "background:var({color});" }
                                    "{t(&locale, name)}"
                                }
                            }
                        }
                    }
                    if show_fertile {
                        p { class: "mu sm", style: "margin:8px 0 0;",
                            "{t(&locale, \"insights.est_note\")}"
                        }
                    }
                }
            }
    };
    let symptoms = rsx! {
        div { class: "card", "data-testid": "ins-symptoms",
                div { class: "h", "{t(&locale, \"insights.your_symptoms\")}" }
                if ins.symptoms.is_empty() {
                    p { class: "mu", style: "margin:8px 0 0;", "{t(&locale, \"insights.symptoms.none\")}" }
                } else if !ins.enough_for_patterns() {
                    p { class: "mu", style: "margin:6px 0 10px;",
                        "{too_early_sym_msg}"
                    }
                    div { class: "chips",
                        for sym in &ins.symptoms {
                            span { key: "{sym.symptom:?}", class: "ins-pill",
                                "{symptom_name(&locale, sym.symptom)} · {sym.total_count}"
                            }
                        }
                    }
                } else {
                    {
                        let chosen = &ins.symptoms[active_idx];
                        let chosen_name = symptom_name(&locale, chosen.symptom);
                        let days_joined: String = chosen
                            .cycle_days
                            .iter()
                            .map(|d| d.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let strip_aria = if chosen.cycle_days.is_empty() {
                            t(&locale, "insights.symptoms.no_cycle_days").replace("{sym}", &chosen_name)
                        } else {
                            t(&locale, "insights.symptoms.strip_aria")
                                .replace("{sym}", &chosen_name)
                                .replace("{days}", &days_joined)
                        };
                        rsx! {
                            div { class: "mu", style: "margin-top:4px;", "{t(&locale, tap_hint)}" }
                            div { class: "bub-grid", role: "group", aria_label: "{t(&locale, \"insights.your_symptoms\")}",
                                for (si, pat) in ins.symptoms.iter().enumerate() {
                                    {
                                        let size_px = circle_px(pat.total_count, most, least);
                                        let pressed = si == active_idx;
                                        let label = symptom_name(&locale, pat.symptom);
                                        rsx! {
                                            button {
                                                key: "{pat.symptom:?}",
                                                class: "bub-btn",
                                                "data-testid": "ins-sym-{si}",
                                                aria_pressed: pressed,
                                                style: "--d:{size_px}px;",
                                                onclick: move |_| selected_sym_idx.set(si),
                                                span { class: "bub",
                                                    Illustration { art: symptom_art(pat.symptom), class: "bub-art" }
                                                }
                                                span { class: "bub-name", "{label}" }
                                                span { class: "bub-cnt", "{pat.total_count}×" }
                                            }
                                        }
                                    }
                                }
                            }
                            div {
                                class: "heat",
                                "data-testid": "ins-heat",
                                role: "img",
                                aria_label: "{strip_aria}",
                                style: "grid-template-columns:repeat({ins.strip_days},1fr);",
                                for d in 1..=ins.strip_days {
                                    {
                                        let active_day = chosen.cycle_days.contains(&d);
                                        rsx! {
                                            i {
                                                key: "{d}",
                                                class: if active_day { "on" } else { "" },
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "ins-axis mu sm",
                                span { "{t(&locale, \"insights.day_one\")}" }
                                b { style: "color:var(--fg);", "{chosen_name}" }
                                span { "{day_n_label}" }
                            }
                            p { class: "mu sm", style: "margin:6px 0 0;", "{strip_aria}" }
                        }
                    }
                }
            }
    };
    let mood_points: Vec<(u32, f64)> = ins.mood_points.iter().map(|p| (p.cycle_day, p.mean_score)).collect();
    let mood = mood_card(
        t(&locale, "insights.mood_wave"),
        show_mood_wave.then(|| mood_wave_geometry(&mood_points, ins.strip_days)),
        if show_mood_wave {
            mood_wave_summary(&locale, &ins.mood_points, ins.mood_log_days)
        } else {
            t(&locale, "insights.mood.too_few")
        },
        [t(&locale, "insights.day_one"), day_n_label.clone()],
    );
    let lengths = cards::lengths(&ins, &locale, compare_lengths, show_period, on_open_story);
    let bleeding = cards::bleeding(ins.bleeding_profile.as_ref(), &locale);
    // To get pregnant, the symptoms around ovulation come before the bleeding.
    let (bleeding, bleeding_last) = if aim.purpose == Purpose::Conceive {
        (VNode::empty(), bleeding)
    } else {
        (bleeding, VNode::empty())
    };
    let phases = cards::phases(&ins.symptom_phases, &locale);
    let feelings = cards::feelings(&ins.feeling_phases, &locale);
    let trying = aim.purpose == Purpose::Conceive;
    let after_test = if trying { test_to_period(&logs, today) } else { Vec::new() };
    let timing = if trying { fertile_days(&logs, &ins.ring_state, today) } else { None };
    let conceive = cards::after_test(&after_test, timing, &locale);
    let ahead = if aim.paused() { Vec::new() } else { symptom_forecast(&logs, &typical, today) };
    let ahead = cards::forecast(&ahead, &ins.ring_state, &locale);
    let hormonal_since = aim
        .preventing()
        .filter(|plan| plan.method.is_some_and(Method::hormonal))
        .and_then(|plan| plan.since);
    let notice = |id, urgent, article| cards::notice(&locale, id, urgent, article, on_open_story);
    let notices = rsx! {
        if !aim.paused() && heavy_with_clots(&logs, today) {
            {notice("heavy_bleeding", None, "a04-flow-clots")}
        }
        if short_after_test(&after_test) {
            {notice("short_luteal", None, "b04-trying-to-conceive")}
        }
        if hormonal_since.is_some_and(|since| may_be_side_effects(&logs, since, today)) {
            {notice("hormonal_side_effects", Some("urgent"), "d03-contraception")}
        }
    };
    let has_trend = ins.cycle_trend.is_some() || ins.period_trend.is_some();

    rsx! {
        div { class: "an", "data-testid": "insights-screen",
            PageHeader {
                title: t(&locale, "insights.title"),
                subtitle,
                settings_label: t(&locale, "menu.settings"),
                on_settings,
            }
            div { class: "ins-layout-probe", id: "ins-layout-probe", aria_hidden: "true",
                onmounted: move |_| {
                    let mut observer = dioxus::document::eval(r#"
                        const probe = document.getElementById('ins-layout-probe');
                        if (!probe) return;
                        await new Promise(resolve => {
                            const observer = new ResizeObserver(([entry]) => {
                                if (!probe.isConnected) {
                                    observer.disconnect();
                                    resolve();
                                    return;
                                }
                                dioxus.send(entry.contentRect.width > 0);
                            });
                            observer.observe(probe);
                        });
                    "#);
                    spawn(async move {
                        while let Ok(wide) = observer.recv::<bool>().await {
                            two_columns.set(wide);
                        }
                    });
                },
            }
            if let Some((_, pregnant)) = &pregnancy {
                {pregnancy_cards(pregnant, &locale, two_columns())}
                if !ins.bars.is_empty() {
                    h2 { class: "ins-before", "data-testid": "ins-before", "{t(&locale, \"insights.sub.pregnant\")}" }
                }
            }
            if pregnancy.is_some() && ins.bars.is_empty() {
                // Nothing from before.
            } else if two_columns() {
                {cards::glance(&ins, &locale)}
                {notices}
                if !has_trend { {cycles.clone()} }
                div { class: "ins-grid",
                    div {
                        if has_trend { {cycles} }
                        {bleeding}
                        {conceive}
                        {symptoms}
                        {bleeding_last}
                    }
                    div { {ahead} {lengths} {phases} {feelings} {mood} }
                }
            } else {
                {cards::glance(&ins, &locale)}
                {notices}
                {ahead}
                {cycles}
                {lengths}
                {bleeding}
                {conceive}
                {symptoms}
                {phases}
                {feelings}
                {mood}
                {bleeding_last}
            }
            ReportCard { locale: locale.clone(), pregnant: aim.pregnant().is_some(), on_open: on_report }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use menstrual_core::model::Flow;

    #[test]
    fn insights_subtitle_states_cycle_count_honestly() {
        assert!(insights_subtitle("en", 0).contains("2"));
        assert!(insights_subtitle("en", 1).contains("1"));
        assert!(insights_subtitle("en", 2).contains("2"));
        assert!(insights_subtitle("en", 6).contains("6"));
        assert!(insights_subtitle("de", 2).contains("2"));
    }

    #[test]
    fn circles_follow_the_ratio_without_exaggerating() {
        let d = |n, most, least| circle_px(n, most, least);
        // Within the limits, the most frequent always the largest.
        assert_eq!(d(16, 16, 1), 104.0);
        assert_eq!(d(1, 16, 1), 74.0);
        assert_eq!(d(5, 5, 5), 104.0);
        // Nearly equal numbers look nearly equal, also in the smallest place.
        assert!(d(11, 12, 11) >= 101.0);
        assert!(d(1, 2, 1) >= 90.0);
        // Half as often is clearly smaller, but not as small as possible.
        assert!((80.0..92.0).contains(&d(8, 16, 8)));
        // One outlier does not make all the others equally small.
        assert!(d(10, 60, 2) - d(2, 60, 2) >= 10.0);
        for n in 1..40 {
            assert!(d(n, 40, 1) <= d(n + 1, 40, 1));
        }
    }

    #[test]
    fn equal_lengths_are_one_number() {
        assert_eq!(range_txt("en", 28, 28), "28 days");
        assert_eq!(range_txt("en", 27, 29), "27–29 days");
        assert_eq!(range_txt("de", 5, 5), "5 Tage");
    }

    #[test]
    fn mood_wave_geometry_and_summary_use_real_logged_points() {
        let pts = [
            MoodDayPoint { cycle_day: 2, mean_score: 2.0, count: 2 },
            MoodDayPoint { cycle_day: 14, mean_score: 5.0, count: 2 },
            MoodDayPoint { cycle_day: 25, mean_score: 3.0, count: 1 },
        ];
        let (line, fill, dots) = mood_wave_geometry(&pts.each_ref().map(|p| (p.cycle_day, p.mean_score)), 28);
        assert!(line.starts_with('M'));
        assert!(fill.ends_with('Z'));
        assert_eq!(dots.len(), 3);
        // Day 14 (score 5.0) must sit visually higher (smaller y) than Day 2 (score 2.0).
        assert!(dots[1].1 < dots[0].1);

        let sum_en = mood_wave_summary("en", &pts, 5);
        assert!(sum_en.contains("2") && sum_en.contains("14") && sum_en.contains("5"));
        let sum_de = mood_wave_summary("de", &pts, 5);
        assert!(sum_de.contains("2") && sum_de.contains("14") && sum_de.contains("5"));
    }

    #[test]
    fn cycle_bar_aria_marks_estimates_explicitly() {
        let base = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        let mut logs = Vec::new();
        for s in [0i64, 28, 56] {
            for d in 0..4 {
                let mut l = DayLog::new(base + Duration::days(s + d), base.and_hms_opt(12, 0, 0).unwrap());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                logs.push(l);
            }
        }
        let ins = cycle_insights(&logs, &Typical::default(), base + Duration::days(56 + 15));
        let aria_en = cycle_bar_aria("en", &ins.bars[0]);
        assert!(aria_en.contains("Period 1-4"));
        assert!(aria_en.contains("estimate"));
        let aria_de = cycle_bar_aria("de", &ins.bars[0]);
        assert!(aria_de.contains("Periode 1-4"));
        assert!(aria_de.contains("Schätzung"));
    }
}
