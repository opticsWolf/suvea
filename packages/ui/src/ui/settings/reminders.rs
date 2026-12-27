//! Prototype v3 Reminders sub-screen: notification switches, lead-days chips,
//! live lock-screen preview card, and an honest note: phones remind on their
//! own with a neutral text, computers only while Süvea is open.

use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::purpose::{Aim, Purpose};

use crate::i18n::{t, t_plural_small};
use crate::notify::PHONE;
use crate::store::Store;
use crate::theme::Appearance;
use crate::ui::prevent::{PlanPicker, PreventReminder};
use crate::ui::settings::{rem_prefs, save_prefs, SubScreenHeader};

/// Accessible name for a reminder lead-days chip, singular for 1 day.
pub(crate) fn lead_option_text(locale: &str, lead: u32) -> String {
    t_plural_small(
        locale,
        "rem.lead_option_one",
        "rem.lead_option_few",
        "rem.lead_option",
        lead as u64,
    )
}

/// Preview line shown inside the prototype lock-screen notification card.
pub(crate) fn preview_notification_text(locale: &str, details: bool, lead: u32) -> String {
    if !details {
        return t(locale, "rem.neutral");
    }
    t_plural_small(
        locale,
        "rem.preview_detail_one",
        "rem.preview_detail_few",
        "rem.preview_detail",
        lead as u64,
    )
}

/// Reminders sub-screen component.
#[component]
pub fn RemindersScreen(
    locale: Signal<String>,
    appearance: Signal<Appearance>,
    store: Signal<Arc<Mutex<Store>>>,
    /// Off with contraception that makes fertile days meaningless.
    show_fertile: bool,
    aim: Aim,
    today: NaiveDate,
    on_aim: Callback<Aim>,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    let loc = locale();
    let prefs_msg = use_signal(String::new);
    let (p0, f0, l0, d0) = rem_prefs(&store);
    let mut rem_period = use_signal(|| p0);
    let mut rem_fertile = use_signal(|| f0);
    let mut rem_lead = use_signal(|| l0);
    let mut rem_details = use_signal(|| d0);

    let lead_sub = lead_option_text(&loc, rem_lead());
    let preview_body = preview_notification_text(&loc, rem_details() && !PHONE, rem_lead());
    let err = prefs_msg();
    let mut plan_field = use_signal(|| None);

    rsx! {
        PlanPicker { locale: loc.clone(), aim: aim, today: today, open: plan_field, on_aim: on_aim }
        div { class: "an", "data-testid": "reminders-screen",
            SubScreenHeader {
                title: t(&loc, "rem.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }

            if !err.is_empty() {
                p { class: "err-text", role: "alert", "{err}" }
            }

            // During a pregnancy and until the period is back.
            if aim.paused() {
                div { class: "card", "data-testid": "rem-paused",
                    p { class: "mu", style: "margin:0;", "{t(&loc, \"pregnant.paused\")}" }
                }
            }

            if aim.purpose == Purpose::Prevent {
                PreventReminder {
                    locale: loc.clone(),
                    store: store,
                    aim: aim,
                    today: today,
                    on_aim: on_aim,
                    on_pick: move |field| plan_field.set(Some(field)),
                }
            }

            // Switch rows
            div { class: "card",
                button {
                    class: "row",
                    role: "switch",
                    "data-testid": "rem-period",
                    aria_checked: rem_period(),
                    onclick: move |_| {
                        let next = !rem_period();
                        rem_period.set(next);
                        save_prefs(&locale, &appearance, next, rem_fertile(), rem_lead(), rem_details(), &store, prefs_msg);
                    },
                    div {
                        b { "{t(&loc, \"rem.before_period\")}" }
                        div { class: "mu sm", "{lead_sub}" }
                    }
                    span { class: "sw", aria_hidden: "true" }
                }
                if show_fertile {
                    button {
                        class: "row",
                        role: "switch",
                        "data-testid": "rem-fertile",
                        aria_checked: rem_fertile(),
                        onclick: move |_| {
                            let next = !rem_fertile();
                            rem_fertile.set(next);
                            save_prefs(&locale, &appearance, rem_period(), next, rem_lead(), rem_details(), &store, prefs_msg);
                        },
                        div {
                            b { "{t(&loc, \"rem.before_fertile\")}" }
                        }
                        span { class: "sw", aria_hidden: "true" }
                    }
                }
                // A phone keeps the text outside the encrypted entries.
                if !PHONE {
                    button {
                        class: "row",
                        role: "switch",
                        "data-testid": "rem-details",
                        aria_checked: rem_details(),
                        onclick: move |_| {
                            let next = !rem_details();
                            rem_details.set(next);
                            save_prefs(&locale, &appearance, rem_period(), rem_fertile(), rem_lead(), next, &store, prefs_msg);
                        },
                        div {
                            b { "{t(&loc, \"rem.details\")}" }
                            div { class: "mu sm", "{t(&loc, \"rem.details_sub\")}" }
                        }
                        span { class: "sw", aria_hidden: "true" }
                    }
                }
            }

            // Lead-days chips
            div { class: "card",
                div { class: "h", "{t(&loc, \"rem.lead\")}" }
                div { class: "chips", style: "margin-top:10px;", role: "group", aria_label: "{t(&loc, \"rem.lead\")}",
                    for lead in [1u32, 2, 3, 5, 7] {
                        button {
                            key: "{lead}",
                            "data-testid": "rem-lead-{lead}",
                            aria_label: "{lead_option_text(&loc, lead)}",
                            aria_pressed: rem_lead() == lead,
                            onclick: move |_| {
                                rem_lead.set(lead);
                                save_prefs(&locale, &appearance, rem_period(), rem_fertile(), lead, rem_details(), &store, prefs_msg);
                            },
                            "{lead}"
                        }
                    }
                }
            }

            // Prototype v3 lock-screen notification preview card
            div { class: "card rem-preview", "data-testid": "rem-preview",
                div { class: "rem-clock", aria_hidden: "true", "09:41" }
                div { class: "rem-banner",
                    b { "Süvea" }
                    div { "{preview_body}" }
                }
            }

            p { class: "mu", style: "margin:4px 4px 0;",
                {t(&loc, if PHONE { "rem.phone_honest" } else { "rem.pause_honest" })}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_aria_label_uses_singular_for_one_day() {
        assert_eq!(lead_option_text("en", 1), "1 day ahead");
        assert_eq!(lead_option_text("en", 2), "2 days ahead");
        assert_eq!(lead_option_text("de", 1), "1 Tag vorher");
        assert_eq!(lead_option_text("de", 2), "2 Tage vorher");
    }

    #[test]
    fn preview_hides_cycle_details_unless_enabled() {
        assert_eq!(preview_notification_text("en", false, 2), "You have a reminder.");
        assert_eq!(preview_notification_text("de", false, 2), "Du hast eine Erinnerung.");
        assert!(preview_notification_text("en", true, 2).contains("2"));
        assert!(preview_notification_text("de", true, 1).contains("morgen"));
    }
}
