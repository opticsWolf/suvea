//! Süvea's own sheet for choosing a time, like the one for a day
//! ([`crate::ui::date_picker`]): tap an hour and a minute, then take it.

use chrono::{NaiveTime, Timelike};
use dioxus::html::Key;
use dioxus::prelude::*;

use crate::i18n::t;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};

/// Minutes between two choices; a reminder needs nothing finer.
const STEP: u32 = 5;
/// Fields in a row, also the way of the up and down keys.
const COLUMNS: i64 = 6;

/// Where a key moves the choice at `index` of `count` fields; `None` for other
/// keys and beyond the first and last field.
fn moved(index: u32, key: &Key, count: u32) -> Option<u32> {
    let by = match key {
        Key::ArrowLeft => -1,
        Key::ArrowRight => 1,
        Key::ArrowUp => -COLUMNS,
        Key::ArrowDown => COLUMNS,
        _ => return None,
    };
    u32::try_from(i64::from(index) + by).ok().filter(|to| *to < count)
}

/// Hours or minutes: one field for every `step`, as a group with one choice.
#[component]
fn Group(id: &'static str, label: String, value: u32, end: u32, step: u32, on_pick: Callback<u32>) -> Element {
    // The group stays reachable by Tab if no field has exactly this value.
    let at = value / step;
    rsx! {
        div { class: "lab lab-sub", aria_hidden: "true", "{label}" }
        div {
            class: "cal pick pick-time",
            role: "radiogroup",
            aria_label: "{label}",
            onkeydown: move |ev: KeyboardEvent| {
                if let Some(to) = moved(at, &ev.key(), end / step) {
                    ev.prevent_default();
                    on_pick.call(to * step);
                    crate::focus::focus_selector(&format!("[data-testid=\"{id}-{}\"]", to * step));
                }
            },
            for n in (0..end).step_by(step as usize) {
                button {
                    key: "{n}",
                    r#type: "button",
                    role: "radio",
                    "data-testid": "{id}-{n}",
                    class: if n == value { "on" } else { "" },
                    aria_checked: n == value,
                    tabindex: if n / step == at { "0" } else { "-1" },
                    onclick: move |_| on_pick.call(n),
                    "{n:02}"
                }
            }
        }
    }
}

#[component]
pub fn TimePicker(
    locale: String,
    title: String,
    value: NaiveTime,
    on_pick: Callback<NaiveTime>,
    on_close: Callback<()>,
) -> Element {
    let mut time = use_signal(|| value);
    use_effect(|| {
        crate::focus::open_dialog("[data-testid=\"time-picker\"]");
    });
    use_drop(crate::focus::close_dialog);
    let now = time();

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
                "data-testid": "time-picker",
                role: "dialog",
                aria_modal: true,
                aria_label: "{title}",
                tabindex: "-1",
                div { class: "grab", aria_hidden: "true" }
                div { class: "cal-head",
                    div {
                        div { class: "mu sm", "{title}" }
                        div { class: "hi time-now", role: "status", "data-testid": "time-now",
                            {now.format("%H:%M").to_string()}
                        }
                    }
                    button {
                        class: "rb",
                        "data-testid": "time-close",
                        aria_label: "{t(&locale, \"a11y.close\")}",
                        onclick: move |_| on_close.call(()),
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }
                Group {
                    id: "hour",
                    label: t(&locale, "time.hour"),
                    value: now.hour(),
                    end: 24,
                    step: 1,
                    on_pick: move |hour| time.set(now.with_hour(hour).unwrap_or(now)),
                }
                Group {
                    id: "minute",
                    label: t(&locale, "time.minute"),
                    value: now.minute(),
                    end: 60,
                    step: STEP,
                    on_pick: move |minute| time.set(now.with_minute(minute).unwrap_or(now)),
                }
                button {
                    class: "btn-proto time-done",
                    "data-testid": "time-done",
                    onclick: move |_| on_pick.call(time()),
                    "{t(&locale, \"time.done\")}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_within_the_fields() {
        assert_eq!(moved(20, &Key::ArrowLeft, 24), Some(19));
        assert_eq!(moved(20, &Key::ArrowUp, 24), Some(14));
        assert_eq!(moved(20, &Key::ArrowDown, 24), None);
        assert_eq!(moved(0, &Key::ArrowLeft, 24), None);
        assert_eq!(moved(5, &Key::ArrowDown, 12), Some(11));
        assert_eq!(moved(5, &Key::Enter, 12), None);
    }
}
