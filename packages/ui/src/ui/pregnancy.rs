//! Being pregnant: the week in place of the cycle ring and the cards on Today,
//! and the dates in Settings. The app never asks how a pregnancy ended.

use chrono::{Duration, NaiveDate};
use dioxus::prelude::*;

use menstrual_core::model::{DayLog, Flow};
use menstrual_core::predictions::{CycleArc, CyclePhase};
use menstrual_core::pregnancy::{bled_lately, Pregnancy, Progress, LAST_COUNTED_DAY, PREGNANCY_DAYS};
use menstrual_core::purpose::{Aim, Purpose};

use crate::i18n::{format_date, t, t_plural_count};
use crate::ui::date_picker::DatePicker;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::learn::ArticleLink;
use crate::ui::today::{ring_arc_path, short_day_month};

const ARTICLE: &str = "c06-pregnancy";

/// Each of these alone needs help right away.
const URGENT_SIGNS: [&str; 5] = [
    "pregnant.bleeding_sign_heavy",
    "pregnant.bleeding_sign_clots",
    "pregnant.bleeding_sign_belly",
    "pregnant.bleeding_sign_shoulder",
    "pregnant.bleeding_sign_faint",
];

/// `14 weeks and 2 days pregnant`, for screen readers.
fn week_spoken(locale: &str, weeks: u32, days: u32) -> String {
    let count = |name: &str, n: u32| {
        let key = |form: &str| format!("pregnant.{name}_{form}");
        t_plural_count(locale, &key("one"), &key("one_n"), &key("few"), &key("other"), n.into())
    };
    let key = if days == 0 { "pregnant.week_aria_exact" } else { "pregnant.week_aria" };
    t(locale, key).replace("{weeks}", &count("week", weeks)).replace("{days}", &count("day", days))
}

fn week_text(locale: &str, weeks: u32, days: u32) -> String {
    t(locale, "pregnant.week").replace("{weeks}", &weeks.to_string()).replace("{days}", &days.to_string())
}

/// What the day of the due date and those after it say.
fn due_note(locale: &str, pregnancy: &Pregnancy, today: NaiveDate) -> Option<String> {
    if pregnancy.progress(today) == Progress::PastLimit {
        return Some(t(locale, "pregnant.past_limit"));
    }
    match pregnancy.day(today)? - PREGNANCY_DAYS {
        0 => Some(t(locale, "pregnant.due_today")),
        past @ 1.. => Some(t_plural_count(
            locale,
            "pregnant.past_due_one",
            "pregnant.past_due_one_n",
            "pregnant.past_due_few",
            "pregnant.past_due",
            past as u64,
        )),
        _ => None,
    }
}

/// In place of the cycle ring while no cycle runs: the week of the pregnancy,
/// or an empty ring until the period is back.
#[component]
pub fn PausedRing(
    aim: Aim,
    today: NaiveDate,
    locale: String,
    button: String,
    on_open_day: Callback<NaiveDate>,
) -> Element {
    let date = format!("{}, {}", t(&locale, "calendar.today"), short_day_month(&locale, today));
    let progress = aim.pregnant().map(|p| p.progress(today));
    let (title, spoken, big) = match progress {
        Some(Progress::Week { weeks, days }) => {
            (week_text(&locale, weeks, days), week_spoken(&locale, weeks, days), true)
        }
        Some(_) => {
            let title = t(&locale, "pregnant.settings_title");
            (title.clone(), title, false)
        }
        None => {
            let title = t(&locale, "today.paused_title");
            (title.clone(), title, false)
        }
    };
    let done = aim.pregnant().filter(|_| big).and_then(|p| p.day(today)).filter(|day| *day > 0).map(|day| {
        let arc = CycleArc {
            from_day: 1,
            to_day: day.min(PREGNANCY_DAYS) as u32,
            phase: CyclePhase::Unestimated,
            estimated: false,
        };
        ring_arc_path(&arc, PREGNANCY_DAYS as u32)
    });
    rsx! {
        div {
            class: "ring-wrap ring-static",
            "data-testid": "ring",
            role: "img",
            aria_label: "{spoken}",
            svg { view_box: "0 0 292 292", "aria-hidden": "true",
                circle {
                    class: "arc-track",
                    cx: "146", cy: "146", r: "126",
                    stroke_dasharray: (!big).then_some("5 9"),
                }
                if let Some(path) = done {
                    path { class: "arc arc-week on", d: "{path}" }
                }
            }
            div {
                class: "mid",
                onclick: move |_| on_open_day.call(today),
                span { class: "mu sm", "{date}" }
                b { class: if big { "mid-num mid-week" } else { "mid-num mid-empty" }, "data-testid": "pregnant-week", "{title}" }
            }
        }
        button {
            class: "btn-proto",
            "data-testid": "today-cta",
            style: "margin-bottom:12px;",
            onclick: move |_| on_open_day.call(today),
            "{button}"
        }
    }
}

/// Only when bleeding was entered that somebody should look at.
#[component]
pub fn BleedingNotice(logs: Vec<DayLog>, aim: Aim, today: NaiveDate, locale: String) -> Element {
    let pregnant = aim.pregnant().is_some();
    let from = if pregnant { Flow::None } else { Flow::Heavy };
    if !aim.paused() || !bled_lately(&logs, today, from) {
        return rsx! {};
    }
    rsx! {
        div { class: "card bleeding-notice", role: "status", "data-testid": "bleeding-notice",
            if pregnant {
                BleedingText { locale: locale.clone() }
            } else {
                div { class: "h", "{t(&locale, \"pregnant.ended_bleeding_title\")}" }
                p { class: "purpose-text", "{t(&locale, \"pregnant.ended_bleeding_note\")}" }
            }
        }
    }
}

/// What to do about bleeding in a pregnancy.
#[component]
pub fn BleedingText(locale: String) -> Element {
    rsx! {
        b { class: "h", "{t(&locale, \"pregnant.bleeding_title\")}" }
        p { class: "purpose-text", "{t(&locale, \"pregnant.bleeding_note\")}" }
        ul {
            for sign in URGENT_SIGNS {
                li { key: "{sign}", "{t(&locale, sign)}" }
            }
        }
    }
}

/// The due date on Today, or how to go on after the end.
#[component]
pub fn PausedCard(
    aim: Aim,
    today: NaiveDate,
    locale: String,
    on_setup: Callback<()>,
    on_period_back: Callback<()>,
) -> Element {
    let Some(pregnancy) = aim.pregnant() else {
        return rsx! {
            div { class: "card", "data-testid": "pregnancy-ended-card",
                div { class: "h", "{t(&locale, \"pregnant.ended_title\")}" }
                p { class: "mu purpose-text", "{t(&locale, \"pregnant.ended_body\")}" }
                PeriodBack { locale: locale.clone(), on_period_back: on_period_back }
            }
        };
    };
    let Some(due) = pregnancy.due_date() else {
        return rsx! {
            div { class: "card", "data-testid": "pregnant-card",
                div { class: "h", "{t(&locale, \"pregnant.no_date_title\")}" }
                p { class: "mu purpose-text", "{t(&locale, \"pregnant.no_date_hint\")}" }
                button {
                    class: "btn-proto g prevent-button",
                    "data-testid": "pregnant-enter",
                    onclick: move |_| on_setup.call(()),
                    "{t(&locale, \"pregnant.enter_dates\")}"
                }
            }
        };
    };
    let source = if pregnancy.due.is_some() { "pregnant.source_practice" } else { "pregnant.source_lmp" };
    let note = due_note(&locale, pregnancy, today);
    rsx! {
        div { class: "card", "data-testid": "pregnant-card",
            div { class: "h", "{t(&locale, \"today.coming_up\")}" }
            button {
                class: "row",
                "data-testid": "pregnant-open",
                onclick: move |_| on_setup.call(()),
                span { class: "ico", style: "--c:var(--ac);", ProtoIconSvg { icon: ProtoIcon::Cal } }
                div { class: "row-body",
                    span { class: "mu sm", "{t(&locale, \"pregnant.due_date\")}" }
                    b { class: "due-date", "{format_date(&locale, due, today)}" }
                    div { class: "mu sm", "{t(&locale, source)}" }
                }
            }
            if let Some(note) = note {
                p { class: "purpose-text", "data-testid": "pregnant-due-note", "{note}" }
            }
            p { class: "mu sm purpose-text", "{t(&locale, \"pregnant.paused\")}" }
        }
    }
}

/// The button "My period is back". The day is asked for by [`PeriodBackPicker`].
#[component]
fn PeriodBack(locale: String, on_period_back: Callback<()>) -> Element {
    rsx! {
        button {
            class: "btn-proto g prevent-button",
            "data-testid": "period-back",
            aria_haspopup: "dialog",
            onclick: move |_| on_period_back.call(()),
            "{t(&locale, \"pregnant.period_back\")}"
        }
        p { class: "mu sm purpose-text", "{t(&locale, \"pregnant.period_back_hint\")}" }
    }
}

/// Asks for the day the period came back. Like every sheet it belongs outside
/// the cards: inside one it would be placed within the card.
#[component]
pub fn PeriodBackPicker(
    locale: String,
    aim: Aim,
    today: NaiveDate,
    on_pick: Callback<NaiveDate>,
    on_close: Callback<()>,
) -> Element {
    let earliest = aim.pregnancy.map_or(today, |p| p.last_period.unwrap_or(p.paused_from()));
    rsx! {
        DatePicker {
            locale: locale.clone(),
            title: t(&locale, "pregnant.period_back"),
            today: today,
            value: None,
            range: Some((earliest.min(today), today)),
            on_pick: on_pick,
            on_close: on_close,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum DateField {
    LastPeriod,
    Due,
}

/// Asks for one of the two dates of a pregnancy.
#[component]
pub fn PregnancyDatePicker(
    locale: String,
    aim: Aim,
    field: DateField,
    today: NaiveDate,
    on_aim: Callback<Aim>,
    on_close: Callback<()>,
) -> Element {
    let Some(pregnancy) = aim.pregnant().copied() else {
        return rsx! {};
    };
    let (title, value, range) = match field {
        DateField::LastPeriod => {
            ("pregnant.lmp_label", pregnancy.last_period, (today - Duration::days(LAST_COUNTED_DAY), today))
        }
        DateField::Due => (
            "pregnant.due_label",
            pregnancy.due.or(pregnancy.due_date()),
            (
                today - Duration::days(LAST_COUNTED_DAY - PREGNANCY_DAYS),
                today + Duration::days(PREGNANCY_DAYS),
            ),
        ),
    };
    rsx! {
        DatePicker {
            locale: locale.clone(),
            title: t(&locale, title),
            today: today,
            value: value,
            range: Some(range),
            on_pick: move |day: NaiveDate| {
                on_close.call(());
                let pregnancy = match field {
                    DateField::LastPeriod => Pregnancy { last_period: Some(day), ..pregnancy },
                    DateField::Due => Pregnancy { due: Some(day), ..pregnancy },
                };
                on_aim.call(Aim { pregnancy: Some(pregnancy), ..aim });
            },
            on_close: on_close,
        }
    }
}

/// Below the purposes in Settings, while no cycle runs.
#[component]
pub fn PregnancySettings(
    locale: String,
    aim: Aim,
    today: NaiveDate,
    on_aim: Callback<Aim>,
    on_pick_date: Callback<DateField>,
    on_end: Callback<()>,
    on_period_back: Callback<()>,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let more = rsx! {
        button {
            class: "ins-article",
            "data-testid": "pregnant-article",
            onclick: move |_| on_open_story.call(ArticleLink { id: ARTICLE.into(), chapter: None }),
            "{t(&locale, \"pregnant.more\")}"
        }
    };
    let Some(pregnancy) = aim.pregnant().copied() else {
        return rsx! {
            div { class: "card", "data-testid": "pregnancy-ended-settings",
                div { class: "h", "{t(&locale, \"pregnant.ended_title\")}" }
                PeriodBack { locale: locale.clone(), on_period_back: on_period_back }
                p { class: "mu sm purpose-text", "{t(&locale, \"pregnant.ended_fertility_note\")}" }
                {more}
            }
        };
    };
    let save = move |pregnancy: Pregnancy| on_aim.call(Aim { pregnancy: Some(pregnancy), ..aim });
    let shown = |date: Option<NaiveDate>| date.map_or("—".to_string(), |d| format_date(&locale, d, today));
    rsx! {
        div { class: "card", "data-testid": "pregnancy-settings",
            div { class: "h", "{t(&locale, \"pregnant.settings_title\")}" }
            button {
                class: "row",
                "data-testid": "pregnant-lmp",
                aria_haspopup: "dialog",
                onclick: move |_| on_pick_date.call(DateField::LastPeriod),
                b { "{t(&locale, \"pregnant.lmp_label\")}" }
                span { class: "row-val", "{shown(pregnancy.last_period)}" }
            }
            button {
                class: "row",
                "data-testid": "pregnant-due",
                aria_haspopup: "dialog",
                onclick: move |_| on_pick_date.call(DateField::Due),
                b { "{t(&locale, \"pregnant.due_label\")}" }
                span { class: "row-val", "{shown(pregnancy.due)}" }
            }
            p { class: "mu sm prevent-hint", "{t(&locale, \"pregnant.due_hint\")}" }
            if pregnancy.due.is_some() && pregnancy.last_period.is_some() {
                button {
                    class: "btn-proto g prevent-button",
                    "data-testid": "pregnant-due-clear",
                    onclick: move |_| save(Pregnancy { due: None, ..pregnancy }),
                    "{t(&locale, \"pregnant.date_clear\")}"
                }
            }
            p { class: "mu sm purpose-text", "{t(&locale, \"pregnant.notifications_note\")}" }
            {more}
        }
        button {
            class: "btn-proto g",
            "data-testid": "pregnant-end",
            aria_haspopup: "dialog",
            onclick: move |_| on_end.call(()),
            "{t(&locale, \"pregnant.end_button\")}"
        }
    }
}

/// Asks once before the count ends.
#[component]
pub fn EndSheet(locale: String, on_confirm: Callback<()>, on_close: Callback<()>) -> Element {
    use_effect(|| {
        crate::focus::open_dialog("[data-testid=\"pregnant-end-sheet\"]");
    });
    use_drop(crate::focus::close_dialog);
    let title = t(&locale, "pregnant.end_confirm_title");
    rsx! {
        div { class: "scrim", onclick: move |_| on_close.call(()) }
        div {
            class: "sheet-wrap",
            onkeydown: move |ev: KeyboardEvent| {
                if ev.key() == Key::Escape {
                    ev.stop_propagation();
                    on_close.call(());
                }
            },
            div {
                class: "sheet",
                "data-testid": "pregnant-end-sheet",
                role: "dialog",
                aria_modal: true,
                aria_label: "{title}",
                tabindex: "-1",
                div { class: "grab", aria_hidden: "true" }
                div { class: "h", "{title}" }
                p { class: "mu purpose-text", "{t(&locale, \"pregnant.end_confirm_body\")}" }
                div { class: "two sheet-choice",
                    button {
                        class: "btn-proto g",
                        "data-testid": "pregnant-end-cancel",
                        onclick: move |_| on_close.call(()),
                        "{t(&locale, \"sync.pair.cancel\")}"
                    }
                    button {
                        class: "btn-proto",
                        "data-testid": "pregnant-end-ok",
                        onclick: move |_| on_confirm.call(()),
                        "{t(&locale, \"pregnant.end_confirm_ok\")}"
                    }
                }
            }
        }
    }
}

/// The purpose `aim` turns to when `purpose` is chosen: `None` if the end of a
/// pregnancy has to be confirmed first.
pub(crate) fn chosen(aim: Aim, purpose: Purpose, today: NaiveDate, last_period: Option<NaiveDate>) -> Option<Aim> {
    let ends = aim.pregnant().is_some() && purpose != Purpose::Pregnant && !aim.undoes_pregnancy(today);
    (!ends).then(|| aim.switched(purpose, today, last_period))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    #[test]
    fn weeks_are_read_out_in_full() {
        assert_eq!(week_text("de", 14, 2), "SSW 14 + 2");
        assert_eq!(week_spoken("de", 14, 2), "14 Wochen und 2 Tage schwanger");
        assert_eq!(week_spoken("en", 1, 1), "1 week and 1 day pregnant");
        assert_eq!(week_spoken("en", 14, 0), "14 weeks pregnant");
        assert_eq!(week_spoken("ru", 21, 3), "Срок беременности: 21 неделя и 3 дня");
        assert_eq!(week_spoken("ru", 22, 5), "Срок беременности: 22 недели и 5 дней");
    }

    #[test]
    fn the_due_date_says_something_only_when_it_is_reached() {
        let p = Pregnancy::new(day(2, 1), Some(day(1, 1)));
        assert_eq!(due_note("en", &p, day(10, 7)), None);
        assert_eq!(due_note("en", &p, day(10, 8)), Some(t("en", "pregnant.due_today")));
        assert!(due_note("en", &p, day(10, 9)).unwrap().starts_with("1 day past"));
        assert!(due_note("en", &p, day(10, 28)).unwrap().starts_with("20 days past"));
        assert_eq!(due_note("en", &p, day(10, 29)), Some(t("en", "pregnant.past_limit")));
        assert_eq!(due_note("en", &Pregnancy::new(day(2, 1), None), day(10, 8)), None);
    }

    #[test]
    fn leaving_asks_first_except_on_the_same_day() {
        let aim = Aim::default().switched(Purpose::Pregnant, day(3, 1), None);
        assert_eq!(chosen(aim, Purpose::Cycle, day(3, 1), None), Some(Aim::default()));
        assert_eq!(chosen(aim, Purpose::Prevent, day(3, 2), None), None);
        assert_eq!(chosen(aim, Purpose::Pregnant, day(3, 2), None), Some(aim));
    }
}
