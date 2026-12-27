//! Choosing what the app is used for (First Start and Settings) and the entries
//! about getting pregnant. What belongs to not getting pregnant is in
//! [`crate::ui::prevent`].

use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::DayLog;
use menstrual_core::purpose::{
    parse_temperature, Aim, Purpose, MUCUS, MUCUS_KINDS, NEGATIVE,
    INSEMINATION, OVULATION_TEST, POSITIVE, PREGNANCY_TEST, SEX, TEMPERATURE,
};

use crate::i18n::{format_date, t};
use crate::store::Store;
use crate::theme::Appearance;
use crate::ui::date_picker::DatePicker;
use crate::ui::learn::ArticleLink;
use crate::ui::pregnancy::{chosen, DateField, EndSheet, PeriodBackPicker, PregnancyDatePicker, PregnancySettings};
use crate::ui::prevent::{PlanPicker, PreventReminder, PreventSettings};
use crate::ui::settings::{rem_prefs, save_prefs, SubScreenHeader};
use crate::ui::text_field::TextField;

const ARTICLE: &str = "b04-trying-to-conceive";

const CHOICES: [(Purpose, &str, &str, &str); 4] = [
    (Purpose::Cycle, "purpose-cycle", "purpose.cycle", "purpose.cycle_sub"),
    (Purpose::Prevent, "purpose-prevent", "purpose.prevent", "purpose.prevent_sub"),
    (Purpose::Conceive, "purpose-conceive", "purpose.conceive", "purpose.conceive_sub"),
    (Purpose::Pregnant, "purpose-pregnant", "purpose.pregnant", "purpose.pregnant_sub"),
];

pub(crate) fn purpose_name(locale: &str, purpose: Purpose) -> String {
    let choice = CHOICES.iter().find(|c| c.0 == purpose).unwrap_or(&CHOICES[0]);
    t(locale, choice.2)
}

#[component]
pub fn PurposeChoice(locale: String, value: Option<Purpose>, on_pick: Callback<Purpose>) -> Element {
    rsx! {
        div { class: "purposes", role: "group", aria_label: t(&locale, "purpose.title"),
            for (purpose, id, name, sub) in CHOICES {
                button {
                    key: "{id}",
                    r#type: "button",
                    class: "purpose",
                    "data-testid": id,
                    aria_pressed: value == Some(purpose),
                    onclick: move |_| on_pick.call(purpose),
                    i { aria_hidden: "true" }
                    span {
                        b { "{t(&locale, name)}" }
                        span { class: "mu sm", "{t(&locale, sub)}" }
                    }
                }
            }
        }
    }
}

/// Settings sub-screen.
#[component]
pub fn PurposeScreen(
    locale: Signal<String>,
    appearance: Signal<Appearance>,
    store: Signal<Arc<Mutex<Store>>>,
    aim: Aim,
    today: NaiveDate,
    /// First day of the last period entered.
    last_period: Option<NaiveDate>,
    /// Set to go straight to the reminder of the contraception.
    show_reminder: Signal<bool>,
    on_aim: Callback<Aim>,
    on_period_back: Callback<NaiveDate>,
    on_open_story: Callback<ArticleLink>,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    let loc = locale();
    let prefs_msg = use_signal(String::new);
    let mut since_open = use_signal(bool::default);
    let mut plan_field = use_signal(|| None);
    let mut back_open = use_signal(bool::default);
    let mut date_field = use_signal(|| None::<DateField>);
    // The purpose to go on with once the end of a pregnancy is confirmed.
    let mut ending = use_signal(|| None::<Purpose>);
    let mut remind = use_signal(|| rem_prefs(&store).1);
    let err = prefs_msg();
    let since = aim.since.unwrap_or(today);
    let mut show_reminder = show_reminder;
    use_effect(move || {
        if show_reminder() {
            show_reminder.set(false);
            // After the screen has gone to its top on opening.
            let _ = dioxus::document::eval(
                "setTimeout(() => document.querySelector('[data-testid=\"prevent-reminder\"]')\
                 ?.scrollIntoView({ block: 'center' }), 60);",
            );
        }
    });

    rsx! {
        if since_open() {
            DatePicker {
                locale: loc.clone(),
                title: t(&loc, "purpose.since"),
                today: today,
                value: aim.since,
                on_pick: move |day: NaiveDate| {
                    since_open.set(false);
                    on_aim.call(Aim { since: Some(day), ..aim });
                },
                on_close: move |_| since_open.set(false),
            }
        }
        PlanPicker { locale: loc.clone(), aim: aim, today: today, open: plan_field, on_aim: on_aim }
        if let Some(field) = date_field() {
            PregnancyDatePicker {
                locale: loc.clone(),
                aim: aim,
                field: field,
                today: today,
                on_aim: on_aim,
                on_close: move |_| date_field.set(None),
            }
        }
        if back_open() {
            PeriodBackPicker {
                locale: loc.clone(),
                aim: aim,
                today: today,
                on_pick: move |day| {
                    back_open.set(false);
                    on_period_back.call(day);
                },
                on_close: move |_| back_open.set(false),
            }
        }
        if let Some(next) = ending() {
            EndSheet {
                locale: loc.clone(),
                on_confirm: move |_| {
                    ending.set(None);
                    on_aim.call(aim.ended(today).switched(next, today, None));
                },
                on_close: move |_| ending.set(None),
            }
        }
        div { class: "an", "data-testid": "purpose-screen",
            SubScreenHeader {
                title: t(&loc, "purpose.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }
            if !err.is_empty() {
                p { class: "err-text", role: "alert", "{err}" }
            }
            PurposeChoice {
                locale: loc.clone(),
                value: Some(aim.purpose),
                on_pick: move |purpose| match chosen(aim, purpose, today, last_period) {
                    Some(aim) => on_aim.call(aim),
                    None => ending.set(Some(purpose)),
                },
            }
            p { class: "mu sm purpose-note", "{t(&loc, \"purpose.note\")}" }
            if aim.paused() {
                PregnancySettings {
                    locale: loc.clone(),
                    aim: aim,
                    today: today,
                    on_aim: on_aim,
                    on_pick_date: move |field| date_field.set(Some(field)),
                    on_end: move |_| ending.set(Some(Purpose::Cycle)),
                    on_period_back: move |_| back_open.set(true),
                    on_open_story: on_open_story,
                }
            }
            if aim.purpose == Purpose::Prevent {
                PreventSettings {
                    locale: loc.clone(),
                    aim: aim,
                    on_aim: on_aim,
                    on_open_story: on_open_story,
                }
                PreventReminder {
                    locale: loc.clone(),
                    store: store,
                    aim: aim,
                    today: today,
                    on_aim: on_aim,
                    on_pick: move |field| plan_field.set(Some(field)),
                }
            }
            if aim.purpose == Purpose::Conceive {
                div { class: "card", "data-testid": "purpose-conceive-more",
                    button {
                        class: "row",
                        "data-testid": "purpose-since",
                        aria_haspopup: "dialog",
                        onclick: move |_| since_open.set(true),
                        b { "{t(&loc, \"purpose.since\")}" }
                        span { class: "row-val", "{format_date(&loc, since, today)}" }
                    }
                    button {
                        class: "row",
                        role: "switch",
                        "data-testid": "purpose-remind",
                        aria_checked: remind(),
                        onclick: move |_| {
                            let next = !remind();
                            remind.set(next);
                            let (period, _, lead, details) = rem_prefs(&store);
                            save_prefs(&locale, &appearance, period, next, lead, details, &store, prefs_msg);
                        },
                        div {
                            b { "{t(&loc, \"purpose.remind\")}" }
                        }
                        span { class: "sw", aria_hidden: "true" }
                    }
                }
                div { class: "card", "data-testid": "purpose-folic",
                    div { class: "h", "{t(&loc, \"conceive.folic_title\")}" }
                    p { class: "mu purpose-text", "{t(&loc, \"conceive.folic\")}" }
                    ArticleButton { locale: loc.clone(), on_open_story: on_open_story }
                }
            }
        }
    }
}

#[component]
fn ArticleButton(locale: String, on_open_story: Callback<ArticleLink>) -> Element {
    rsx! {
        button {
            class: "ins-article",
            "data-testid": "conceive-article",
            onclick: move |_| on_open_story.call(ArticleLink { id: ARTICLE.into(), chapter: None }),
            "{t(&locale, \"conceive.more\")}"
        }
    }
}

fn text_of(log: Option<&DayLog>, key: &str) -> String {
    log.and_then(|l| l.extra.get(key)?.as_str().map(String::from)).unwrap_or_default()
}

/// The entries about getting pregnant, below the symptoms in the daily entry.
/// `typed` holds the temperature as typed, for the day it belongs to.
#[component]
pub fn ConceiveEntries(
    locale: String,
    date: NaiveDate,
    draft: Signal<Option<DayLog>>,
    typed: Signal<Option<(NaiveDate, String)>>,
    on_edit: Callback<()>,
) -> Element {
    let mut draft = draft;
    let mut typed = typed;
    let current = draft();
    // Tapping the chosen value again takes it back.
    let mut choose = move |key: &'static str, value: serde_json::Value| {
        on_edit.call(());
        if let Some(log) = draft.write().as_mut() {
            if log.extra.get(key) == Some(&value) {
                log.extra.remove(key);
            } else {
                log.set_attr(key, value);
            }
        }
    };
    let temperature = use_memo(use_reactive!(|date| match typed.read().as_ref() {
        Some((day, text)) if *day == date => text.clone(),
        _ => draft
            .read()
            .as_ref()
            .and_then(|l| l.extra.get(TEMPERATURE)?.as_f64())
            .map(|value| value.to_string())
            .unwrap_or_default(),
    }));
    let results = [(NEGATIVE, "log.negative"), (POSITIVE, "log.positive")];
    let mucus = MUCUS_KINDS.map(|kind| (kind, match kind {
        "dry" => "log.mucus_dry",
        "sticky" => "log.mucus_sticky",
        "creamy" => "log.mucus_creamy",
        _ => "log.mucus_stretchy",
    }));
    let groups: [(&'static str, &'static str, &'static str, Vec<(&'static str, &'static str)>); 3] = [
        (OVULATION_TEST, "ovulation-test", "log.ovulation_test", results.to_vec()),
        (MUCUS, "mucus", "log.mucus", mucus.to_vec()),
        (PREGNANCY_TEST, "pregnancy-test", "conceive.test", results.to_vec()),
    ];

    rsx! {
        div { class: "lab", "{t(&locale, \"purpose.conceive\")}" }
        div { class: "chips",
            for (key, name) in [(SEX, "log.sex"), (INSEMINATION, "log.insemination")] {
                button {
                    key: "{key}",
                    "data-testid": "log-{key}",
                    aria_pressed: current.as_ref().is_some_and(|l| l.extra.contains_key(key)),
                    onclick: move |_| choose(key, true.into()),
                    "{t(&locale, name)}"
                }
            }
        }
        for (key, id, label, options) in groups {
            div { key: "{id}",
                div { class: "lab lab-sub", "{t(&locale, label)}" }
                div { class: "chips", role: "group", aria_label: t(&locale, label),
                    for (value, name) in options {
                        button {
                            key: "{value}",
                            "data-testid": "log-{id}-{value}",
                            aria_pressed: text_of(current.as_ref(), key) == value,
                            onclick: move |_| choose(key, value.into()),
                            "{t(&locale, name)}"
                        }
                    }
                }
            }
        }
        div { class: "lab lab-sub", "{t(&locale, \"log.temperature\")}" }
        div { class: "log-temp",
            TextField {
                class: "inp",
                "data-testid": "log-temperature",
                r#type: "text",
                inputmode: "decimal",
                maxlength: "6",
                aria_label: t(&locale, "log.temperature"),
                text: temperature,
                on_type: move |text: String| {
                    on_edit.call(());
                    let value = parse_temperature(&text);
                    typed.set(Some((date, text)));
                    if let Some(log) = draft.write().as_mut() {
                        match value {
                            Ok(Some(value)) => log.set_attr(TEMPERATURE, value.into()),
                            _ => {
                                log.extra.remove(TEMPERATURE);
                            }
                        }
                    }
                },
            }
            span { class: "mu sm", "{t(&locale, \"log.temperature_hint\")}" }
        }
    }
}

/// Whether the temperature typed for `date` cannot be one.
pub(crate) fn temperature_wrong(typed: Option<&(NaiveDate, String)>, date: NaiveDate) -> bool {
    typed.is_some_and(|(day, text)| *day == date && parse_temperature(text).is_err())
}
