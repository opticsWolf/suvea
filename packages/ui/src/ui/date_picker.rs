//! Süvea's own calendar for choosing one day. The one of the system has
//! other colours and follows the language of the phone, not of the app.

use chrono::{Datelike, Days, Months, NaiveDate};
use dioxus::html::Key;
use dioxus::prelude::*;

use crate::i18n::{format_date, t};
use crate::ui::calendar::{days_in_month, month_name_key, weekday_short_keys};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};

/// The first day that can be chosen.
fn earliest() -> NaiveDate {
    NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()
}

/// Where a key moves the focus from `day`; `None` for other keys. Never
/// outside the days that can be chosen.
fn moved(day: NaiveDate, key: &Key, (first, last): (NaiveDate, NaiveDate)) -> Option<NaiveDate> {
    let to = match key {
        Key::ArrowLeft => day.checked_sub_days(Days::new(1)),
        Key::ArrowRight => day.checked_add_days(Days::new(1)),
        Key::ArrowUp => day.checked_sub_days(Days::new(7)),
        Key::ArrowDown => day.checked_add_days(Days::new(7)),
        Key::PageUp => day.checked_sub_months(Months::new(1)),
        Key::PageDown => day.checked_add_months(Months::new(1)),
        _ => return None,
    };
    Some(to.unwrap_or(day).clamp(first, last))
}

/// A sheet with one month at a time. A tap on a day chooses it: a past one, or
/// with `years_ahead` one from today on. Several years get a row to jump.
/// `range` names the first and last day instead.
#[component]
pub fn DatePicker(
    locale: String,
    title: String,
    today: NaiveDate,
    value: Option<NaiveDate>,
    #[props(default)] years_ahead: u32,
    #[props(default)] range: Option<(NaiveDate, NaiveDate)>,
    on_pick: Callback<NaiveDate>,
    on_close: Callback<()>,
) -> Element {
    let range @ (from, until) = if let Some(range) = range {
        range
    } else if years_ahead == 0 {
        (earliest(), today)
    } else {
        (today, today.checked_add_months(Months::new(12 * years_ahead)).unwrap_or(today))
    };
    // The day the arrow keys start from; its month is on show.
    let mut cursor = use_signal(|| value.unwrap_or(today).clamp(from, until));
    // Set when a key moved it: only then the focus goes along.
    let mut by_key = use_signal(|| true);
    use_effect(|| {
        crate::focus::open_dialog("[data-testid=\"date-picker\"]");
    });
    use_drop(crate::focus::close_dialog);
    use_effect(move || {
        let day = cursor();
        if *by_key.peek() {
            crate::focus::focus_selector(&format!("[data-testid=\"day-{day}\"]"));
        }
    });

    let at = cursor();
    let (year, month) = (at.year(), at.month());
    let first = at.with_day(1).unwrap();
    let column = first.weekday().num_days_from_monday() + 1;
    let is_first = first <= from;
    let is_last = (year, month) == (until.year(), until.month());
    let mut turn = move |months: i32| {
        let day = cursor();
        let step = Months::new(months.unsigned_abs());
        let to = if months < 0 { day.checked_sub_months(step) } else { day.checked_add_months(step) };
        by_key.set(false);
        cursor.set(to.unwrap_or(day).clamp(from, until));
    };

    rsx! {
        div { class: "scrim", onclick: move |_| on_close.call(()) }
        div {
            class: "sheet-wrap",
            onkeydown: move |ev: KeyboardEvent| {
                if ev.key() == Key::Escape {
                    ev.stop_propagation();
                    on_close.call(());
                } else if let Some(day) = moved(cursor(), &ev.key(), range) {
                    ev.prevent_default();
                    by_key.set(true);
                    cursor.set(day);
                }
            },
            div {
                class: "sheet",
                "data-testid": "date-picker",
                role: "dialog",
                aria_modal: true,
                aria_label: "{title}",
                tabindex: "-1",
                div { class: "grab", aria_hidden: "true" }
                div { class: "cal-head",
                    div { class: "h", role: "status", "data-testid": "date-month",
                        "{t(&locale, month_name_key(month))} {year}"
                    }
                    div { class: "cal-nav-group",
                        button {
                            class: "rb",
                            "data-testid": "date-prev",
                            aria_label: "{t(&locale, \"cal.prev_month\")}",
                            disabled: is_first,
                            onclick: move |_| turn(-1),
                            ProtoIconSvg { icon: ProtoIcon::Back }
                        }
                        button {
                            class: "rb",
                            "data-testid": "date-next",
                            aria_label: "{t(&locale, \"cal.next_month\")}",
                            disabled: is_last,
                            onclick: move |_| turn(1),
                            ProtoIconSvg { icon: ProtoIcon::Next }
                        }
                        button {
                            class: "rb",
                            "data-testid": "date-close",
                            aria_label: "{t(&locale, \"a11y.close\")}",
                            onclick: move |_| on_close.call(()),
                            ProtoIconSvg { icon: ProtoIcon::X }
                        }
                    }
                }
                if years_ahead > 1 {
                    div { class: "chips date-years",
                        for n in from.year()..=until.year() {
                            button {
                                key: "{n}",
                                r#type: "button",
                                "data-testid": "date-year-{n}",
                                aria_pressed: n == year,
                                onclick: move |_| turn(12 * (n - year)),
                                "{n}"
                            }
                        }
                    }
                }
                div { class: "cal pick",
                    for key in weekday_short_keys() {
                        small { key: "{key}", "{t(&locale, key)}" }
                    }
                    for day in (1..=days_in_month(year, month)).filter_map(|n| first.with_day(n)) {
                        button {
                            key: "{day}",
                            "data-testid": "day-{day}",
                            style: if day == first { "grid-column:{column};" } else { "" },
                            class: if value == Some(day) { "on" } else if day == today { "now" } else { "" },
                            disabled: day < from || day > until,
                            tabindex: if day == at { "0" } else { "-1" },
                            aria_label: "{format_date(&locale, day, today)}",
                            aria_pressed: value == Some(day),
                            aria_current: (day == today).then_some("date"),
                            onclick: move |_| on_pick.call(day),
                            "{day.day()}"
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn keys_move_by_day_week_and_month() {
        let past = (earliest(), d(2026, 12, 26));
        assert_eq!(moved(d(2026, 12, 1), &Key::ArrowLeft, past), Some(d(2026, 11, 30)));
        assert_eq!(moved(d(2026, 12, 1), &Key::ArrowDown, past), Some(d(2026, 12, 8)));
        assert_eq!(moved(d(2026, 3, 31), &Key::PageUp, past), Some(d(2026, 2, 28)));
        assert_eq!(moved(d(2026, 3, 31), &Key::Enter, past), None);
    }

    #[test]
    fn keys_stay_within_the_days_that_can_be_chosen() {
        let today = d(2026, 12, 26);
        for key in [Key::ArrowRight, Key::ArrowDown, Key::PageDown] {
            assert_eq!(moved(today, &key, (earliest(), today)), Some(today));
        }
        assert_eq!(moved(earliest(), &Key::ArrowUp, (earliest(), today)), Some(earliest()));
        assert_eq!(moved(today, &Key::ArrowUp, (today, d(2027, 12, 26))), Some(today));
    }
}
