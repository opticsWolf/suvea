//! Usual cycle and period length, set with a minus and a plus button each.
//! Used on First Start and in the forecast details of the calendar.

use std::ops::RangeInclusive;

use dioxus::prelude::*;

use menstrual_core::predictions::{
    Typical, CYCLE_LENGTH_CHOICES, DEFAULT_CYCLE_LENGTH_DAYS, DEFAULT_PERIOD_LENGTH_DAYS,
    PERIOD_LENGTH_CHOICES,
};

use crate::i18n::{day_unit, t};

/// The value next to `days`, kept inside the choices.
fn stepped(days: u32, up: bool, choices: &RangeInclusive<u32>) -> u32 {
    let next = if up { days + 1 } else { days.saturating_sub(1) };
    next.clamp(*choices.start(), *choices.end())
}

#[component]
pub fn TypicalFields(locale: String, value: Typical, on_change: Callback<Typical>) -> Element {
    rsx! {
        DaysField {
            locale: locale.clone(),
            id: "typical-cycle",
            label: t(&locale, "typical.cycle"),
            hint: t(&locale, "typical.cycle_hint"),
            days: value.cycle_days,
            default: DEFAULT_CYCLE_LENGTH_DAYS,
            choices: CYCLE_LENGTH_CHOICES,
            on_days: move |d| on_change.call(Typical { cycle_days: Some(d), ..value }),
        }
        DaysField {
            locale: locale.clone(),
            id: "typical-period",
            label: t(&locale, "typical.period"),
            hint: t(&locale, "typical.period_hint"),
            days: value.period_days,
            default: DEFAULT_PERIOD_LENGTH_DAYS,
            choices: PERIOD_LENGTH_CHOICES,
            on_days: move |d| on_change.call(Typical { period_days: Some(d), ..value }),
        }
    }
}

#[component]
fn DaysField(
    locale: String,
    id: &'static str,
    label: String,
    hint: String,
    days: Option<u32>,
    default: u32,
    choices: RangeInclusive<u32>,
    on_days: Callback<u32>,
) -> Element {
    let shown = days.unwrap_or(default);
    let (less, more) = (stepped(shown, false, &choices), stepped(shown, true, &choices));
    let unit = day_unit(&locale, shown as f64);
    rsx! {
        div { class: "typ", role: "group", aria_label: "{label}", "data-testid": "{id}",
            div { class: "typ-text",
                b { "{label}" }
                span { class: "mu sm", "{hint}" }
            }
            div { class: "typ-set",
                button {
                    r#type: "button",
                    "data-testid": "{id}-less",
                    aria_label: t(&locale, "typical.less"),
                    disabled: less == shown,
                    onclick: move |_| on_days.call(less),
                    "−"
                }
                // Pale until it is the user's own value.
                span { class: if days.is_some() { "typ-days own" } else { "typ-days" }, role: "status",
                    b { "{shown}" }
                    " {unit}"
                }
                button {
                    r#type: "button",
                    "data-testid": "{id}-more",
                    aria_label: t(&locale, "typical.more"),
                    disabled: more == shown,
                    onclick: move |_| on_days.call(more),
                    "+"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_at_the_ends_of_the_choices() {
        assert_eq!(stepped(28, true, &CYCLE_LENGTH_CHOICES), 29);
        assert_eq!(stepped(60, true, &CYCLE_LENGTH_CHOICES), 60);
        assert_eq!(stepped(1, false, &PERIOD_LENGTH_CHOICES), 1);
    }
}
