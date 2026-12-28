//! Not getting pregnant: choosing the contraception (Settings) and its card on
//! Today. The texts name no rules of their own on forgotten or late
//! contraception; they point to the leaflet, a practice or a pharmacy.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::DayLog;
use menstrual_core::purpose::{Aim, Method, Prevention};

use crate::i18n::{format_date, t};
use crate::notify::PHONE;
use crate::store::Store;
use crate::ui::art::{Art, Illustration};
use crate::ui::date_picker::DatePicker;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::learn::ArticleLink;
use crate::ui::time_picker::TimePicker;
use crate::ui::today::relative_countdown;

const ARTICLE: &str = "d03-contraception";
/// Its chapter with emergency contraception.
const EMERGENCY: usize = 3;

fn method_key(method: Method) -> &'static str {
    match method {
        Method::Pill => "prevent.method.pill",
        Method::Minipill => "prevent.method.minipill",
        Method::Patch => "prevent.method.patch",
        Method::Ring => "prevent.method.ring",
        Method::Injection => "prevent.method.injection",
        Method::Implant => "prevent.method.implant",
        Method::HormonalIud => "prevent.method.hormonal_iud",
        Method::CopperIud => "prevent.method.copper_iud",
        Method::Sterilization => "prevent.method.sterilization",
        Method::Condom => "prevent.method.condom",
        Method::Diaphragm => "prevent.method.diaphragm",
        Method::Fam => "prevent.method.fam",
        Method::Other => "prevent.method.other",
        Method::None => "prevent.method.none",
    }
}

/// Why no fertile days are shown.
fn hidden_note(method: Method) -> Option<&'static str> {
    match method {
        Method::CopperIud => Some("prevent.copper_note"),
        Method::Sterilization => Some("prevent.sterilization_note"),
        method => method.hormonal().then_some("prevent.hormonal"),
    }
}

/// Name of the date at which a method is renewed.
fn due_key(method: Option<Method>) -> &'static str {
    if method.is_some_and(Method::lasts_years) { "prevent.replace" } else { "prevent.next" }
}

/// How many years ahead that date can lie.
fn due_years(method: Option<Method>) -> u32 {
    if method.is_some_and(Method::lasts_years) { 12 } else { 1 }
}

/// What is chosen in a sheet of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlanField {
    Due,
    Time,
}

/// The sheet for `open`. Outside of any card: a blurred card would hold it in.
#[component]
pub fn PlanPicker(
    locale: String,
    aim: Aim,
    today: NaiveDate,
    open: Signal<Option<PlanField>>,
    on_aim: Callback<Aim>,
) -> Element {
    let mut open = open;
    let plan = aim.prevention;
    let mut save = move |prevention: Prevention| {
        open.set(None);
        on_aim.call(Aim { prevention, ..aim });
    };
    match open() {
        Some(PlanField::Due) => rsx! {
            DatePicker {
                locale: locale.clone(),
                title: t(&locale, due_key(plan.method)),
                today: today,
                // A date that has come is not proposed again.
                value: plan.due.filter(|due| *due > today),
                years_ahead: due_years(plan.method),
                on_pick: move |day| save(Prevention { due: Some(day), ..plan }),
                on_close: move |_| open.set(None),
            }
        },
        Some(PlanField::Time) => rsx! {
            TimePicker {
                locale: locale.clone(),
                title: t(&locale, "prevent.time"),
                value: plan.time,
                on_pick: move |time| save(Prevention { time, ..plan }),
                on_close: move |_| open.set(None),
            }
        },
        None => rsx! {},
    }
}

fn method_art(method: Method) -> Art {
    match method {
        Method::Pill => Art::MethodPill,
        Method::Minipill => Art::MethodMinipill,
        Method::Patch => Art::MethodPatch,
        Method::Ring => Art::MethodRing,
        Method::Injection => Art::MethodInjection,
        Method::Implant => Art::MethodImplant,
        Method::HormonalIud => Art::MethodHormonalIud,
        Method::CopperIud => Art::MethodCopperIud,
        Method::Sterilization => Art::MethodSterilization,
        Method::Condom => Art::MethodCondom,
        Method::Diaphragm => Art::MethodDiaphragm,
        Method::Fam => Art::MethodFam,
        Method::Other => Art::MethodOther,
        Method::None => Art::MethodNone,
    }
}

/// Below the purposes in Settings.
#[component]
pub fn PreventSettings(
    locale: String,
    aim: Aim,
    today: NaiveDate,
    on_aim: Callback<Aim>,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let plan = aim.prevention;
    let method = plan.method;
    let note = method.and_then(hidden_note);

    rsx! {
        div { class: "card", "data-testid": "prevent-method",
            div { class: "h", "{t(&locale, \"prevent.method\")}" }
            div { class: "chips prevent-methods", role: "group", aria_label: t(&locale, "prevent.method"),
                for option in Method::ALL {
                    button {
                        key: "{option:?}",
                        r#type: "button",
                        "data-testid": method_key(option),
                        aria_pressed: method == Some(option),
                        onclick: move |_| on_aim.call(Aim { prevention: plan.with_method(option, today), ..aim }),
                        Illustration { art: method_art(option), class: "sym-art" }
                        "{t(&locale, method_key(option))}"
                    }
                }
            }
            if let Some(note) = note {
                p { class: "mu sm purpose-text", "data-testid": "prevent-note", "{t(&locale, note)}" }
            }
            if method.is_some_and(|m| m != Method::Condom) {
                p { class: "mu sm purpose-text", "{t(&locale, \"prevent.condom_hint\")}" }
            }
            div { class: "prevent-links",
                if method.is_some_and(Method::daily) {
                    Missed { locale: locale.clone() }
                }
                More { locale: locale.clone(), chapter: None, on_open_story: on_open_story }
            }
        }
    }
}

/// When the contraception is due and whether to remind of it: below the
/// method, and in the reminder settings. Empty for a method without either.
#[component]
pub fn PreventReminder(
    locale: String,
    store: Signal<Arc<Mutex<Store>>>,
    aim: Aim,
    today: NaiveDate,
    on_aim: Callback<Aim>,
    on_pick: Callback<PlanField>,
) -> Element {
    let plan = aim.prevention;
    let save = move |prevention: Prevention| on_aim.call(Aim { prevention, ..aim });
    let method = plan.method;
    let time = plan.time.format("%H:%M").to_string();
    let due = plan.due.map_or_else(
        || t(&locale, "prevent.no_date"),
        |due| format_date(&locale, due, today),
    );

    // Asked again and again, because it is changed outside the app.
    let mut silent = use_signal(|| false);
    use_future(move || async move {
        while PHONE {
            let asked = store()
                .lock()
                .is_ok_and(|store| crate::prefs::Prefs::load(store.data_dir()).rem_asked);
            silent.set(asked && !crate::notify::allowed());
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });

    rsx! {
        if method.is_some_and(|m| m.daily() || m.renewed()) {
            div { class: "card", "data-testid": "prevent-reminder",
                if method.is_some_and(Method::renewed) {
                    button {
                        class: "row",
                        "data-testid": "prevent-due",
                        aria_haspopup: "dialog",
                        onclick: move |_| on_pick.call(PlanField::Due),
                        b { "{t(&locale, due_key(method))}" }
                        span { class: "row-val", "{due}" }
                    }
                    p { class: "mu sm prevent-hint", "{t(&locale, \"prevent.date_hint\")}" }
                }
                button {
                    class: "row",
                    role: "switch",
                    "data-testid": "prevent-remind",
                    aria_checked: plan.remind,
                    onclick: move |_| save(Prevention { remind: !plan.remind, ..plan }),
                    div {
                        b { "{t(&locale, \"prevent.remind\")}" }
                        if method.is_some_and(Method::lasts_years) {
                            div { class: "mu sm", "{t(&locale, \"prevent.remind_ahead\")}" }
                        }
                    }
                    span { class: "sw", aria_hidden: "true" }
                }
                if plan.remind {
                    button {
                        class: "row",
                        "data-testid": "prevent-time",
                        aria_haspopup: "dialog",
                        onclick: move |_| on_pick.call(PlanField::Time),
                        b { "{t(&locale, \"prevent.time\")}" }
                        span { class: "row-val", "{time}" }
                    }
                    if silent() {
                        p { class: "err-text", role: "status", "data-testid": "prevent-silent",
                            "{t(&locale, \"prevent.notifications_off\")}"
                        }
                    }
                    p { class: "mu sm prevent-hint",
                        {t(&locale, if PHONE { "prevent.reminder_note" } else { "rem.pause_honest" })}
                    }
                }
            }
        }
    }
}

/// Today, while the user prevents a pregnancy. Does not need any entry.
#[component]
pub fn PreventCard(
    logs: Vec<DayLog>,
    aim: Aim,
    today: NaiveDate,
    locale: String,
    on_pill: Callback<()>,
    on_setup: Callback<()>,
    on_reminder: Callback<()>,
    on_pick_date: Callback<()>,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let plan = aim.prevention;
    let heading = t(&locale, "prevent.method");
    let Some(method) = plan.method else {
        return rsx! {
            div { class: "card", "data-testid": "prevent-card",
                div { class: "h", "{heading}" }
                button {
                    class: "btn-proto g prevent-button",
                    "data-testid": "prevent-choose",
                    onclick: move |_| on_setup.call(()),
                    "{t(&locale, \"prevent.choose\")}"
                }
            }
        };
    };
    let taken = logs.iter().any(|log| log.date == today && log.pill_taken());
    let overdue = plan.due.filter(|due| method.renewed() && *due < today);
    let is_due = method.renewed() && plan.due.is_some_and(|due| due <= today);
    // What the row says below the method, and at its end.
    let (sub, val) = if method.daily() {
        (None, plan.remind.then(|| plan.time.format("%H:%M").to_string()))
    } else if let Some(date) = overdue {
        let date = format_date(&locale, date, today);
        (Some(t(&locale, "prevent.overdue").replace("{date}", &date)), None)
    } else if method.renewed() {
        let name = t(&locale, due_key(Some(method)));
        match plan.due {
            None => (Some(name), Some(t(&locale, "prevent.no_date"))),
            Some(due) => {
                let date = format_date(&locale, due, today);
                let left = (due - today).num_days();
                // Nobody counts the days over years.
                if left <= 60 {
                    (Some(format!("{name}: {date}")), Some(relative_countdown(&locale, left)))
                } else {
                    (Some(name), Some(date))
                }
            }
        }
    } else {
        (None, None)
    };
    // Help appears only when there is a reason; otherwise it waits in Settings.
    let missed = plan.missed_yesterday(&logs, today);

    rsx! {
        div { class: "card", "data-testid": "prevent-card",
            div { class: "h", "{heading}" }
            div { class: "row",
                span { class: "ico", style: "--c:var(--ac);", ProtoIconSvg { icon: ProtoIcon::Bell } }
                div { class: "row-body",
                    b { "{t(&locale, method_key(method))}" }
                    if let Some(sub) = sub {
                        div { class: if overdue.is_some() { "sm err-text" } else { "mu sm" }, "{sub}" }
                    }
                }
                if let Some(val) = val {
                    button {
                        class: "row-val prevent-when",
                        "data-testid": "prevent-open",
                        aria_label: "{t(&locale, \"prevent.remind\")}: {val}",
                        onclick: move |_| on_reminder.call(()),
                        "{val}"
                        ProtoIconSvg { icon: ProtoIcon::Next }
                    }
                }
            }
            if method.daily() {
                button {
                    class: if taken { "btn-proto g prevent-button" } else { "btn-proto prevent-button" },
                    "data-testid": "prevent-taken",
                    "data-taken": "{taken}",
                    // A second tap takes it back.
                    onclick: move |_| on_pill.call(()),
                    if taken {
                        span { aria_hidden: "true", "✓ " }
                        "{t(&locale, \"prevent.taken_done\")}"
                    } else {
                        "{t(&locale, \"prevent.taken\")}"
                    }
                }
            }
            if overdue.is_some() {
                p { class: "sm purpose-text", "data-testid": "prevent-overdue", "{t(&locale, \"prevent.overdue_text\")}" }
            }
            if is_due {
                button {
                    class: "btn-proto prevent-button",
                    "data-testid": "prevent-renewed",
                    aria_haspopup: "dialog",
                    onclick: move |_| on_pick_date.call(()),
                    "{t(&locale, \"prevent.renewed\")}"
                }
            }
            if missed || overdue.is_some() {
                div { class: "prevent-links",
                    if missed {
                        Missed { locale: locale.clone() }
                    }
                    More { locale: locale.clone(), chapter: Some(EMERGENCY), on_open_story: on_open_story }
                }
            }
        }
    }
}

/// What to do after a forgotten pill: a link that opens a short text below itself.
#[component]
fn Missed(locale: String) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        button {
            r#type: "button",
            class: "ins-article",
            "data-testid": "prevent-missed",
            aria_expanded: open(),
            onclick: move |_| open.toggle(),
            "{t(&locale, \"prevent.missed\")}"
        }
        if open() {
            p { class: "sm prevent-more", role: "status", "{t(&locale, \"prevent.missed_text\")}" }
        }
    }
}

/// The article, below the texts that point to it.
#[component]
fn More(locale: String, chapter: Option<usize>, on_open_story: Callback<ArticleLink>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "ins-article",
            "data-testid": "prevent-article",
            onclick: move |_| on_open_story.call(ArticleLink { id: ARTICLE.into(), chapter }),
            "{t(&locale, \"prevent.more\")}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use menstrual_core::purpose::REMIND_AHEAD_DAYS;

    #[test]
    fn hidden_fertile_days_are_always_explained() {
        for method in Method::ALL {
            assert_eq!(hidden_note(method).is_none(), method.shows_fertile(), "{method:?}");
        }
    }

    #[test]
    fn the_text_names_the_weeks_of_the_reminder() {
        let weeks = (REMIND_AHEAD_DAYS / 7).to_string();
        for locale in crate::i18n::SUPPORTED_LOCALES.iter() {
            assert!(t(locale.code, "prevent.remind_ahead").contains(&weeks), "{}", locale.code);
        }
    }

    #[test]
    fn the_link_after_a_missed_pill_opens_the_chapter_on_emergency_contraception() {
        let article: serde_json::Value =
            serde_json::from_str(include_str!("../../content/learn/d03-contraception.json")).unwrap();
        let heading = &article["locales"]["en"]["sections"][EMERGENCY]["heading"];
        assert!(heading.as_str().unwrap().contains("emergency contraception"));
    }

    #[test]
    fn a_date_stands_in_the_overdue_text() {
        for locale in crate::i18n::SUPPORTED_LOCALES.iter() {
            assert!(t(locale.code, "prevent.overdue").contains("{date}"), "{}", locale.code);
        }
    }
}
