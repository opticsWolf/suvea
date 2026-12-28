//! Today screen: interactive draggable cycle ring backed by real cycle math,
//! primary CTA, quick mood row, and "Coming up" forecast summary.
//!
//! Dragging and keyboard stepping update the ring knob (CSS `transform`),
//! highlighted arc, phase CSS variable (`--ph` / `--ph-text`), centre text and
//! CTA label directly in the DOM so dragging runs at 60 fps with zero full-page
//! Dioxus re-renders per step.
//!
//! Only the ring band and knob capture pointer input (`touch-action: none`);
//! the centre circle and outer corners ignore taps and scroll normally.
//! The selected date is preserved across saves and background syncs within the
//! same cycle, and a background sync never moves the ring while dragging.

use std::collections::{BTreeMap, HashSet};
use std::f64::consts::PI;

use chrono::{Datelike, NaiveDate};
use dioxus::prelude::*;
use serde::Serialize;

use menstrual_core::model::DayLog;
use menstrual_core::purpose::{conceiving, Advice, Aim, Purpose};
use menstrual_core::predictions::{
    period_starts, ActiveCycle, CycleArc, CyclePhase, CycleRingState, Forecast, Typical,
};

use crate::calendar::mood_options;
use crate::i18n::{format_date, format_range, locale_info, t, t_plural_count, SUPPORTED_LOCALES};
use crate::ui::art::Illustration;
use crate::ui::calendar::{
    day_picture, future_day_explanation, month_cells, month_name_key, weekday_short_keys, CalPill,
    DayCellModel,
};
use crate::ui::learn::ArticleLink;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::prevent::{PlanField, PlanPicker, PreventCard};
use crate::ui::pregnancy::{BleedingNotice, PausedCard, PausedRing, PeriodBackPicker};
use crate::ui::shell::{is_log_empty, LayoutSize, PageHeader};
use crate::views::{
    based_display, fertile_display, fertile_missing_note, forecast_for, from_test_display, late_text, outlook_for,
    ovulation_display, ovulation_missing_note, period_length_display, ring_for, ConfidenceTag,
};

const RING_CENTER: f64 = 146.0;
const RING_RADIUS: f64 = 126.0;

/// One cycle day's precomputed display data passed to the lightweight DOM
/// ring controller so stepping through days needs zero Rust re-renders.
#[derive(Debug, Clone, Serialize)]
struct RingDayPayload {
    day: u32,
    date_iso: String,
    date_label: String,
    phase_key: &'static str,
    phase_label: String,
    sub_label: String,
    aria_text: String,
    btn_label: String,
    btn_action: &'static str,
    kx: f64,
    ky: f64,
}

#[derive(Debug, Clone, Serialize)]
struct RingControllerConfig {
    cycle_start: String,
    today_day: u32,
    total_days: u32,
    days: Vec<RingDayPayload>,
}

/// Angle (radians) on the ring for the midpoint of 1-indexed `day` out of `total`.
pub(crate) fn ring_day_angle(day: u32, total: u32) -> f64 {
    let total = total.max(1) as f64;
    ((day.saturating_sub(1) as f64) + 0.5) / total * 2.0 * PI - PI / 2.0
}

/// Knob translation offset `(dx, dy)` relative to the ring centre `(146, 146)`.
pub(crate) fn ring_knob_offset(day: u32, total: u32) -> (f64, f64) {
    let a = ring_day_angle(day, total);
    (RING_RADIUS * a.cos(), RING_RADIUS * a.sin())
}

/// SVG arc path for a contiguous inclusive `[from_day..=to_day]` span on a
/// `total`-day ring. Always produces a valid non-inverted arc even for 1-day
/// spans on long cycles.
pub(crate) fn ring_arc_path(arc: &CycleArc, total: u32) -> String {
    let total = total.max(1) as f64;
    let raw_start = (arc.from_day.saturating_sub(1) as f64) / total * 2.0 * PI - PI / 2.0;
    let raw_end = (arc.to_day as f64) / total * 2.0 * PI - PI / 2.0;
    let span = (raw_end - raw_start).max(0.01);
    let gap = 0.105f64.min(span * 0.34);
    let a = raw_start + gap;
    let b = (raw_end - gap).max(a + 0.005);
    let x1 = RING_CENTER + RING_RADIUS * a.cos();
    let y1 = RING_CENTER + RING_RADIUS * a.sin();
    let x2 = RING_CENTER + RING_RADIUS * b.cos();
    let y2 = RING_CENTER + RING_RADIUS * b.sin();
    let large_arc = if (b - a) > PI { 1 } else { 0 };
    format!("M{x1:.2} {y1:.2} A{RING_RADIUS} {RING_RADIUS} 0 {large_arc} 1 {x2:.2} {y2:.2}")
}

/// One rounded mark per expected period day: its path and largest width. The
/// marks keep clear of the knob on the day before and of the end of the arc.
pub(crate) fn ring_expected_marks(arc: &CycleArc, total: u32) -> Vec<(String, f64)> {
    let total = total.max(1) as f64;
    let days = arc.to_day.saturating_sub(arc.from_day) + 1;
    let start = (arc.from_day.saturating_sub(1) as f64) / total * 2.0 * PI - PI / 2.0 + 0.055;
    let end = (arc.to_day as f64) / total * 2.0 * PI - PI / 2.0 - 0.042;
    let gap = 4.5 / RING_RADIUS;
    let length = ((end - start - gap * (days - 1) as f64) / days as f64).max(6.0 / RING_RADIUS);
    let width = (length * RING_RADIUS).min(16.0);
    let point = |a: f64| {
        format!("{:.2} {:.2}", RING_CENTER + RING_RADIUS * a.cos(), RING_CENTER + RING_RADIUS * a.sin())
    };
    (0..days)
        .map(|n| {
            let cap = width / 2.0 / RING_RADIUS;
            let a = start + n as f64 * (length + gap);
            let (from, to) = (a + cap, (a + length - cap).max(a + cap + 0.001));
            (format!("M{} A{RING_RADIUS} {RING_RADIUS} 0 0 1 {}", point(from), point(to)), width)
        })
        .collect()
}

/// Decide which 1-indexed cycle day the ring should display when data refreshes:
/// keep the user's previously selected date as long as the same cycle is still
/// active and that date still lies on the ring; otherwise snap to today.
#[allow(dead_code)]
pub(crate) fn resolve_ring_selection(
    prev_cycle_start: Option<NaiveDate>,
    prev_selected_date: Option<NaiveDate>,
    new_cycle: &ActiveCycle,
) -> u32 {
    let fallback = new_cycle.today_cycle_day.clamp(1, new_cycle.ring_days);
    if prev_cycle_start != Some(new_cycle.cycle_start) {
        return fallback;
    }
    let Some(sel_date) = prev_selected_date else {
        return fallback;
    };
    let offset = (sel_date - new_cycle.cycle_start).num_days();
    if offset >= 0 && (offset as u32) < new_cycle.ring_days {
        (offset as u32) + 1
    } else {
        fallback
    }
}

/// Pure radial hit-test for the ring band (normalized to half-size = 1.0):
/// returns `true` only on the ring arc band / knob, `false` in the centre
/// text circle or outer corners so scrolling and centre taps are unaffected.
#[allow(dead_code)]
pub(crate) fn is_on_ring_band(norm_dx: f64, norm_dy: f64) -> bool {
    let r = norm_dx.hypot(norm_dy);
    (0.66..=1.12).contains(&r)
}

/// Localized phase label; every estimated phase (including future expected
/// days of a running period) is explicitly named as an estimate.
pub(crate) fn phase_display(locale: &str, phase: CyclePhase, estimated: bool) -> String {
    let base = match phase {
        CyclePhase::Period => t(locale, "phase.period"),
        CyclePhase::Follicular => t(locale, "phase.follicular"),
        CyclePhase::Fertile => t(locale, "phase.fertile"),
        CyclePhase::Luteal => t(locale, "phase.luteal"),
        CyclePhase::Late => t(locale, "phase.late"),
        CyclePhase::Unestimated => t(locale, "phase.unestimated"),
    };
    if estimated || phase.is_estimate() {
        t(locale, "phase.estimate_fmt").replace("{phase}", &base)
    } else {
        base
    }
}

/// The label in the middle of the ring. Without fertile days most of the cycle
/// has no phase, and that is not worth a line every day.
fn ring_phase_label(cycle: &ActiveCycle, phase: CyclePhase, label: String) -> String {
    let nameless = phase == CyclePhase::Unestimated && cycle.days_late == 0;
    if nameless { String::new() } else { label }
}

/// Short date label without weekday for "Today, 25 Dec" / "Heute, 25. Dez.".
pub(crate) fn short_day_month(locale: &str, date: NaiveDate) -> String {
    let month_key = match date.month() {
        1 => "date.mon.jan",
        2 => "date.mon.feb",
        3 => "date.mon.mar",
        4 => "date.mon.apr",
        5 => "date.mon.may",
        6 => "date.mon.jun",
        7 => "date.mon.jul",
        8 => "date.mon.aug",
        9 => "date.mon.sep",
        10 => "date.mon.oct",
        11 => "date.mon.nov",
        12 => "date.mon.dec",
        _ => "date.mon.jan",
    };
    let mon = t(locale, month_key);
    let info = locale_info(locale).unwrap_or(&SUPPORTED_LOCALES[0]);
    if info.day_dot {
        format!("{}. {mon}", date.day())
    } else {
        format!("{} {mon}", date.day())
    }
}

/// Human-friendly relative countdown label (e.g. `5 days`, `Today`, `Tomorrow`, `2 weeks`).
pub(crate) fn relative_countdown(locale: &str, delta_days: i64) -> String {
    if delta_days < 0 {
        return late_text(locale, (-delta_days) as u32);
    }
    match delta_days {
        0 => t(locale, "calendar.today"),
        1 => t(locale, "time.tomorrow"),
        13..=15 => t(locale, "time.two_weeks"),
        n => t_plural_count(
            locale,
            "time.in_days_short_one_n",
            "time.in_days_short_one_n",
            "time.in_days_short_few",
            "time.in_days_short",
            n as u64,
        ),
    }
}

/// Short next-event line shown inside the ring centre for today.
pub(crate) fn today_next_event_line(locale: &str, cycle: &ActiveCycle, today: NaiveDate) -> String {
    if cycle.days_late > 0 {
        return late_text(locale, cycle.days_late);
    }
    if cycle.period_running {
        return t(locale, "today.period_running");
    }
    let until_period = (cycle.forecast.next_period - today).num_days();
    if until_period <= 0 {
        return t(locale, "today.period_due_today");
    }
    if until_period == 1 {
        return t(locale, "today.period_tomorrow");
    }
    t_plural_count(
        locale,
        "today.period_about_one_n",
        "today.period_about_one_n",
        "today.period_about_few",
        "today.period_about",
        until_period as u64,
    )
}

/// Build the per-day payload array for the ring controller.
fn build_ring_payload(
    locale: &str,
    cycle: &ActiveCycle,
    today: NaiveDate,
    logged_dates: &HashSet<NaiveDate>,
) -> RingControllerConfig {
    let mut days = Vec::with_capacity(cycle.ring_days as usize);
    let today_word = t(locale, "calendar.today");
    for d in 1..=cycle.ring_days {
        let date = cycle.date_for_day(d);
        let (phase, estimated) = cycle.phase_for_day(d);
        let is_today = date == today;
        let is_future = date > today;
        let has_log = logged_dates.contains(&date);

        let date_label = if is_today {
            format!("{today_word}, {}", short_day_month(locale, date))
        } else {
            format_date(locale, date, today)
        };
        let phase_label = phase_display(locale, phase, estimated);
        let sub_label = if is_today {
            today_next_event_line(locale, cycle, today)
        } else if is_future {
            t(locale, "today.forecast_tag")
        } else if has_log {
            t(locale, "today.logged")
        } else {
            t(locale, "today.nothing_logged")
        };
        let aria_text = t(locale, "today.ring_valuetext")
            .replace("{day}", &d.to_string())
            .replace("{total}", &cycle.ring_days.to_string())
            .replace("{phase}", &phase_label);
        let (btn_label, btn_action) = if is_future {
            (t(locale, "today.back_to_today"), "now")
        } else if is_today {
            if has_log {
                (t(locale, "today.edit_today"), "log")
            } else {
                (t(locale, "add.day"), "log")
            }
        } else if has_log {
            (t(locale, "today.edit_this_day"), "log")
        } else {
            (t(locale, "today.log_this_day"), "log")
        };
        let (kx, ky) = ring_knob_offset(d, cycle.ring_days);
        days.push(RingDayPayload {
            day: d,
            date_iso: date.format("%Y-%m-%d").to_string(),
            date_label,
            phase_key: phase.token_key(),
            phase_label: ring_phase_label(cycle, phase, phase_label),
            sub_label,
            aria_text,
            btn_label,
            btn_action,
            kx: (kx * 100.0).round() / 100.0,
            ky: (ky * 100.0).round() / 100.0,
        });
    }
    RingControllerConfig {
        cycle_start: cycle.cycle_start.format("%Y-%m-%d").to_string(),
        today_day: cycle.today_cycle_day.clamp(1, cycle.ring_days),
        total_days: cycle.ring_days,
        days,
    }
}

/// Today screen component.
#[component]
pub fn TodayView(
    logs: Vec<DayLog>,
    typical: Typical,
    aim: Aim,
    today: NaiveDate,
    locale: String,
    demo_mode: bool,
    #[props(default = None)] selected_day: Option<NaiveDate>,
    on_settings: Callback<()>,
    on_open_day: Callback<NaiveDate>,
    on_quick_mood: Callback<String>,
    on_load_demo: Callback<()>,
    on_future_toast: Callback<String>,
    on_open_calendar: Callback<()>,
    on_aim: Callback<Aim>,
    on_open_purpose: Callback<()>,
    on_open_reminder: Callback<()>,
    on_pill: Callback<()>,
    on_open_story: Callback<ArticleLink>,
    on_period_back: Callback<NaiveDate>,
) -> Element {
    let mut plan_field = use_signal(|| None);
    let mut back_open = use_signal(bool::default);
    let layout = try_use_context::<Signal<LayoutSize>>()
        .map(|s| s())
        .unwrap_or_default();
    let ring_state = ring_for(&logs, &typical, today, &aim);
    let logged_dates: HashSet<NaiveDate> = logs
        .iter()
        .filter(|l| !is_log_empty(l))
        .map(|l| l.date)
        .collect();
    let today_mood = logs
        .iter()
        .find(|l| l.date == today)
        .map(|l| l.mood.clone())
        .unwrap_or_default();
    let today_logged = logged_dates.contains(&today);

    // Prepare JSON config for the zero-re-render DOM ring controller when active.
    let active_config_json: Option<String> = match &ring_state {
        CycleRingState::Active(cycle) => {
            let cfg = build_ring_payload(&locale, cycle, today, &logged_dates);
            serde_json::to_string(&cfg).ok()
        }
        _ => None,
    };

    // Keep the JS ring controller synced whenever the cycle config changes.
    // Dragging/arrow-key stepping runs purely in DOM (transform + text updates),
    // preserves the selected date across saves/syncs within the same cycle,
    // and never interrupts an active drag if a background sync arrives.
    let mut active_json_sig = use_signal(|| active_config_json.clone());
    if *active_json_sig.peek() != active_config_json {
        active_json_sig.set(active_config_json.clone());
    }
    let open_day_cb = on_open_day;
    use_effect(move || {
        let Some(cfg_json) = active_json_sig() else {
            let _ = dioxus::document::eval(
                r#"(function(){
                  window.__suveaRingState = null;
                  var sh = document.querySelector('.app-shell');
                  if (sh) { sh.style.setProperty('--ph', 'var(--l)'); sh.style.setProperty('--ph-text', 'var(--l-text)'); }
                })()"#,
            );
            return;
        };
        let script = format!(
            r#"(async function(){{
  var cfg = {cfg_json};
  var ring = document.querySelector('[data-testid="ring"]');
  var cta = document.querySelector('[data-testid="today-cta"]');
  var shell = document.querySelector('.app-shell');
  if (!ring || !cfg || !cfg.days || !cfg.days.length) return;

  var st = window.__suveaRingState || (window.__suveaRingState = {{
    cycleStart: null,
    selectedDateIso: null,
    dragging: false,
    pendingCfg: null,
    cfg: null,
    sel: cfg.today_day,
    boundRing: null,
    boundCta: null
  }});

  function resolveInitialDay(nextCfg) {{
    if (st.cycleStart === nextCfg.cycle_start && st.selectedDateIso) {{
      for (var i = 0; i < nextCfg.days.length; i++) {{
        if (nextCfg.days[i].date_iso === st.selectedDateIso) {{
          return nextCfg.days[i].day;
        }}
      }}
    }}
    return nextCfg.today_day;
  }}

  function apply(dayNum) {{
    var curCfg = st.cfg;
    if (!curCfg || !curCfg.days || !curCfg.days.length) return;
    var total = curCfg.total_days;
    st.sel = Math.max(1, Math.min(total, dayNum));
    var item = curCfg.days[st.sel - 1];
    if (!item) return;
    st.cycleStart = curCfg.cycle_start;
    st.selectedDateIso = item.date_iso;

    var curRing = document.querySelector('[data-testid="ring"]');
    var curCta = document.querySelector('[data-testid="today-cta"]');
    var curShell = document.querySelector('.app-shell');
    if (!curRing) return;

    var knobG = curRing.querySelector('.knob-g');
    if (knobG) knobG.style.transform = 'translate(' + item.kx + 'px,' + item.ky + 'px)';
    var dEl = curRing.querySelector('[data-ring-date]');
    var nEl = curRing.querySelector('[data-ring-num]');
    var pEl = curRing.querySelector('[data-ring-ph]');
    var sEl = curRing.querySelector('[data-ring-sub]');
    if (dEl) dEl.textContent = item.date_label;
    if (nEl) nEl.textContent = String(item.day);
    if (pEl) pEl.textContent = item.phase_label;
    if (sEl) sEl.textContent = item.sub_label;

    var phCol = 'var(--' + item.phase_key + ')';
    var phTxt = 'var(--' + item.phase_key + '-text)';
    if (curShell) {{
      curShell.style.setProperty('--ph', phCol);
      curShell.style.setProperty('--ph-text', phTxt);
    }}
    curRing.style.setProperty('--ph', phCol);
    curRing.style.setProperty('--ph-text', phTxt);
    curRing.querySelectorAll('.arc').forEach(function(a) {{
      var f = parseInt(a.getAttribute('data-from') || '0', 10);
      var t = parseInt(a.getAttribute('data-to') || '0', 10);
      a.classList.toggle('on', st.sel >= f && st.sel <= t);
    }});
    curRing.setAttribute('aria-valuenow', String(st.sel));
    curRing.setAttribute('aria-valuemax', String(total));
    curRing.setAttribute('aria-valuetext', item.aria_text);
    if (curCta) {{
      curCta.textContent = item.btn_label;
      curCta.setAttribute('data-ring-action', item.btn_action);
      curCta.setAttribute('data-ring-date', item.date_iso);
    }}
  }}

  function isOnBand(ev) {{
    var curRing = document.querySelector('[data-testid="ring"]');
    if (!curRing) return false;
    var r = curRing.getBoundingClientRect();
    var half = r.width / 2;
    if (half <= 0) return false;
    var nx = (ev.clientX - r.left - half) / half;
    var ny = (ev.clientY - r.top - r.height / 2) / half;
    var dist = Math.hypot(nx, ny);
    return dist >= 0.66 && dist <= 1.12;
  }}

  function dayFromPointer(ev) {{
    var curRing = document.querySelector('[data-testid="ring"]');
    var curCfg = st.cfg;
    if (!curRing || !curCfg) return st.sel;
    var r = curRing.getBoundingClientRect();
    var a = Math.atan2(ev.clientY - r.top - r.height / 2, ev.clientX - r.left - r.width / 2) + Math.PI / 2;
    var norm = ((a % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
    return Math.floor(norm / (2 * Math.PI) * curCfg.total_days) + 1;
  }}

  // Update live config: if the user is actively dragging, defer until release
  // so a background sync never moves the ring under their finger.
  if (st.dragging) {{
    st.pendingCfg = cfg;
  }} else {{
    st.cfg = cfg;
    st.pendingCfg = null;
    apply(resolveInitialDay(cfg));
  }}

  // Keep the latest dioxus.send channel on the shared state so we never tear
  // down active pointer listeners across config refreshes.
  st.sendOpen = function(iso) {{
    try {{ dioxus.send(iso); }} catch (err) {{}}
  }};

  if (st.boundRing !== ring) {{
    if (window.__suveaRingCleanup) {{
      try {{ window.__suveaRingCleanup(); }} catch (e) {{}}
    }}
    var onDown = function(e) {{
      var target = e.target;
      var hitTarget = target && target.closest && (target.closest('.ring-hit') || target.closest('.knob-g'));
      if (!hitTarget || !isOnBand(e)) return;
      st.dragging = true;
      try {{ target.setPointerCapture(e.pointerId); }} catch (err) {{}}
      apply(dayFromPointer(e));
    }};
    var onMove = function(e) {{
      if (!st.dragging) return;
      var next = dayFromPointer(e);
      if (next !== st.sel) apply(next);
    }};
    var onUp = function() {{
      if (!st.dragging) return;
      st.dragging = false;
      if (st.pendingCfg) {{
        var nextCfg = st.pendingCfg;
        st.pendingCfg = null;
        st.cfg = nextCfg;
        apply(resolveInitialDay(nextCfg));
      }}
    }};
    // WebViews ignore `touch-action` on elements inside an SVG, so the page
    // would scroll and cancel the drag. `pointerdown` runs before `touchstart`,
    // so `dragging` is only true when the finger landed on the ring band.
    var onTouch = function(e) {{
      if (st.dragging && e.cancelable) e.preventDefault();
    }};
    var onKey = function(e) {{
      var curCfg = st.cfg;
      if (!curCfg) return;
      var total = curCfg.total_days;
      var delta = 0;
      if (e.key === 'ArrowRight' || e.key === 'ArrowUp') delta = 1;
      else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') delta = -1;
      else if (e.key === 'Home') {{ e.preventDefault(); apply(1); return; }}
      else if (e.key === 'End') {{ e.preventDefault(); apply(total); return; }}
      else if (e.key === 'Enter') {{ onCta(e); return; }}
      if (delta !== 0) {{
        e.preventDefault();
        var next = ((st.sel - 1 + delta + total) % total) + 1;
        apply(next);
      }}
    }};
    var onCta = function(e) {{
      var curCta = document.querySelector('[data-testid="today-cta"]');
      var curCfg = st.cfg;
      var act = curCta ? curCta.getAttribute('data-ring-action') : '';
      if (act === 'now' && curCfg) {{
        e.preventDefault();
        e.stopPropagation();
        apply(curCfg.today_day);
        return;
      }}
      var iso = curCta ? curCta.getAttribute('data-ring-date') : '';
      if (iso && st.sendOpen) {{
        e.preventDefault();
        e.stopPropagation();
        st.sendOpen(iso);
      }}
    }};

    ring.addEventListener('pointerdown', onDown);
    ring.addEventListener('pointermove', onMove);
    ring.addEventListener('pointerup', onUp);
    ring.addEventListener('pointercancel', onUp);
    ring.addEventListener('touchstart', onTouch, {{ passive: false }});
    ring.addEventListener('touchmove', onTouch, {{ passive: false }});
    ring.addEventListener('keydown', onKey);
    // The centre shows the chosen day, so a tap on it does what the button does.
    var mid = ring.querySelector('.mid');
    if (mid) mid.addEventListener('click', onCta);
    if (cta) cta.addEventListener('click', onCta);
    st.boundRing = ring;
    st.boundCta = cta;

    window.__suveaRingCleanup = function() {{
      ring.removeEventListener('pointerdown', onDown);
      ring.removeEventListener('pointermove', onMove);
      ring.removeEventListener('pointerup', onUp);
      ring.removeEventListener('pointercancel', onUp);
      ring.removeEventListener('touchstart', onTouch);
      ring.removeEventListener('touchmove', onTouch);
      ring.removeEventListener('keydown', onKey);
      if (mid) mid.removeEventListener('click', onCta);
      if (cta) cta.removeEventListener('click', onCta);
      st.boundRing = null;
      st.boundCta = null;
    }};
  }}

  await new Promise(function(){{}});
}})()"#
        );
        let mut eval = dioxus::document::eval(&script);
        spawn(async move {
            while let Ok(iso) = eval.recv::<String>().await {
                if let Ok(date) = NaiveDate::parse_from_str(&iso, "%Y-%m-%d") {
                    open_day_cb.call(date);
                }
            }
        });
    });

    let title = t(&locale, title_key(&aim));
    let last_period = period_starts(&logs).last().copied();
    let subtitle = match &ring_state {
        _ if aim.paused() => String::new(),
        CycleRingState::Active(_) => t(&locale, "today.subtitle_drag"),
        CycleRingState::NoData => t(&locale, "today.subtitle_empty"),
        CycleRingState::Paused { .. } => t(&locale, "today.subtitle_paused"),
    };

    let cta_initial_label = if today_logged {
        t(&locale, "today.edit_today")
    } else {
        t(&locale, "add.day")
    };

    rsx! {
        if back_open() {
            PeriodBackPicker {
                locale: locale.clone(),
                aim: aim,
                today: today,
                on_pick: move |day| {
                    back_open.set(false);
                    on_period_back.call(day);
                },
                on_close: move |_| back_open.set(false),
            }
        }
        PlanPicker { locale: locale.clone(), aim: aim, today: today, open: plan_field, on_aim: on_aim }
        div { class: "an",
            PageHeader {
                title: title,
                subtitle: subtitle,
                settings_label: t(&locale, "menu.settings"),
                on_settings: on_settings,
            }

            BleedingNotice { logs: logs.clone(), aim: aim, today: today, locale: locale.clone() }

            div { class: "today-grid",
                div { class: "today-hero",
                    // Cycle Ring
                    match &ring_state {
                _ if aim.paused() => rsx! {
                    PausedRing {
                        aim: aim,
                        today: today,
                        locale: locale.clone(),
                        button: cta_initial_label,
                        on_open_day: on_open_day,
                    }
                },
                CycleRingState::Active(cycle) => {
                    let today_day = cycle.today_cycle_day.clamp(1, cycle.ring_days);
                    let (kx, ky) = ring_knob_offset(today_day, cycle.ring_days);
                    let expected = cycle.arcs.iter().find(|a| a.phase == CyclePhase::Period && a.estimated).cloned();
                    let period_on = if expected.as_ref().is_some_and(|a| today_day <= a.to_day) { " on" } else { "" };
                    let (phase, estimated) = cycle.phase_for_day(today_day);
                    let init_date_label = format!("{}, {}", t(&locale, "calendar.today"), short_day_month(&locale, today));
                    let init_phase_label = phase_display(&locale, phase, estimated);
                    let init_sub_label = today_next_event_line(&locale, cycle, today);
                    let init_aria = t(&locale, "today.ring_valuetext")
                        .replace("{day}", &today_day.to_string())
                        .replace("{total}", &cycle.ring_days.to_string())
                        .replace("{phase}", &init_phase_label);
                    let init_phase_label = ring_phase_label(cycle, phase, init_phase_label);
                    let ph_tok = phase.token_key();
                    let ph_col = format!("var(--{ph_tok})");
                    let ph_txt = format!("var(--{ph_tok}-text)");
                    let ring_style = format!("--ph:{ph_col};--ph-text:{ph_txt};");
                    rsx! {
                        div {
                            class: "ring-wrap",
                            "data-testid": "ring",
                            role: "slider",
                            tabindex: "0",
                            aria_label: "{t(&locale, \"today.ring_label\")}",
                            aria_valuemin: "1",
                            aria_valuemax: "{cycle.ring_days}",
                            aria_valuenow: "{today_day}",
                            aria_valuetext: "{init_aria}",
                            style: "{ring_style}",
                            svg { view_box: "0 0 292 292", "aria-hidden": "true",
                                // Logged and expected days are one period: a pale
                                // piece runs under both and they light up together.
                                if let Some(arc) = &expected {
                                    path {
                                        class: "arc arc-p arc-next{period_on}",
                                        "data-from": "1",
                                        "data-to": "{arc.to_day}",
                                        d: ring_arc_path(&CycleArc { from_day: 1, ..arc.clone() }, cycle.ring_days),
                                    }
                                    for (n, (d, width)) in ring_expected_marks(arc, cycle.ring_days).into_iter().enumerate() {
                                        path {
                                            key: "expected-{n}",
                                            class: "arc arc-p arc-est{period_on}",
                                            style: "--w:{width:.1}px",
                                            "data-from": "1",
                                            "data-to": "{arc.to_day}",
                                            d: "{d}",
                                        }
                                    }
                                }
                                for arc in cycle.arcs.iter().filter(|a| Some(*a) != expected.as_ref()) {
                                    {
                                        let to_day = match &expected {
                                            Some(e) if arc.phase == CyclePhase::Period => e.to_day,
                                            _ => arc.to_day,
                                        };
                                        let active_cls = if today_day >= arc.from_day && today_day <= to_day { " on" } else { "" };
                                        let arc_cls = format!("arc arc-{}{active_cls}", arc.phase.token_key());
                                        rsx! {
                                            path {
                                                key: "{arc.from_day}-{arc.to_day}-{arc.estimated}",
                                                class: "{arc_cls}",
                                                "data-from": "{arc.from_day}",
                                                "data-to": "{to_day}",
                                                d: "{ring_arc_path(arc, cycle.ring_days)}",
                                            }
                                        }
                                    }
                                }
                                // Wide transparent stroke over the ring band only:
                                // captures pointer drag/tap on the ring while the
                                // centre text and corners scroll normally.
                                circle { class: "ring-hit", cx: "146", cy: "146", r: "126" }
                                g {
                                    class: "knob-g",
                                    style: "transform:translate({kx:.2}px,{ky:.2}px);",
                                    circle { class: "knob", cx: "146", cy: "146", r: "16" }
                                }
                            }
                            div { class: "mid",
                                span { class: "mu sm", "data-ring-date": "", "{init_date_label}" }
                                b { class: "mid-num", "data-ring-num": "", "{today_day}" }
                                span { class: "mid-ph", "data-ring-ph": "", "{init_phase_label}" }
                                span { class: "mid-sub", "data-ring-sub": "", "{init_sub_label}" }
                            }
                        }
                        button {
                            class: "btn-proto",
                            "data-testid": "today-cta",
                            "data-ring-action": "log",
                            "data-ring-date": "{today.format(\"%Y-%m-%d\")}",
                            style: "margin-bottom:12px;",
                            "{cta_initial_label}"
                        }
                    }
                }
                CycleRingState::NoData => {
                    let today_label = format!("{}, {}", t(&locale, "calendar.today"), short_day_month(&locale, today));
                    rsx! {
                        div {
                            class: "ring-wrap ring-static",
                            "data-testid": "ring",
                            role: "img",
                            aria_label: "{t(&locale, \"today.empty_ring_aria\")}",
                            svg { view_box: "0 0 292 292", "aria-hidden": "true",
                                circle { class: "arc-track", cx: "146", cy: "146", r: "126", stroke_dasharray: "6 10" }
                            }
                            div {
                                class: "mid",
                                onclick: move |_| on_open_day.call(today),
                                span { class: "mu sm", "{today_label}" }
                                b { class: "mid-num mid-empty", "{t(&locale, \"today.no_cycle\")}" }
                                span { class: "mid-sub", "{t(&locale, \"today.no_cycle_hint\")}" }
                            }
                        }
                        button {
                            class: "btn-proto",
                            "data-testid": "today-cta",
                            style: "margin-bottom:12px;",
                            onclick: move |_| on_open_day.call(today),
                            "{cta_initial_label}"
                        }
                    }
                }
                CycleRingState::Paused { .. } => {
                    let today_label = format!("{}, {}", t(&locale, "calendar.today"), short_day_month(&locale, today));
                    rsx! {
                        div {
                            class: "ring-wrap ring-static",
                            "data-testid": "ring",
                            role: "img",
                            aria_label: "{t(&locale, \"forecast.stale\")}",
                            svg { view_box: "0 0 292 292", "aria-hidden": "true",
                                circle { class: "arc-track", cx: "146", cy: "146", r: "126", stroke_dasharray: "5 9" }
                            }
                            div {
                                class: "mid",
                                onclick: move |_| on_open_day.call(today),
                                span { class: "mu sm", "{today_label}" }
                                b { class: "mid-num mid-empty", "{t(&locale, \"today.paused_title\")}" }
                                span { class: "mid-sub", "{t(&locale, \"today.paused_hint\")}" }
                            }
                        }
                        button {
                            class: "btn-proto",
                            "data-testid": "today-cta",
                            style: "margin-bottom:12px;",
                            onclick: move |_| on_open_day.call(today),
                            "{cta_initial_label}"
                        }
                    }
                }
            }
                }

                div { class: "today-side",
                    // First, because it is about today. What lies ahead is below.
                    if aim.purpose == Purpose::Prevent {
                        PreventCard {
                            logs: logs.clone(),
                            aim: aim,
                            today: today,
                            locale: locale.clone(),
                            on_pill: on_pill,
                            on_setup: on_open_purpose,
                            on_reminder: on_open_reminder,
                            on_pick_date: move |_| plan_field.set(Some(PlanField::Due)),
                            on_open_story: on_open_story,
                        }
                    }

                    // Quick mood row
                    div { class: "card",
                        div { class: "h", "{t(&locale, \"today.how_are_you\")}" }
                        div { class: "q", role: "group", aria_label: "{t(&locale, \"day.detail.mood\")}",
                            for (idx, (art, key)) in mood_options().into_iter().enumerate() {
                                button {
                                    key: "{key}",
                                    "data-testid": "quick-mood-{idx}",
                                    aria_label: "{t(&locale, key)}",
                                    title: "{t(&locale, key)}",
                                    aria_pressed: today_mood == key,
                                    onclick: move |_| on_quick_mood.call(key.to_string()),
                                    Illustration { art, class: "mood-art" }
                                }
                            }
                        }
                    }

                    // Coming up card
                    if aim.paused() {
                        PausedCard {
                            aim: aim,
                            today: today,
                            locale: locale.clone(),
                            on_setup: on_open_purpose,
                            on_period_back: move |_| back_open.set(true),
                        }
                    } else {
                        ComingUpCard {
                            ring_state: ring_state.clone(),
                            logs: logs.clone(),
                            aim: aim,
                            today: today,
                            locale: locale.clone(),
                            is_completely_empty: logs.is_empty() && !demo_mode,
                            on_load_demo: on_load_demo,
                            on_pregnant: move |_| on_aim.call(aim.switched(Purpose::Pregnant, today, last_period)),
                        }
                    }

                    // Small current-month glance on Wide PC screens
                    if layout.is_wide() {
                        TodayMiniMonth {
                            logs: logs.clone(),
                            typical: typical,
                            aim: aim,
                            today: today,
                            locale: locale.clone(),
                            selected_day: selected_day,
                            on_open_day: on_open_day,
                            on_future_toast: on_future_toast,
                            on_open_calendar: on_open_calendar,
                        }
                    }
                }
            }
        }
    }
}

/// Compact current-month overview shown on Wide PC screens inside Today.
#[component]
fn TodayMiniMonth(
    logs: Vec<DayLog>,
    typical: Typical,
    aim: Aim,
    today: NaiveDate,
    locale: String,
    selected_day: Option<NaiveDate>,
    on_open_day: Callback<NaiveDate>,
    on_future_toast: Callback<String>,
    on_open_calendar: Callback<()>,
) -> Element {
    let anchor = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
    let forecast = forecast_for(&logs, &typical, today, &aim);
    let outlook = outlook_for(forecast.as_ref(), today, &aim);
    let ring_state = ring_for(&logs, &typical, today, &aim);
    let log_by_date: BTreeMap<NaiveDate, &DayLog> = logs.iter().map(|l| (l.date, l)).collect();
    let cells = month_cells(anchor, today, &locale, &log_by_date, &outlook, &ring_state);
    let month_title = format!("{} {}", t(&locale, month_name_key(anchor.month())), anchor.year());

    rsx! {
        div { class: "card today-mini-cal", "data-testid": "today-mini-cal",
            div { class: "today-mini-head",
                div { class: "h", "{month_title}" }
                button {
                    class: "cal-today-pill",
                    "data-testid": "today-mini-open-cal",
                    onclick: move |_| on_open_calendar.call(()),
                    "{t(&locale, \"nav.calendar\")}"
                }
            }
            div { class: "cal cal-mini",
                for wd_key in weekday_short_keys() {
                    small { key: "{wd_key}", "{t(&locale, wd_key)}" }
                }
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
                                "data-testid": "today-mini-day-{date}",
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

/// One line of [`ComingUpCard`].
#[component]
fn ComingUpRow(
    id: &'static str,
    icon: ProtoIcon,
    color: &'static str,
    name: String,
    sub: String,
    val: Option<String>,
    #[props(default = false)] late: bool,
) -> Element {
    rsx! {
        div { class: "row", "data-testid": "{id}",
            span { class: "ico", style: "--c:var({color});", ProtoIconSvg { icon } }
            div { class: "row-body",
                b { "{name}" }
                div { class: "mu sm", "{sub}" }
            }
            if let Some(val) = val {
                span { class: if late { "row-val err-text" } else { "row-val" }, "{val}" }
            }
        }
    }
}

/// Everything ahead: period, fertile days, ovulation and, while the user wants
/// to get pregnant, the pregnancy test.
#[component]
fn ComingUpCard(
    ring_state: CycleRingState,
    logs: Vec<DayLog>,
    aim: Aim,
    today: NaiveDate,
    locale: String,
    is_completely_empty: bool,
    on_load_demo: Callback<()>,
    on_pregnant: Callback<()>,
) -> Element {
    let heading = t(&locale, "today.coming_up");
    let conceive = aim.purpose == Purpose::Conceive;
    let forecast = match &ring_state {
        CycleRingState::Active(cycle) => Some(&cycle.forecast),
        _ => None,
    };
    let trying = conceive.then(|| conceiving(&logs, forecast, aim.since, today));
    // Nothing of the cycle matters any more.
    if let Some((date, true)) = trying.as_ref().and_then(|now| now.test) {
        let positive = t(&locale, "conceive.test_positive")
            .replace("{date}", &format_date(&locale, date, today));
        return rsx! {
            div { class: "card", "data-testid": "conceive-positive",
                div { class: "h", "{t(&locale, \"conceive.test\")}" }
                p { class: "purpose-text", "{positive}" }
                button {
                    class: "btn-proto g prevent-button",
                    "data-testid": "conceive-pregnant",
                    onclick: move |_| on_pregnant.call(()),
                    "{t(&locale, \"purpose.pregnant\")}"
                }
            }
        };
    }
    let cycle = match ring_state {
        CycleRingState::NoData => return rsx! {
            div { class: "card", "data-testid": "coming-up",
                div { class: "h", "{heading}" }
                p { class: "mu", style: "margin:8px 0 0;", "{t(&locale, \"forecast.empty\")}" }
                if is_completely_empty {
                    div { style: "margin-top:12px;",
                        button {
                            class: "btn-proto g",
                            "data-testid": "load-demo",
                            onclick: move |_| on_load_demo.call(()),
                            "{t(&locale, \"demo.load\")}"
                        }
                    }
                }
            }
        },
        CycleRingState::Paused { .. } => return rsx! {
            div { class: "card", "data-testid": "coming-up",
                div { class: "h", "{heading}" }
                p { class: "mu", style: "margin:8px 0 0;", "{t(&locale, \"forecast.stale\")}" }
            }
        },
        CycleRingState::Active(cycle) => cycle,
    };
    let f: &Forecast = &cycle.forecast;
    let until = |date: NaiveDate| {
        if date <= today {
            t(&locale, "today.now")
        } else {
            relative_countdown(&locale, (date - today).num_days())
        }
    };
    let period = rsx! {
        ComingUpRow {
            id: "coming-period",
            icon: ProtoIcon::Drop,
            color: "--p-text",
            name: t(&locale, "legend.period"),
            sub: next_period_sub(&locale, f, today),
            val: if f.days_late > 0 {
                late_text(&locale, f.days_late)
            } else {
                relative_countdown(&locale, (f.next_period - today).num_days())
            },
            late: f.days_late > 0,
        }
    };
    let method = aim.preventing().and_then(|plan| plan.method);
    let fertile_dates = fertile_missing_note(&locale, f).unwrap_or_else(|| {
        let dates = fertile_display(&locale, f, today);
        // Said in a sentence of its own below, or beside the point.
        if conceive || method.is_some() {
            dates
        } else {
            format!("{dates} · {}", t(&locale, "today.not_contraception"))
        }
    });
    let fertile_val = match (f.fertile_window_start, f.fertile_window_end) {
        (Some(start), Some(_)) => until(start),
        _ => "—".to_string(),
    };
    let fertile = aim.shows_fertile().then(|| rsx! {
        ComingUpRow {
            id: "coming-fertile",
            icon: ProtoIcon::Sprout,
            color: "--o-text",
            name: t(&locale, if method.is_some() { "prevent.likely" } else { "phase.fertile" }),
            sub: fertile_dates,
            val: fertile_val,
        }
        ComingUpRow {
            id: "coming-ovulation",
            icon: ProtoIcon::Sparkle,
            color: "--o-text",
            name: t(&locale, "ovulation"),
            sub: ovulation_missing_note(&locale, f).unwrap_or_else(|| t(&locale, "today.estimate_only")),
            val: ovulation_display(&locale, f, today),
        }
    });
    let test = trying.as_ref().and_then(|now| {
        let (key, date, val) = match (now.test, now.test_from) {
            (Some((date, _)), _) => ("conceive.test_negative", date, None),
            (None, Some(from)) => ("conceive.test_from", from, Some(until(from))),
            (None, None) => return None,
        };
        let sub = t(&locale, key).replace("{date}", &format_date(&locale, date, today));
        Some(rsx! {
            ComingUpRow {
                id: "coming-test",
                icon: ProtoIcon::Cal,
                color: "--l-text",
                name: t(&locale, "conceive.test"),
                sub,
                val,
            }
        })
    });
    let advice = trying.as_ref().and_then(|now| now.advice).map(|advice| match advice {
        Advice::HalfYear => t(&locale, "conceive.half_year"),
        Advice::Year => t(&locale, "conceive.year"),
    });
    let from_test = from_test_display(&locale, f).filter(|_| aim.shows_fertile());
    let basis = from_test.is_none().then(|| format!("{} · ", based_display(&locale, f.period_starts_analyzed)));
    rsx! {
        div { class: "card", "data-testid": "coming-up",
            div { class: "h", "{heading}" }
            if conceive {
                {fertile}
                {period}
                {test}
                p { class: "mu sm purpose-text", "{t(&locale, \"conceive.enough\")}" }
                if let Some(advice) = advice {
                    p { class: "sm purpose-text", "data-testid": "conceive-advice", "{advice}" }
                }
            } else {
                {period}
                {fertile}
                if method.is_some() && aim.shows_fertile() {
                    p { class: "mu sm purpose-text", "{t(&locale, \"prevent.warning\")}" }
                }
            }
            if let Some(from_test) = from_test {
                p { class: "mu sm purpose-text", "data-testid": "from-test", "{from_test}" }
            }
            div { class: "mu sm", style: "margin-top:8px;",
                {basis}
                ConfidenceTag { locale: locale.clone(), confidence: f.confidence }
            }
        }
    }
}

fn next_period_sub(locale: &str, f: &Forecast, today: NaiveDate) -> String {
    let base = match f.next_period_range {
        Some((s, e)) => format_range(locale, s, e, today),
        None => format_date(locale, f.next_period, today),
    };
    let len = period_length_display(locale, f);
    format!("{base} · {len}")
}

/// The heading. Back to the cycle as soon as the pregnancy has ended, not only
/// when the period is back.
fn title_key(aim: &Aim) -> &'static str {
    if aim.pregnant().is_some() { "today.title_pregnant" } else { "today.title" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use menstrual_core::model::Flow;
    use menstrual_core::predictions::cycle_ring_state;

    #[test]
    fn heading_names_the_pregnancy_only_while_it_lasts() {
        let start = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        for purpose in [Purpose::Cycle, Purpose::Conceive, Purpose::Prevent] {
            assert_eq!(title_key(&Aim::default().switched(purpose, start, None)), "today.title");
        }
        let pregnant = Aim::default().switched(Purpose::Pregnant, start, None);
        assert_eq!(title_key(&pregnant), "today.title_pregnant");
        let ended = pregnant.ended(start + Duration::days(30));
        assert!(ended.paused(), "the period is not back yet");
        assert_eq!(title_key(&ended), "today.title");
    }

    #[test]
    fn phase_display_marks_estimates_including_future_expected_period() {
        assert_eq!(phase_display("en", CyclePhase::Period, false), "Period");
        assert_eq!(phase_display("de", CyclePhase::Period, false), "Periode");
        assert_eq!(phase_display("en", CyclePhase::Period, true), "Period, estimate");
        assert_eq!(phase_display("de", CyclePhase::Period, true), "Periode, Schätzung");
        let fert_en = phase_display("en", CyclePhase::Fertile, true);
        assert!(fert_en.to_lowercase().contains("estimate"), "got {fert_en}");
        let fert_de = phase_display("de", CyclePhase::Fertile, true);
        assert!(fert_de.to_lowercase().contains("schätzung"), "got {fert_de}");
        let luteal_en = phase_display("en", CyclePhase::Luteal, true);
        assert!(luteal_en.to_lowercase().contains("estimate"), "got {luteal_en}");
        let late_en = phase_display("en", CyclePhase::Late, false);
        assert!(!late_en.to_lowercase().contains("luteal"), "got {late_en}");
    }

    #[test]
    fn ring_arc_geometry_is_valid_for_short_standard_and_long_cycles() {
        for total in [14u32, 21, 28, 42, 60] {
            for (from, to) in [(1, 1), (1, 5), (6, 8), (1, total)] {
                if to <= total {
                    let arc = CycleArc {
                        from_day: from,
                        to_day: to,
                        phase: CyclePhase::Period,
                        estimated: false,
                    };
                    let d = ring_arc_path(&arc, total);
                    assert!(d.starts_with('M') && d.contains(" A126 126 0 "), "bad arc {d}");
                    assert!(!d.contains("NaN"), "NaN in arc {d}");
                }
            }
            let (kx, ky) = ring_knob_offset(1, total);
            assert!(kx.is_finite() && ky.is_finite());
        }
    }

    #[test]
    fn each_expected_period_day_has_its_own_mark() {
        for total in [21u32, 29, 45, 60] {
            for (from, to) in [(2, 2), (3, 4), (2, 6)] {
                let arc = CycleArc { from_day: from, to_day: to, phase: CyclePhase::Period, estimated: true };
                let marks = ring_expected_marks(&arc, total);
                assert_eq!(marks.len() as u32, to - from + 1);
                for (d, width) in marks {
                    assert!(!d.contains("NaN") && (6.0..=16.0).contains(&width), "{d} {width}");
                }
            }
        }
    }

    #[test]
    fn ring_payload_back_to_today_and_future_period_estimate() {
        let base = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let today = base;
        let mut l = DayLog::new(today, chrono::Utc::now().naive_utc());
        l.bleeding = true;
        l.flow = Flow::Moderate;
        let CycleRingState::Active(cycle) = cycle_ring_state(&[l], &Typical::default(), today) else {
            panic!("expected active cycle");
        };
        let cfg = build_ring_payload("en", &cycle, today, &HashSet::new());
        assert_eq!(cfg.days[0].phase_label, "Period"); // day 1 = today (observed)
        assert_eq!(cfg.days[1].phase_label, "Period, estimate"); // day 2 = future
        assert_eq!(cfg.days[2].phase_label, "Period, estimate"); // day 3 = future
        assert_eq!(cfg.days[2].btn_action, "now");
        assert_eq!(cfg.days[2].btn_label, "Back to today");
    }

    #[test]
    fn ring_selection_preserves_date_within_same_cycle_and_resets_on_new_cycle() {
        let start = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut logs = Vec::new();
        for d in 0..5 {
            let mut l = DayLog::new(start + Duration::days(d), chrono::Utc::now().naive_utc());
            l.bleeding = true;
            l.flow = Flow::Moderate;
            logs.push(l);
        }
        let CycleRingState::Active(cycle) = cycle_ring_state(&logs, &Typical::default(), today) else {
            panic!("expected active cycle");
        };
        let day12 = start + Duration::days(11);
        // Same cycle -> stays on day 12 after logging it.
        assert_eq!(resolve_ring_selection(Some(start), Some(day12), &cycle), 12);
        // Different previous cycle start -> resets to today (day 24).
        let old_start = start - Duration::days(28);
        assert_eq!(resolve_ring_selection(Some(old_start), Some(day12), &cycle), 24);
        // Selected date outside the ring -> resets to today.
        let out_of_range = start + Duration::days(40);
        assert_eq!(resolve_ring_selection(Some(start), Some(out_of_range), &cycle), 24);
        // Initial mount (no prior selection) -> starts on today.
        assert_eq!(resolve_ring_selection(None, None, &cycle), 24);
    }

    #[test]
    fn ring_hit_test_accepts_only_band_and_ignores_centre_and_corners() {
        // Centre (0, 0) and inner text disc -> ignored (scrolls normally).
        assert!(!is_on_ring_band(0.0, 0.0));
        assert!(!is_on_ring_band(0.3, 0.3));
        // Ring band at r ≈ 0.86 (126 / 146) -> accepted.
        assert!(is_on_ring_band(0.86, 0.0));
        assert!(is_on_ring_band(0.0, -0.86));
        // Outer square corners (r ≈ 1.41) -> ignored.
        assert!(!is_on_ring_band(1.0, 1.0));
    }
}
