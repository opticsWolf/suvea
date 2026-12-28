//! Prototype v3 Calendar screen with joined pill ranges, dashed expected
//! periods, fertile window tints, `✦` estimated ovulation marker, logged dots,
//! month swipe/button/keyboard navigation, future-day explanations, and the
//! complete forecast details migrated from the former Forecast tab.
//!
//! For the current cycle, Calendar shares [`cycle_ring_state`] with the Today
//! ring so ring phases and calendar pills always agree (with observed bleeding
//! winning over any estimate, and nothing predictive shown while late/paused).

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use dioxus::prelude::*;

use menstrual_core::model::DayLog;
use menstrual_core::predictions::{
    Confidence, period_starts, CyclePhase, CycleRingState,
    ForecastMethod, ForecastSpan, SpanKind, Typical,
};

use crate::i18n::{format_date, t};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::shell::{is_log_empty, PageHeader};
use crate::ui::typical::TypicalFields;
use menstrual_core::purpose::Aim;
use menstrual_core::symptom::Symptom;
use crate::views::{
    confidence_reason, fertile_display, fertile_missing_note, forecast_for, from_test_display, mean_cycle_display,
    next_period_display, outlook_for, ovulation_display, ovulation_missing_note,
    period_length_display, ring_for, ConfidenceTag,
};

/// Joined pill category for a calendar day cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalPill {
    None,
    /// Observed logged bleeding day (solid `--p` pill).
    Period,
    /// Bleeding in or after a pregnancy, which is not a period (grey pill).
    Bleeding,
    /// Predicted upcoming period day (dashed striped `--p` pill).
    Expected,
    /// Estimated fertile window day (soft `--o` tint pill).
    Fertile,
}

/// The months one can scroll to: January 2000 to December 2099.
const FIRST_YEAR: i32 = 2000;
const MONTHS: i32 = 1200;

/// Months drawn on each side of the one on show, so that a quick swipe never
/// runs into an empty page.
const NEIGHBOURS: i32 = 2;

/// Place of a date's month in the row of months.
fn month_index(date: NaiveDate) -> i32 {
    ((date.year() - FIRST_YEAR) * 12 + date.month0() as i32).clamp(0, MONTHS - 1)
}

/// First day of the month at `index`.
fn month_at(index: i32) -> NaiveDate {
    let index = index.clamp(0, MONTHS - 1);
    NaiveDate::from_ymd_opt(FIRST_YEAR + index / 12, index as u32 % 12 + 1, 1).unwrap()
}

/// The months lie side by side in one row that follows the finger or mouse and
/// glides to a full month on release. Only those near the one on show are drawn.
/// The script reports that month and keeps the height in step with its weeks.
const MONTHS_SCRIPT: &str = r#"
const track = document.querySelector('.cal-track');
if (!track) return;
const row = track.firstElementChild;
// Not rounded: over hundreds of months a fraction of a pixel adds up.
const measure = () => parseFloat(getComputedStyle(row).width);
let width = measure();
const step = () => width + 16;
const still = () => !!document.querySelector('.animations-paused')
  || matchMedia('(prefers-reduced-motion: reduce)').matches;
let shown = __START__, goal = null, settle, drag = null, gliding = 0;
const place = () => { track.scrollLeft = shown * step(); };
const fit = () => {
  const at = track.scrollLeft / step(), low = Math.floor(at + 0.001);
  const tall = (i) => row.querySelector(`[data-month="${i}"]`)?.getBoundingClientRect().height;
  const a = tall(low), b = tall(low + 1);
  const h = a && b ? a + (b - a) * Math.max(0, at - low) : a || b;
  if (h) track.style.height = h + 'px';
};
// Only drawn months are stops, so moving further needs the stops off until the
// new ones are there.
const stops = (on) => { track.style.scrollSnapType = on ? '' : 'none'; };
const rest = () => {
  clearTimeout(settle);
  settle = setTimeout(() => { if (drag || gliding) return; goal = null; stops(true); fit(); }, 160);
};
const halt = () => { cancelAnimationFrame(gliding); gliding = 0; };
const glide = (to, time) => {
  halt();
  const from = track.scrollLeft, begun = performance.now();
  const frame = (now) => {
    const t = Math.min(1, Math.max(0, now - begun) / time);
    track.scrollLeft = from + (to - from) * t * (2 - t);
    gliding = t < 1 ? requestAnimationFrame(frame) : 0;
  };
  gliding = requestAnimationFrame(frame);
};
const go = (to, time) => {
  stops(false);
  rest();
  goal = Math.max(0, Math.min(__COUNT__ - 1, to));
  if (time && !still()) glide(goal * step(), time);
  else { halt(); track.scrollLeft = goal * step(); }
};
track.suveaStep = (by) => go((goal ?? shown) + by, 246);
// Far away months are not drawn, so a long way back is a jump.
track.suveaGo = (to) => go(to, Math.abs(to - shown) > 2 ? 0 : 246);
place();
fit();
track.addEventListener('scroll', () => {
  if (resized()) return;
  const now = Math.round(track.scrollLeft / step());
  if (now !== shown) { shown = now; dioxus.send(now); }
  fit();
  rest();
}, { passive: true });
// In a new width the same position is another month, so go back to the one shown.
const resized = () => {
  const now = measure();
  if (!now || now === width) return false;
  width = now;
  place();
  return true;
};
const sizes = new ResizeObserver(() => { resized(); fit(); });
const watch = () => { for (const month of row.children) sizes.observe(month); fit(); };
new MutationObserver(watch).observe(row, { childList: true });
watch();
track.addEventListener('keydown', (e) => {
  const by = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
  if (!by) return;
  e.preventDefault();
  // The day in focus moves out of view with its month.
  track.focus({ preventScroll: true });
  track.suveaStep(by);
});
track.addEventListener('pointerdown', (e) => {
  if (e.button !== 0 || drag) return;
  // A touch also catches a month that is still gliding.
  drag = { id: e.pointerId, x: e.clientX, y: e.clientY, left: track.scrollLeft, from: goal ?? shown, moved: !!gliding, last: [e.clientX, e.timeStamp], speed: 0 };
  if (gliding) halt();
});
track.addEventListener('pointermove', (e) => {
  if (!drag || e.pointerId !== drag.id) return;
  const dx = e.clientX - drag.x;
  if (!drag.moved) {
    if (Math.abs(dx) < 6 || Math.abs(dx) < Math.abs(e.clientY - drag.y)) return;
    drag.moved = true;
  }
  if (!track.hasPointerCapture(e.pointerId)) { track.setPointerCapture(e.pointerId); stops(false); }
  const [x, time] = drag.last;
  if (e.timeStamp > time) { drag.speed = (e.clientX - x) / (e.timeStamp - time); drag.last = [e.clientX, e.timeStamp]; }
  track.scrollLeft = drag.left - dx;
});
const drop = (e) => {
  if (!drag || e.pointerId !== drag.id) return;
  const { moved, x, from, speed, last } = drag, dx = e.clientX - x;
  drag = null;
  if (!moved) return;
  // Far enough, or a short quick flick in the same direction.
  const flick = Math.abs(dx) > 15 && e.timeStamp - last[1] < 80 && speed * Math.sign(dx) > 0.3;
  go(e.type === 'pointerup' && (Math.abs(dx) > 50 || flick) ? from - Math.sign(dx) : from, 374);
  // The click that ends the movement is not meant for a day.
  const swallow = (c) => { c.stopPropagation(); c.preventDefault(); };
  track.addEventListener('click', swallow, { capture: true, once: true });
  setTimeout(() => track.removeEventListener('click', swallow, true), 60);
};
track.addEventListener('pointerup', drop);
track.addEventListener('pointercancel', drop);
await new Promise(() => {});
"#;

/// Scrolls the row of months, `call` being one of the functions the script
/// leaves on it.
fn scroll_months(call: &str) {
    let _ = dioxus::document::eval(&format!("document.querySelector('.cal-track')?.{call}"));
}

/// Number of days in `(year, month)`.
pub(crate) fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    (NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - Duration::days(1)).day()
}

/// Determine the pill type, ovulation flag, logged dot and strength for `date`.
///
/// Uses the same [`CycleRingState`] source as the Today ring for the current
/// cycle (so ring and calendar never disagree) plus the [`ForecastSpan`]s of the
/// following cycles, which get weaker with time. Observed bleeding always wins;
/// late and paused states paint no predictive days.
pub(crate) fn classify_day(
    date: NaiveDate,
    log: Option<&DayLog>,
    outlook: &[ForecastSpan],
    ring: &CycleRingState,
) -> (CalPill, bool, bool, f64) {
    let bleeding = log.map(|l| l.bleeding).unwrap_or(false);
    let logged = log.map(|l| !is_log_empty(l)).unwrap_or(false);

    // Check current-cycle phase & ovulation from the shared ring model when on time.
    let mut current_cycle_pill = CalPill::None;
    let mut current_cycle_ov = false;
    if let CycleRingState::Active(cycle) = ring {
        if cycle.days_late == 0 {
            let offset = (date - cycle.cycle_start).num_days();
            if offset >= 0 && (offset as u32) < cycle.ring_days {
                let cday = (offset as u32) + 1;
                let (phase, estimated) = cycle.phase_for_day(cday);
                current_cycle_pill = match phase {
                    CyclePhase::Period if estimated => CalPill::Expected,
                    CyclePhase::Fertile => CalPill::Fertile,
                    _ => CalPill::None,
                };
                current_cycle_ov = cycle.ovulation_day == Some(cday);
            }
        }
    }

    let forecast_ov = outlook.iter().find(|s| s.ovulation == Some(date));
    let ov = current_cycle_ov || forecast_ov.is_some();
    let expected = |kind| outlook.iter().find(|s| s.kind == kind && (s.from..=s.to).contains(&date));

    let (pill, strength) = if bleeding {
        // Observed bleeding always wins over any estimate.
        let period = log.is_some_and(DayLog::is_period);
        (if period { CalPill::Period } else { CalPill::Bleeding }, 1.0)
    } else if current_cycle_pill != CalPill::None {
        (current_cycle_pill, 1.0)
    } else if let Some(s) = expected(SpanKind::Period) {
        (CalPill::Expected, s.strength)
    } else if let Some(s) = expected(SpanKind::Fertile) {
        (CalPill::Fertile, s.strength)
    } else {
        (CalPill::None, forecast_ov.filter(|_| !current_cycle_ov).map_or(1.0, |s| s.strength))
    };
    (pill, ov, logged, strength)
}

/// Explain a future day tap (future days cannot be logged).
pub(crate) fn future_day_explanation(
    locale: &str,
    date: NaiveDate,
    today: NaiveDate,
    pill: CalPill,
    is_ovulation: bool,
) -> String {
    let d = format_date(locale, date, today);
    let what = if pill == CalPill::Expected {
        t(locale, "cal.future.expected")
    } else if is_ovulation {
        t(locale, "cal.future.ovulation")
    } else if pill == CalPill::Fertile {
        t(locale, "cal.future.fertile")
    } else {
        t(locale, "cal.future.plain")
    };
    t(locale, "cal.future.msg")
        .replace("{date}", &d)
        .replace("{what}", &what)
}

pub(crate) fn month_name_key(month: u32) -> &'static str {
    match month {
        1 => "month.january",
        2 => "month.feb",
        3 => "month.march",
        4 => "month.april",
        5 => "month.may",
        6 => "month.june",
        7 => "month.july",
        8 => "month.aug",
        9 => "month.sept",
        10 => "month.oct",
        11 => "month.nov",
        12 => "month.dec",
        _ => "month.january",
    }
}

pub(crate) fn weekday_short_keys() -> [&'static str; 7] {
    [
        "wd.mo", "wd.tue", "wd.wed", "wd.thu", "wd.fri", "wd.sat", "wd.su",
    ]
}

/// Everything one day of the grid shows.
pub(crate) struct DayCellModel {
    pub(crate) date: NaiveDate,
    pub(crate) day_num: u32,
    pub(crate) classes: String,
    /// Column of the first day of the month, and how far an estimate has faded.
    pub(crate) style: String,
    /// Days the picture behind this day covers: its pill, or 1 for today.
    pub(crate) run: u32,
    /// Places in the picture with an entry, and whether it is only the pill.
    pub(crate) dots: Vec<(u32, bool)>,
    /// Place of today in the picture.
    pub(crate) frame: Option<u32>,
    pub(crate) aria: String,
    pub(crate) is_future: bool,
    pub(crate) pill: CalPill,
    pub(crate) is_ov: bool,
}

/// Whether nothing but the pill was entered. It comes every day, so its dot is
/// hollow and the days with other entries still stand out.
fn only_pill(log: &DayLog) -> bool {
    let mut rest = log.clone();
    rest.symptoms.retain(|s| !matches!(s, Symptom::PillOnTime | Symptom::PillLate));
    log.pill_taken() && is_log_empty(&rest)
}

/// The days of the month that starts at `anchor`.
pub(crate) fn month_cells(
    anchor: NaiveDate,
    today: NaiveDate,
    locale: &str,
    log_by_date: &BTreeMap<NaiveDate, &DayLog>,
    outlook: &[ForecastSpan],
    ring: &CycleRingState,
) -> Vec<DayCellModel> {
    let n_days = days_in_month(anchor.year(), anchor.month());
    let first_offset = anchor.weekday().num_days_from_monday();

    let mut cells = Vec::with_capacity(n_days as usize);
    for d in 1..=n_days {
        let date = NaiveDate::from_ymd_opt(anchor.year(), anchor.month(), d).unwrap();
        let (pill, is_ov, logged, strength) =
            classify_day(date, log_by_date.get(&date).copied(), outlook, ring);
        let weekday_idx = (first_offset + d - 1) % 7;

        let prev_pill = if d == 1 {
            CalPill::None
        } else {
            let pd = date - Duration::days(1);
            classify_day(pd, log_by_date.get(&pd).copied(), outlook, ring).0
        };

        let is_st = pill != CalPill::None && (weekday_idx == 0 || d == 1 || prev_pill != pill);
        // The first day of a pill draws it for all days up to the end of the
        // week or month, so that stripes and edges run through.
        let is_today = date == today;
        let run = if is_st {
            (d..=n_days.min(d + 6 - weekday_idx))
                .take_while(|&n| {
                    let nd = date + Duration::days((n - d) as i64);
                    classify_day(nd, log_by_date.get(&nd).copied(), outlook, ring).0 == pill
                })
                .count() as u32
        } else {
            u32::from(is_today && pill == CalPill::None)
        };
        let dots = (0..run)
            .filter_map(|n| {
                let log = log_by_date.get(&(date + Duration::days(n as i64)))?;
                (!is_log_empty(log)).then(|| (n, only_pill(log)))
            })
            .collect();
        let frame = (0..run).find(|&n| date + Duration::days(n as i64) == today);
        let mut style = if d == 1 {
            format!("grid-column:{};", first_offset + 1)
        } else {
            String::new()
        };
        if strength < 1.0 {
            style += &format!("--fade:{strength:.2};");
        }
        let is_future = date > today;

        let mut cls = Vec::new();
        match pill {
            CalPill::Period => cls.push("p"),
            CalPill::Bleeding => cls.push("b"),
            CalPill::Expected => cls.push("x"),
            CalPill::Fertile => cls.push("o"),
            CalPill::None => {}
        }
        if is_ov { cls.push("ov"); }
        if is_today { cls.push("td"); }
        let log = log_by_date.get(&date);
        let pill_only = log.is_some_and(|l| only_pill(l));
        if logged { cls.push("lg"); }
        if pill_only { cls.push("pl"); }
        if is_future { cls.push("fut"); }

        let mut aria_parts = vec![format_date(locale, date, today)];
        match pill {
            CalPill::Period => aria_parts.push(t(locale, "legend.period")),
            CalPill::Bleeding => aria_parts.push(t(locale, "day.detail.bleeding")),
            CalPill::Expected => aria_parts.push(t(locale, "cal.legend.expected")),
            CalPill::Fertile => aria_parts.push(t(locale, "cal.legend.fertile_est")),
            CalPill::None => {}
        }
        if is_ov {
            aria_parts.push(t(locale, "cal.legend.ovulation_est"));
        }
        if logged && !pill_only {
            aria_parts.push(t(locale, "legend.logged"));
        }
        if log.is_some_and(|l| l.pill_taken()) {
            aria_parts.push(t(locale, "prevent.taken"));
        }
        if is_future {
            aria_parts.push(t(locale, "cal.future.aria"));
        }

        cells.push(DayCellModel {
            date,
            day_num: d,
            classes: cls.join(" "),
            style,
            run,
            dots,
            frame,
            aria: aria_parts.join(", "),
            is_future,
            pill,
            is_ov,
        });
    }
    cells
}

/// Pill, frame of today and dots as one picture. As separate elements the
/// browser rounds each to whole pixels, and dots sit off the middle of their gaps.
pub(crate) fn day_picture(cell: &DayCellModel) -> Element {
    let DayCellModel { date, run, pill, .. } = *cell;
    let middle = |n: u32| format!("{:.3}%", (2 * n + 1) as f64 * 50.0 / run as f64);
    let gaps = format!("url(#gaps-{date})");
    let stripes = pill == CalPill::Expected;
    let fill = if stripes { format!("fill:url(#stripes-{date})") } else { String::new() };
    rsx! {
        svg { class: "pill", style: "width:{run * 100}%", "aria-hidden": "true",
            mask { id: "gaps-{date}", mask_units: "userSpaceOnUse", x: "0", y: "0", width: "100%", height: "100%",
                rect { width: "100%", height: "100%", fill: "#fff" }
                for (n, _) in &cell.dots {
                    circle { class: "gap", cx: middle(*n) }
                }
            }
            if stripes {
                pattern {
                    id: "stripes-{date}",
                    width: "8",
                    height: "8",
                    pattern_units: "userSpaceOnUse",
                    pattern_transform: "rotate(45)",
                    rect { class: "stripe", width: "4", height: "8" }
                }
            }
            g { mask: "{gaps}",
                if pill != CalPill::None {
                    rect { class: "body", style: "{fill}" }
                }
                if let Some(n) = cell.frame {
                    rect {
                        class: "frame",
                        style: "x:calc({n as f64 * 100.0 / run as f64:.3}% + 4.25px);width:calc({100.0 / run as f64:.3}% - 8.5px)",
                    }
                }
            }
            for (n, pill_only) in &cell.dots {
                circle {
                    class: if cell.frame == Some(*n) { "dot now" } else { "dot" },
                    class: if *pill_only { "hollow" },
                    cx: middle(*n),
                }
            }
        }
    }
}

/// Calendar screen component.
#[component]
pub fn CalendarScreen(
    logs: Vec<DayLog>,
    typical: Typical,
    aim: Aim,
    today: NaiveDate,
    locale: String,
    demo_mode: bool,
    #[props(default = None)] selected_day: Option<NaiveDate>,
    on_settings: Callback<()>,
    on_open_day: Callback<NaiveDate>,
    on_future_toast: Callback<String>,
    on_typical: Callback<Typical>,
    on_load_demo: Callback<()>,
) -> Element {
    let this_month = month_index(today);
    let mut shown = use_signal(|| this_month);
    let anchor = month_at(shown());
    use_effect(move || {
        let mut months = dioxus::document::eval(
            &MONTHS_SCRIPT
                .replace("__START__", &shown.peek().to_string())
                .replace("__COUNT__", &MONTHS.to_string()),
        );
        spawn(async move {
            while let Ok(index) = months.recv::<i32>().await {
                shown.set(index);
            }
        });
    });

    let show_fertile = aim.shows_fertile();
    let forecast = forecast_for(&logs, &typical, today, &aim);
    let outlook = outlook_for(forecast.as_ref(), today, &aim);
    let ring_state = ring_for(&logs, &typical, today, &aim);
    // Bleeding in or after a pregnancy, now or in the past.
    let other_bleeding = logs.iter().any(|l| l.bleeding && !l.is_period());
    let pills = logs.iter().any(DayLog::pill_taken);
    let log_by_date: BTreeMap<NaiveDate, &DayLog> = logs.iter().map(|l| (l.date, l)).collect();

    let near = (shown() - NEIGHBOURS).max(0)..=(shown() + NEIGHBOURS).min(MONTHS - 1);
    let months: Vec<(i32, Vec<DayCellModel>)> = near
        .map(|i| {
            (i, month_cells(month_at(i), today, &locale, &log_by_date, &outlook, &ring_state))
        })
        .collect();

    let month_title = format!("{} {}", t(&locale, month_name_key(anchor.month())), anchor.year());
    let history_dates: Vec<String> = period_starts(&logs)
        .into_iter()
        .rev()
        .take(6)
        .map(|d| format_date(&locale, d, today))
        .collect();

    let active_forecast = forecast.as_ref().filter(|f| !f.stale);
    let is_stale = forecast.as_ref().map(|f| f.stale).unwrap_or(false);

    rsx! {
        div { class: "an",
            PageHeader {
                title: t(&locale, "nav.calendar"),
                subtitle: t(&locale, "cal.subtitle"),
                settings_label: t(&locale, "menu.settings"),
                on_settings: on_settings,
            }

            // Month grid card + Forecast / Past periods split into two columns
            // on wider viewports (`display: contents` below 40rem).
            div { class: "cal-layout",
                div { class: "cal-main",
                    // Month grid card: single non-wrapping header keeps `<` `>` and the
                    // grid in the exact same position on every month (including "September 2027").
                    div { class: "card",
                        div { class: "cal-head",
                            div { class: "h", "data-testid": "cal-month-title", "{month_title}" }
                            div { class: "cal-nav-group",
                                button {
                                    class: "rb",
                                    "data-testid": "cal-prev",
                                    aria_label: "{t(&locale, \"cal.prev_month\")}",
                                    title: "{t(&locale, \"cal.prev_month\")}",
                                    onclick: move |_| scroll_months("suveaStep(-1)"),
                                    ProtoIconSvg { icon: ProtoIcon::Back }
                                }
                                button {
                                    class: "rb",
                                    "data-testid": "cal-next",
                                    aria_label: "{t(&locale, \"cal.next_month\")}",
                                    title: "{t(&locale, \"cal.next_month\")}",
                                    onclick: move |_| scroll_months("suveaStep(1)"),
                                    ProtoIconSvg { icon: ProtoIcon::Next }
                                }
                            }
                        }

                        div { class: "cal cal-week", "data-testid": "cal-week",
                            for wd_key in weekday_short_keys() {
                                small { key: "{wd_key}", "{t(&locale, wd_key)}" }
                            }
                        }
                        div { class: "cal-track", tabindex: "-1",
                            div { class: "cal-row", style: "--count:{MONTHS};",
                                for (index, cells) in months {
                                    div {
                                        key: "{index}",
                                        class: "cal cal-month",
                                        style: "--at:{index};",
                                        "data-month": "{index}",
                                        "data-testid": if index == shown() { "cal-grid" },
                                        // Only the month on show takes focus and is read out.
                                        // The attribute counts whatever its value, so it has to be left out.
                                        inert: if index != shown() { "true" },
                                        for cell in cells {
                                            {
                                                let DayCellModel { date, is_future, pill, is_ov, .. } = cell;
                                                let is_sel = selected_day == Some(date);
                                                let cell_cls = if is_sel {
                                                    if cell.classes.is_empty() {
                                                        "sel".to_string()
                                                    } else {
                                                        format!("{} sel", cell.classes)
                                                    }
                                                } else {
                                                    cell.classes.clone()
                                                };
                                                let loc = locale.clone();
                                                rsx! {
                                                    button {
                                                        key: "{date}",
                                                        class: "{cell_cls}",
                                                        style: "{cell.style}",
                                                        "data-testid": "cal-day-{date}",
                                                        aria_label: "{cell.aria}",
                                                        aria_pressed: is_sel.then_some("true"),
                                                        onclick: move |_| {
                                                            if is_future {
                                                                let msg = future_day_explanation(&loc, date, today, pill, is_ov);
                                                                on_future_toast.call(msg);
                                                            } else {
                                                                on_open_day.call(date);
                                                            }
                                                        },
                                                        if cell.run > 0 {
                                                            {day_picture(&cell)}
                                                        } else if pill == CalPill::None {
                                                            i {}
                                                        }
                                                        "{cell.day_num}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Legend
                        div { class: "key", aria_label: "{t(&locale, \"cal.legend_aria\")}",
                            span { class: "key-item",
                                i { class: "key-swatch key-p", aria_hidden: "true" }
                                "{t(&locale, \"legend.period\")}"
                            }
                            if other_bleeding {
                                span { class: "key-item",
                                    i { class: "key-swatch key-b", aria_hidden: "true" }
                                    "{t(&locale, \"day.detail.bleeding\")}"
                                }
                            }
                            if !aim.paused() {
                                span { class: "key-item",
                                    i { class: "key-swatch key-x", aria_hidden: "true" }
                                    "{t(&locale, \"cal.legend.expected\")}"
                                }
                            }
                            if show_fertile && !aim.paused() {
                                span { class: "key-item",
                                    i { class: "key-swatch key-o", aria_hidden: "true" }
                                    "{t(&locale, \"cal.legend.fertile_est\")}"
                                }
                                span { class: "key-item",
                                    span { class: "key-ov", aria_hidden: "true", "✦" }
                                    "{t(&locale, \"cal.legend.ovulation_est\")}"
                                }
                            }
                            span { class: "key-item",
                                i { class: "key-lg", aria_hidden: "true" }
                                "{t(&locale, \"legend.logged\")}"
                            }
                            if pills {
                                span { class: "key-item",
                                    i { class: "key-lg key-pill", aria_hidden: "true" }
                                    "{t(&locale, \"prevent.taken\")}"
                                }
                            }
                        }

                        // Return-to-today button sits below the grid & legend so appearing/disappearing
                        // never shifts the prev/next arrows or the day grid.
                        if shown() != this_month {
                            div { class: "cal-today-row",
                                button {
                                    class: "cal-today-pill",
                                    "data-testid": "cal-today",
                                    onclick: move |_| scroll_months(&format!("suveaGo({this_month})")),
                                    "{t(&locale, \"today.back_to_today\")}"
                                }
                            }
                        }
                    }
                }

                div { class: "cal-side",
                    // Next period summary + full forecast details (migrated from former Forecast tab)
                    if let Some(f) = active_forecast {
                        {
                            let next_p = next_period_display(&locale, f, today);
                            let period_len = period_length_display(&locale, f);
                            let ov_txt = ovulation_display(&locale, f, today);
                            let ov_note = ovulation_missing_note(&locale, f);
                            let fert_txt = fertile_display(&locale, f, today);
                            let fert_note = fertile_missing_note(&locale, f);
                            let mean_txt = mean_cycle_display(&locale, f);
                            let method_key = match f.method {
                                ForecastMethod::ColdStart28Day => "forecast.method.cold",
                                ForecastMethod::StatedCycle => "forecast.method.stated",
                                ForecastMethod::RegularMean => "forecast.method.mean",
                                ForecastMethod::KnausOgino => "forecast.method.ogino",
                            };
                            rsx! {
                                div { class: "card",
                                    div { class: "h", "{t(&locale, \"period.next\")}" }
                                    div { class: "next-period",
                                        div {
                                            div { class: "mu sm", "{t(&locale, \"period.start\")}" }
                                            b { "{next_p}" }
                                        }
                                        div {
                                            div { class: "mu sm", "{t(&locale, \"forecast.period_length\")}" }
                                            b { "{period_len}" }
                                        }
                                    }
                                }

                                div { class: "card",
                                    div { class: "h", "{t(&locale, \"forecast.details\")}" }
                                    div { class: "mu", style: "margin-top:6px;",
                                        {from_test_display(&locale, f).unwrap_or_else(|| t(&locale, method_key))}
                                    }
                                    div { style: "margin-top:8px;font-size:.86rem;",
                                        ConfidenceTag { locale: locale.clone(), confidence: f.confidence }
                                        div { class: "mu sm", style: "margin-top:2px;", "{confidence_reason(&locale, f)}" }
                                    }
                                    div { class: "detail-list",
                                        if show_fertile {
                                            div { class: "detail-kv",
                                                span { class: "mu", "{t(&locale, \"ovulation\")}" }
                                                div { style: "text-align:right;",
                                                    div { class: "detail-kv-v", "{ov_txt}" }
                                                    if let Some(note) = ov_note {
                                                        div { class: "mu sm", "{note}" }
                                                    }
                                                }
                                            }
                                            div { class: "detail-kv",
                                                span { class: "mu", "{t(&locale, \"fertile\")}" }
                                                div { style: "text-align:right;",
                                                    div { class: "detail-kv-v", "{fert_txt}" }
                                                    if let Some(note) = fert_note {
                                                        div { class: "mu sm", "{note}" }
                                                    }
                                                }
                                            }
                                        }
                                        div { class: "detail-kv",
                                            span { class: "mu", "{t(&locale, \"forecast.mean\")}" }
                                            span { class: "detail-kv-v", "{mean_txt}" }
                                        }
                                        div { class: "detail-kv",
                                            span { class: "mu", "{t(&locale, \"forecast.cycles_analyzed\")}" }
                                            span { class: "detail-kv-v", "{f.cycles_analyzed}" }
                                        }
                                        div { class: "detail-kv",
                                            span { class: "mu", "{t(&locale, \"forecast.period_starts\")}" }
                                            span { class: "detail-kv-v", "{f.period_starts_analyzed}" }
                                        }
                                    }
                                    // Until enough periods are logged, the named lengths count.
                                    if f.confidence == Confidence::Low {
                                        div { class: "typ-box",
                                            b { "{t(&locale, \"typical.title\")}" }
                                            TypicalFields { locale: locale.clone(), value: typical, on_change: on_typical }
                                        }
                                    }
                                    div { class: "mu sm", style: "margin-top:12px;",
                                        "{t(&locale, \"forecast.disclaimer\")}"
                                    }
                                }
                            }
                        }
                    } else if aim.paused() {
                        div { class: "card", "data-testid": "cal-paused",
                            p { class: "mu", style: "margin:0;", "{t(&locale, \"pregnant.paused\")}" }
                        }
                    } else {
                        div { class: "card",
                            div { class: "h", "{t(&locale, \"period.next\")}" }
                            p { class: "mu", style: "margin:6px 0 0;",
                                if is_stale {
                                    "{t(&locale, \"forecast.stale\")}"
                                } else {
                                    "{t(&locale, \"forecast.empty\")}"
                                }
                            }
                            if logs.is_empty() && !demo_mode {
                                div { style: "margin-top:12px;",
                                    button {
                                        class: "btn-proto g",
                                        onclick: move |_| on_load_demo.call(()),
                                        "{t(&locale, \"demo.load\")}"
                                    }
                                }
                            }
                        }
                    }

                    // Past periods card (from former Forecast tab)
                    div { class: "card",
                        div { class: "h", "{t(&locale, \"forecast.history\")}" }
                        if history_dates.is_empty() {
                            p { class: "mu", style: "margin:6px 0 0;", "{t(&locale, \"forecast.history.empty\")}" }
                        } else {
                            div { class: "pill-list",
                                for d in history_dates {
                                    span { key: "{d}", class: "pill-tag", "{d}" }
                                }
                            }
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
    use menstrual_core::model::Flow;
    use menstrual_core::predictions::{cycle_ring_state, predict_forecast};

    #[test]
    fn months_and_their_places_match_across_years() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(month_at(month_index(day(2026, 12, 26))), day(2026, 12, 1));
        assert_eq!(month_at(month_index(day(2026, 12, 26)) + 1), day(2027, 1, 1));
        assert_eq!(month_at(month_index(day(2026, 1, 31)) - 1), day(2025, 12, 1));
        assert_eq!((month_at(-1), month_at(MONTHS)), (day(2000, 1, 1), day(2099, 12, 1)));
    }

    #[test]
    fn a_pill_is_drawn_once_per_week_over_all_its_days() {
        // Tuesday 29 December 2026 to Tuesday 5 January 2027.
        let first = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let logs: Vec<DayLog> = (0..8)
            .map(|d| {
                let mut l = DayLog::new(first + Duration::days(d), chrono::Utc::now().naive_utc());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                l
            })
            .collect();
        let today = first + Duration::days(7);
        let ring = cycle_ring_state(&logs, &Typical::default(), today);
        let by_date: BTreeMap<NaiveDate, &DayLog> = logs.iter().map(|l| (l.date, l)).collect();
        let pills = |y, m| -> Vec<(u32, String, u32, Vec<u32>, Option<u32>)> {
            let anchor = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
            month_cells(anchor, today, "en", &by_date, &[], &ring)
                .into_iter()
                .filter(|c| c.run > 0 && c.pill == CalPill::Period)
                .map(|c| (c.day_num, c.style, c.run, c.dots.iter().map(|dot| dot.0).collect(), c.frame))
                .collect()
        };
        assert_eq!(pills(2026, 12), [(29, String::new(), 3, vec![0, 1, 2], None)]);
        assert_eq!(
            pills(2027, 1),
            [
                (1, "grid-column:5;".to_string(), 3, vec![0, 1, 2], None),
                (4, String::new(), 2, vec![0, 1], Some(1)),
            ]
        );
    }

    #[test]
    fn a_day_with_only_the_pill_has_a_hollow_dot() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        let mut log = DayLog::new(today, today.and_hms_opt(12, 0, 0).unwrap());
        assert!(!only_pill(&log));
        log.toggle_pill();
        let cell = |log: &DayLog| {
            let by_date = BTreeMap::from([(today, log)]);
            let anchor = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
            month_cells(anchor, today, "en", &by_date, &[], &CycleRingState::NoData).swap_remove(26)
        };
        let pill = cell(&log);
        assert_eq!(pill.dots, [(0, true)]);
        assert!(pill.aria.contains("Pill taken") && !pill.aria.contains("Logged"));
        log.mood = "mood.good".into();
        let both = cell(&log);
        assert_eq!(both.dots, [(0, false)]);
        assert!(both.aria.contains("Pill taken") && both.aria.contains("Logged"));
        log.toggle_pill();
        assert!(!cell(&log).aria.contains("Pill taken"));
    }

    #[test]
    fn classify_day_respects_late_and_stale_forecasts() {
        let base = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        let mut logs = Vec::new();
        for start in [0i64, 28, 56, 84] {
            for d in 0..4 {
                let date = base + Duration::days(start + d);
                let mut l = DayLog::new(date, chrono::Utc::now().naive_utc());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                logs.push(l);
            }
        }
        let last = base + Duration::days(84);
        let on_time_today = last + Duration::days(10);
        let f = predict_forecast(&logs, &Typical::default(), on_time_today).unwrap();
        let ring = cycle_ring_state(&logs, &Typical::default(), on_time_today);
        let outlook = f.outlook(on_time_today);
        assert_eq!(classify_day(f.next_period, None, &outlook, &ring).0, CalPill::Expected);
        assert!(classify_day(f.ovulation.unwrap(), None, &outlook, &ring).1);
        assert_eq!(classify_day(f.fertile_window_start.unwrap(), None, &outlook, &ring).0, CalPill::Fertile);

        // Late -> no expected period, no fertile, no ovulation anywhere.
        let late_today = f.next_period + Duration::days(3);
        let f_late = predict_forecast(&logs, &Typical::default(), late_today).unwrap();
        let ring_late = cycle_ring_state(&logs, &Typical::default(), late_today);
        let outlook_late = f_late.outlook(late_today);
        assert_eq!(
            classify_day(f_late.next_period, None, &outlook_late, &ring_late),
            (CalPill::None, false, false, 1.0)
        );
        // Also no fertile pill inside the late current cycle.
        let mid_cycle = last + Duration::days(12);
        assert_eq!(
            classify_day(mid_cycle, None, &outlook_late, &ring_late),
            (CalPill::None, false, false, 1.0)
        );
    }

    #[test]
    fn ring_and_calendar_agree_on_every_day_of_current_cycle_and_bleeding_wins() {
        let base = NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
        let mut logs = Vec::new();
        // Three 28-day cycles: Oct 6, Nov 3, Dec 1 (5 bleeding days each).
        for start in [0i64, 28, 56] {
            for d in 0..5 {
                let date = base + Duration::days(start + d);
                let mut l = DayLog::new(date, chrono::Utc::now().naive_utc());
                l.bleeding = true;
                l.flow = Flow::Moderate;
                logs.push(l);
            }
        }
        agree_on_every_day(&logs);
        // The same with a positive ovulation test on day 20.
        let mut test = DayLog::new(base + Duration::days(56 + 19), chrono::Utc::now().naive_utc());
        test.toggle(menstrual_core::symptom::Symptom::OvulationPositive);
        logs.push(test);
        agree_on_every_day(&logs);
    }

    fn agree_on_every_day(logs: &[DayLog]) {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(); // day 25 of Dec cycle
        let outlook = predict_forecast(logs, &Typical::default(), today).unwrap().outlook(today);
        let ring = cycle_ring_state(logs, &Typical::default(), today);
        let CycleRingState::Active(active) = &ring else {
            panic!("expected active cycle");
        };
        let by_date: BTreeMap<NaiveDate, &DayLog> = logs.iter().map(|l| (l.date, l)).collect();

        for cday in 1..=active.ring_days {
            let date = active.date_for_day(cday);
            let log = by_date.get(&date).copied();
            let (phase, estimated) = active.phase_for_day(cday);
            let (pill, ov, _, strength) = classify_day(date, log, &outlook, &ring);
            assert_eq!(strength, 1.0, "the current cycle never fades");
            let expected_pill = match (phase, estimated) {
                (CyclePhase::Period, false) => CalPill::Period,
                (CyclePhase::Period, true) => CalPill::Expected,
                (CyclePhase::Fertile, _) => CalPill::Fertile,
                _ => CalPill::None,
            };
            assert_eq!(pill, expected_pill, "mismatch on cycle day {cday} ({date})");
            assert_eq!(ov, active.ovulation_day == Some(cday), "ov mismatch on day {cday}");
        }

        // Observed bleeding ALWAYS wins even if logged on an estimated fertile day.
        let fertile_date = active.date_for_day(12);
        let mut bleed = DayLog::new(fertile_date, chrono::Utc::now().naive_utc());
        bleed.bleeding = true;
        bleed.flow = Flow::Spotting;
        assert_eq!(
            classify_day(fertile_date, Some(&bleed), &outlook, &ring).0,
            CalPill::Period
        );
        // In a pregnancy it is not called a period.
        bleed.run = None;
        assert_eq!(classify_day(fertile_date, Some(&bleed), &[], &CycleRingState::NoData).0, CalPill::Bleeding);
    }

    #[test]
    fn later_months_fade_and_keep_readable_cells() {
        let first = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let mut log = DayLog::new(first, chrono::Utc::now().naive_utc());
        log.bleeding = true;
        log.flow = Flow::Moderate;
        let logs = [log];
        let today = first + Duration::days(9);
        let outlook = predict_forecast(&logs, &Typical::default(), today).unwrap().outlook(today);
        let ring = cycle_ring_state(&logs, &Typical::default(), today);
        let fades = |y, m| -> Vec<String> {
            let anchor = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
            month_cells(anchor, today, "en", &BTreeMap::new(), &outlook, &ring)
                .into_iter()
                .filter(|c| c.pill == CalPill::Expected)
                .map(|c| c.style[c.style.find("--fade").unwrap_or(c.style.len())..].to_string())
                .collect()
        };
        assert!(fades(2026, 12).iter().all(|f| f.is_empty()), "the next period is shown in full");
        assert!(!fades(2027, 2).is_empty() && fades(2027, 2).iter().all(|f| f.starts_with("--fade:0.")));
        assert!(fades(2027, 5).is_empty(), "nothing is left with low confidence");
    }

    #[test]
    fn future_day_explanation_explains_itself_in_both_languages() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let fut = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let en = future_day_explanation("en", fut, today, CalPill::Expected, false);
        assert!(en.contains("Wed 30 Dec") && en.to_lowercase().contains("cannot be logged"));
        let de = future_day_explanation("de", fut, today, CalPill::Expected, false);
        assert!(de.contains("Mi. 30. Dez.") && de.contains("nicht eingetragen"));
    }
}
