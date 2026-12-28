//! App shell: top header, bottom navigation bar with elevated `+` button,
//! toast notifications with generation- and conflict-safe Undo, confetti save
//! burst, and shared store mutation helpers.

use std::sync::Mutex;

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::{DayLog, Flow};

use crate::i18n::t;
use crate::store::{Store, StoreError};
use crate::ui::icons::{LeafMark, ProtoIcon, ProtoIconSvg};

/// Responsive layout tier derived from viewport size in `rem` (so 200% text
/// scales thresholds down proportionally).
///
/// - `Compact`: `< 40rem` (`< 640 px` at 100% text) — phone layout, unchanged.
/// - `MediumNarrow`: `40rem .. 46rem` (`640–735 px`) — side rail, single-column
///   cards and page-by-page settings so long words in German/French/Russian stay
///   comfortable.
/// - `Medium`: `>= 46rem` and (`< 68.75rem` or `height < 33.75rem`) — side rail,
///   two-column screens and split settings.
/// - `Wide`: `>= 68.75rem` (`>= 1100 px`) and `height >= 33.75rem` (`>= 540 px`)
///   — labelled sidebar, spacious grids and docked log side panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutSize {
    #[default]
    Compact,
    MediumNarrow,
    Medium,
    Wide,
}

pub(crate) const COMPACT_BREAKPOINT_REM: f64 = 40.0;
pub(crate) const SPLIT_BREAKPOINT_REM: f64 = 46.0;
pub(crate) const WIDE_BREAKPOINT_REM: f64 = 68.75;
pub(crate) const WIDE_MIN_HEIGHT_REM: f64 = 33.75;

/// Classify the current viewport in `rem` units into a [`LayoutSize`].
pub(crate) fn classify_layout(width_rem: f64, height_rem: f64) -> LayoutSize {
    if !width_rem.is_finite() || !height_rem.is_finite() || width_rem < COMPACT_BREAKPOINT_REM {
        LayoutSize::Compact
    } else if width_rem >= WIDE_BREAKPOINT_REM && height_rem >= WIDE_MIN_HEIGHT_REM {
        LayoutSize::Wide
    } else if width_rem >= SPLIT_BREAKPOINT_REM {
        LayoutSize::Medium
    } else {
        LayoutSize::MediumNarrow
    }
}

/// Tracks the active [`LayoutSize`] across viewport resizes while ignoring
/// height-only changes (such as an on-screen keyboard opening) whenever a
/// text field currently has focus.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LayoutTracker {
    last_width_px: Option<f64>,
    frozen_height_px: Option<f64>,
}

impl LayoutTracker {
    pub(crate) fn update(
        &mut self,
        width_px: f64,
        height_px: f64,
        root_px: f64,
        text_focused: bool,
    ) -> LayoutSize {
        if !width_px.is_finite() || !height_px.is_finite() {
            return LayoutSize::Compact;
        }
        let root = if root_px.is_finite() && root_px > 0.0 {
            root_px
        } else {
            16.0
        };
        let width_changed = self
            .last_width_px
            .is_none_or(|prev| (width_px - prev).abs() > 1.0);
        let effective_height_px = if text_focused && !width_changed {
            self.frozen_height_px.unwrap_or(height_px)
        } else {
            self.last_width_px = Some(width_px);
            self.frozen_height_px = Some(height_px);
            height_px
        };
        classify_layout(width_px / root, effective_height_px / root)
    }
}

impl LayoutSize {
    pub(crate) fn is_compact(self) -> bool {
        self == LayoutSize::Compact
    }

    pub(crate) fn uses_side_nav(self) -> bool {
        self != LayoutSize::Compact
    }

    pub(crate) fn is_wide(self) -> bool {
        self == LayoutSize::Wide
    }

    pub(crate) fn supports_settings_split(self) -> bool {
        matches!(self, LayoutSize::Medium | LayoutSize::Wide)
    }

    pub(crate) fn data_attr(self) -> &'static str {
        match self {
            LayoutSize::Compact => "compact",
            LayoutSize::MediumNarrow => "medium-narrow",
            LayoutSize::Medium => "medium",
            LayoutSize::Wide => "wide",
        }
    }
}

/// Top-level tabs in the prototype v3 bottom bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Today,
    Calendar,
    Insights,
    Learn,
}

/// Snapshot of a save/clear operation so Undo restores the exact previous
/// state ONLY when:
/// 1. The store is still on the exact same dataset generation (never writes
///    demo data into real entries, never resurrects data after Delete all or
///    lock/unlock), AND
/// 2. The day in the store still matches what our save wrote (never overwrites
///    a newer change to the same day that arrived via sync in between).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoAction {
    pub date: NaiveDate,
    /// Dataset generation captured under the store lock at save time.
    pub generation: u64,
    /// Exact previous entry (`Some(old)` if existed, `None` if empty).
    pub previous: Option<DayLog>,
    /// Exact state written by our save (`Some(saved)` for upsert, `None` for delete).
    pub saved: Option<DayLog>,
}

/// Result of attempting to apply an [`UndoAction`].
#[derive(Debug)]
pub enum UndoOutcome {
    /// Day restored to its exact previous state.
    Restored,
    /// Dataset changed since the save (demo enter/exit, delete-all, lock/unlock).
    /// Nothing was written.
    DatasetChanged,
    /// The same day was modified externally (e.g. via P2P sync) after the save.
    /// Nothing was written.
    ModifiedExternally,
    /// Storage error while checking or applying Undo.
    Failed(StoreError),
}

/// Active toast shown above the bottom bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastState {
    pub id: u64,
    pub message: String,
    pub undo: Option<UndoAction>,
}

/// True when a day carries no user-entered fields at all (no bleeding, no
/// flow, no symptoms, no mood, no note, no custom extra attributes).
pub(crate) fn is_log_empty(log: &DayLog) -> bool {
    !log.bleeding
        && log.flow == Flow::None
        && log.symptoms.is_empty()
        && log.mood.is_empty()
        && log.notes.is_empty()
        && log.extra.is_empty()
}

/// Compare two optional day entries on their user-visible data fields
/// (ignoring `updated_at` timestamps).
pub(crate) fn day_content_eq(a: Option<&DayLog>, b: Option<&DayLog>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.date == y.date
                && x.bleeding == y.bleeding
                && x.flow == y.flow
                && x.symptoms == y.symptoms
                && x.mood == y.mood
                && x.notes == y.notes
                && x.extra == y.extra
                && x.predicted == y.predicted
        }
        _ => false,
    }
}

/// Whether a save should trigger the small celebratory burst:
/// never celebrate when deleting/clearing a day or when the edit only removed
/// previously logged data without adding anything new.
pub(crate) fn should_celebrate_save(previous: Option<&DayLog>, saved: Option<&DayLog>) -> bool {
    let Some(new) = saved else {
        return false;
    };
    if is_log_empty(new) {
        return false;
    }
    let Some(old) = previous else {
        return true;
    };
    // Did the user add or increase anything, or set/change a value?
    let added_bleeding = new.bleeding && (!old.bleeding || new.flow != old.flow);
    let added_mood = !new.mood.is_empty() && new.mood != old.mood;
    let added_symptom = new.symptoms.iter().any(|s| !old.symptoms.contains(s));
    let added_note = !new.notes.is_empty() && new.notes != old.notes && new.notes.len() >= old.notes.len();
    let added_extra = new.extra.iter().any(|(k, v)| old.extra.get(k) != Some(v));
    added_bleeding || added_mood || added_symptom || added_note || added_extra
}

/// Save `next` into `store`, or delete `date` when `next` has no remaining
/// fields (`is_log_empty`). Captures the exact previous entry and dataset
/// generation under the same store lock and returns a ready-to-use [`UndoAction`].
pub(crate) fn save_day_with_undo(
    store: &Mutex<Store>,
    date: NaiveDate,
    next: DayLog,
) -> (Result<(UndoAction, bool), StoreError>, Vec<DayLog>) {
    let outcome = {
        let mut guard = store.lock().unwrap();
        let generation = guard.data_generation();
        let previous = match guard.day_by_date(date) {
            Ok(p) => p,
            Err(e) => return (Err(e), Vec::new()),
        };
        if is_log_empty(&next) {
            match guard.delete_day(date) {
                Ok(()) => Ok((
                    UndoAction {
                        date,
                        generation,
                        previous,
                        saved: None,
                    },
                    false,
                )),
                Err(e) => Err(e),
            }
        } else {
            let celebrate = should_celebrate_save(previous.as_ref(), Some(&next));
            let saved_copy = next.clone();
            match guard.upsert(next) {
                Ok(()) => Ok((
                    UndoAction {
                        date,
                        generation,
                        previous,
                        saved: Some(saved_copy),
                    },
                    celebrate,
                )),
                Err(e) => Err(e),
            }
        }
    };
    let days = {
        let guard = store.lock().unwrap();
        guard.all_days().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not load data from cache");
            Vec::new()
        })
    };
    (outcome, days)
}

/// Clear `date` from `store`, capturing the exact previous entry and dataset
/// generation under the same store lock.
pub(crate) fn clear_day_with_undo(
    store: &Mutex<Store>,
    date: NaiveDate,
) -> (Result<UndoAction, StoreError>, Vec<DayLog>) {
    let outcome = {
        let mut guard = store.lock().unwrap();
        let generation = guard.data_generation();
        let previous = match guard.day_by_date(date) {
            Ok(p) => p,
            Err(e) => return (Err(e), Vec::new()),
        };
        match guard.delete_day(date) {
            Ok(()) => Ok(UndoAction {
                date,
                generation,
                previous,
                saved: None,
            }),
            Err(e) => Err(e),
        }
    };
    let days = {
        let guard = store.lock().unwrap();
        guard.all_days().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not load data from cache");
            Vec::new()
        })
    };
    (outcome, days)
}

/// Restore the exact pre-save state for `action.date` in the CRDT, checking
/// both dataset generation and concurrent same-day changes under the same
/// store lock as the write.
pub(crate) fn apply_undo(
    store: &Mutex<Store>,
    action: &UndoAction,
) -> (UndoOutcome, Vec<DayLog>) {
    let outcome = {
        let mut guard = store.lock().unwrap();
        if guard.is_locked() || guard.data_generation() != action.generation {
            UndoOutcome::DatasetChanged
        } else {
            match guard.day_by_date(action.date) {
                Err(e) => UndoOutcome::Failed(e),
                Ok(current) => {
                    if !day_content_eq(current.as_ref(), action.saved.as_ref()) {
                        UndoOutcome::ModifiedExternally
                    } else {
                        let res = match &action.previous {
                            Some(prev) => guard.upsert(prev.clone()),
                            None => guard.delete_day(action.date),
                        };
                        match res {
                            Ok(()) => UndoOutcome::Restored,
                            Err(e) => UndoOutcome::Failed(e),
                        }
                    }
                }
            }
        }
    };
    let days = {
        let guard = store.lock().unwrap();
        if guard.is_locked() {
            Vec::new()
        } else {
            guard.all_days().unwrap_or_else(|e| {
                tracing::warn!(error = %e, "could not load data from cache");
                Vec::new()
            })
        }
    };
    (outcome, days)
}

/// Trigger the small celebratory confetti burst (prototype v3 `burst()`).
/// Strictly respects `prefers-reduced-motion: reduce` and skips when hidden.
pub(crate) fn trigger_save_burst(on_today: bool) {
    let y_px = if on_today { 235 } else { 520 };
    let script = format!(
        r#"(function(){{
  if (document.hidden) return;
  if (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  var root = document.querySelector('.app-shell');
  if (!root || root.classList.contains('animations-paused')) return;
  var cols = ['var(--p)','var(--f)','var(--o)','var(--l)'];
  var ring = document.querySelector('.ring-wrap');
  var cx = null, cy = null;
  if (ring) {{
    var rect = ring.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) {{
      cx = rect.left + rect.width / 2 - 5;
      cy = rect.top + rect.height / 2 - 5;
    }}
  }}
  for (var k = 0; k < 24; k++) {{
    var el = document.createElement('i');
    var a = Math.random() * 6.28318;
    var r = 65 + Math.random() * 140;
    el.className = 'suvea-pt';
    el.style.left = cx !== null ? cx.toFixed(1) + 'px' : 'calc(50% - 5px)';
    el.style.top = cy !== null ? cy.toFixed(1) + 'px' : '{y_px}px';
    el.style.background = cols[k % 4];
    el.style.setProperty('--bx', (Math.cos(a) * r).toFixed(1) + 'px');
    el.style.setProperty('--by', (Math.sin(a) * r).toFixed(1) + 'px');
    root.appendChild(el);
    setTimeout((function(node){{ return function(){{ node.remove(); }}; }})(el), 980);
  }}
  if (ring) {{
    ring.classList.remove('ring-pulse');
    void ring.offsetWidth;
    ring.classList.add('ring-pulse');
  }}
}})()"#
    );
    let _ = dioxus::document::eval(&script);
}

/// Page header: title, optional subtitle, and top-right settings button on
/// compact viewports (on medium/wide viewports Settings lives in the rail/sidebar
/// so there is never a duplicate button or testid).
#[component]
pub fn PageHeader(
    title: String,
    subtitle: String,
    settings_label: String,
    on_settings: Callback<()>,
) -> Element {
    let uses_side_nav = try_use_context::<Signal<LayoutSize>>()
        .map(|s| s().uses_side_nav())
        .unwrap_or(false);
    rsx! {
        header { class: "top",
            div { class: "top-text",
                h1 { class: "hi", style: "margin:0;", "{title}" }
                if !subtitle.is_empty() {
                    div { class: "mu", "{subtitle}" }
                }
            }
            if !uses_side_nav {
                button {
                    class: "rb",
                    "data-testid": "settings",
                    aria_label: "{settings_label}",
                    title: "{settings_label}",
                    onclick: move |_| on_settings.call(()),
                    ProtoIconSvg { icon: ProtoIcon::Set }
                }
            }
        }
    }
}

/// Adaptive primary navigation:
/// - Compact (`< 40rem`): prototype v3 floating bottom bar (unchanged).
/// - Medium (`40rem .. 68.75rem` or short landscape): vertical left rail with
///   `+`, four tabs, and Settings at the bottom.
/// - Wide (`>= 68.75rem` and `>= 33.75rem` tall): full labelled sidebar.
#[component]
pub fn BottomNav(
    active: Tab,
    settings_active: bool,
    locale: String,
    on_select: Callback<Tab>,
    on_log_today: Callback<()>,
    on_settings: Callback<()>,
) -> Element {
    let layout = try_use_context::<Signal<LayoutSize>>()
        .map(|s| s())
        .unwrap_or_default();
    let log_label = t(&locale, "add.day");
    let settings_label = t(&locale, "menu.settings");
    let tab_current = |tab: Tab| (!settings_active && active == tab).then_some("page");

    if layout.is_compact() {
        return rsx! {
            div { class: "nav-wrap",
                nav { class: "nav", aria_label: "{t(&locale, \"nav.label\")}",
                    button {
                        "data-testid": "nav-today",
                        aria_current: if active == Tab::Today { Some("page") } else { None },
                        onclick: move |_| on_select.call(Tab::Today),
                        ProtoIconSvg { icon: ProtoIcon::Today }
                        span { "{t(&locale, \"nav.today\")}" }
                    }
                    button {
                        "data-testid": "nav-calendar",
                        aria_current: if active == Tab::Calendar { Some("page") } else { None },
                        onclick: move |_| on_select.call(Tab::Calendar),
                        ProtoIconSvg { icon: ProtoIcon::Cal }
                        span { "{t(&locale, \"nav.calendar\")}" }
                    }
                    button {
                        class: "fab",
                        "data-testid": "nav-log",
                        aria_label: "{log_label}",
                        title: "{log_label}",
                        onclick: move |_| on_log_today.call(()),
                        ProtoIconSvg { icon: ProtoIcon::Plus }
                    }
                    button {
                        "data-testid": "nav-insights",
                        aria_current: if active == Tab::Insights { Some("page") } else { None },
                        onclick: move |_| on_select.call(Tab::Insights),
                        ProtoIconSvg { icon: ProtoIcon::Ins }
                        span { "{t(&locale, \"nav.insights\")}" }
                    }
                    button {
                        "data-testid": "nav-learn",
                        aria_current: if active == Tab::Learn { Some("page") } else { None },
                        onclick: move |_| on_select.call(Tab::Learn),
                        ProtoIconSvg { icon: ProtoIcon::Learn }
                        span { "{t(&locale, \"nav.learn\")}" }
                    }
                }
            }
        };
    }

    let is_wide = layout.is_wide();
    rsx! {
        div { class: "nav-wrap",
            nav { class: "nav", aria_label: "{t(&locale, \"nav.label\")}",
                div { class: "nav-brand", aria_hidden: "true",
                    LeafMark {}
                    if is_wide {
                        span { class: "nav-brand-name", "{t(&locale, \"app.title\")}" }
                    }
                }
                button {
                    class: "fab",
                    "data-testid": "nav-log",
                    aria_label: if is_wide { None } else { Some(log_label.as_str()) },
                    title: "{log_label}",
                    onclick: move |_| on_log_today.call(()),
                    ProtoIconSvg { icon: ProtoIcon::Plus }
                    if is_wide {
                        span { class: "nav-fab-label", "{log_label}" }
                    }
                }
                div { class: "nav-items",
                    button {
                        "data-testid": "nav-today",
                        aria_current: tab_current(Tab::Today),
                        aria_label: "{t(&locale, \"nav.today\")}",
                        title: "{t(&locale, \"nav.today\")}",
                        onclick: move |_| on_select.call(Tab::Today),
                        ProtoIconSvg { icon: ProtoIcon::Today }
                        span { "{t(&locale, \"nav.today\")}" }
                    }
                    button {
                        "data-testid": "nav-calendar",
                        aria_current: tab_current(Tab::Calendar),
                        aria_label: "{t(&locale, \"nav.calendar\")}",
                        title: "{t(&locale, \"nav.calendar\")}",
                        onclick: move |_| on_select.call(Tab::Calendar),
                        ProtoIconSvg { icon: ProtoIcon::Cal }
                        span { "{t(&locale, \"nav.calendar\")}" }
                    }
                    button {
                        "data-testid": "nav-insights",
                        aria_current: tab_current(Tab::Insights),
                        aria_label: "{t(&locale, \"nav.insights\")}",
                        title: "{t(&locale, \"nav.insights\")}",
                        onclick: move |_| on_select.call(Tab::Insights),
                        ProtoIconSvg { icon: ProtoIcon::Ins }
                        span { "{t(&locale, \"nav.insights\")}" }
                    }
                    button {
                        "data-testid": "nav-learn",
                        aria_current: tab_current(Tab::Learn),
                        aria_label: "{t(&locale, \"nav.learn\")}",
                        title: "{t(&locale, \"nav.learn\")}",
                        onclick: move |_| on_select.call(Tab::Learn),
                        ProtoIconSvg { icon: ProtoIcon::Learn }
                        span { "{t(&locale, \"nav.learn\")}" }
                    }
                }
                button {
                    class: "nav-settings",
                    "data-testid": "settings",
                    aria_current: settings_active.then_some("page"),
                    aria_label: if is_wide { None } else { Some(settings_label.as_str()) },
                    title: "{settings_label}",
                    onclick: move |_| on_settings.call(()),
                    ProtoIconSvg { icon: ProtoIcon::Set }
                    span { "{settings_label}" }
                }
            }
        }
    }
}

/// Floating toast above the bottom bar with optional Undo action.
#[component]
pub fn ToastBanner(
    toast: Option<ToastState>,
    locale: String,
    on_undo: Callback<UndoAction>,
) -> Element {
    let Some(item) = toast else {
        return rsx! {};
    };
    let undo_label = t(&locale, "toast.undo");
    rsx! {
        div { class: "toast-wrap",
            div {
                key: "{item.id}",
                class: "toast",
                role: "status",
                aria_live: "polite",
                span { "{item.message}" }
                if let Some(action) = item.undo {
                    button {
                        "data-testid": "toast-undo",
                        onclick: move |_| on_undo.call(action.clone()),
                        "{undo_label}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use menstrual_core::model::Flow;
    use menstrual_core::symptom::Symptom;
    use menstrual_core::purpose::Purpose;

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!(
            "suvea-shell-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn undo_restores_exact_old_state_when_intervening_sync_touched_another_day() {
        let dir_a = tmp_dir("undo-diff-a");
        let dir_b = tmp_dir("undo-diff-b");
        let store_a = Mutex::new(Store::open(&dir_a).unwrap());
        let mut store_b = Store::open(&dir_b).unwrap();

        let d1 = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();

        let mut orig_d1 = DayLog::new(d1, Utc::now().naive_utc());
        orig_d1.bleeding = true;
        orig_d1.flow = Flow::Light;
        orig_d1.mood = "mood.okay".into();
        orig_d1.symptoms = vec![Symptom::Cramps];
        orig_d1.notes = "before edit".into();
        orig_d1.set_attr("custom_tag", serde_json::json!("keep-me"));
        store_a.lock().unwrap().upsert(orig_d1.clone()).unwrap();

        let mut edited_d1 = orig_d1.clone();
        edited_d1.flow = Flow::Heavy;
        edited_d1.mood = "mood.low".into();
        edited_d1.notes = "edited".into();
        let (res, _) = save_day_with_undo(&store_a, d1, edited_d1);
        let (undo_d1, _) = res.unwrap();

        let mut new_d2 = DayLog::new(d2, Utc::now().naive_utc());
        new_d2.mood = "mood.good".into();
        let (res, _) = save_day_with_undo(&store_a, d2, new_d2);
        let (undo_d2, _) = res.unwrap();

        // Peer sync arrives on a DIFFERENT day d3.
        let mut synced_d3 = DayLog::new(d3, Utc::now().naive_utc());
        synced_d3.notes = "from peer device".into();
        store_b.upsert(synced_d3).unwrap();
        let snap_b = store_b.export_snapshot().unwrap();
        store_a.lock().unwrap().import_snapshot(&snap_b).unwrap();

        let (outcome, days) = apply_undo(&store_a, &undo_d1);
        assert!(matches!(outcome, UndoOutcome::Restored));
        let got_d1 = days.iter().find(|l| l.date == d1).expect("d1 restored");
        assert_eq!(got_d1.flow, Flow::Light);
        assert_eq!(got_d1.mood, "mood.okay");
        assert_eq!(got_d1.symptoms, vec![Symptom::Cramps]);
        assert_eq!(got_d1.notes, "before edit");
        assert_eq!(got_d1.extra.get("custom_tag"), Some(&serde_json::json!("keep-me")));
        assert!(days.iter().any(|l| l.date == d3 && l.notes == "from peer device"));

        let (outcome, days) = apply_undo(&store_a, &undo_d2);
        assert!(matches!(outcome, UndoOutcome::Restored));
        assert!(!days.iter().any(|l| l.date == d2));
        assert!(days.iter().any(|l| l.date == d3 && l.notes == "from peer device"));

        drop(store_a);
        drop(store_b);
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn undo_refuses_to_overwrite_newer_sync_change_on_same_day() {
        let dir_a = tmp_dir("undo-same-a");
        let dir_b = tmp_dir("undo-same-b");
        let store_a = Mutex::new(Store::open(&dir_a).unwrap());
        let mut store_b = Store::open(&dir_b).unwrap();

        let d1 = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut orig = DayLog::new(d1, Utc::now().naive_utc());
        orig.notes = "original".into();
        store_a.lock().unwrap().upsert(orig.clone()).unwrap();

        let mut edited = orig.clone();
        edited.notes = "local edit".into();
        let (res, _) = save_day_with_undo(&store_a, d1, edited);
        let (undo, _) = res.unwrap();

        // Sync arrives modifying the SAME day d1 from another device.
        let mut peer_edit = DayLog::new(d1, Utc::now().naive_utc());
        peer_edit.notes = "newer from peer".into();
        peer_edit.mood = "mood.good".into();
        store_b.upsert(peer_edit).unwrap();
        // Ensure peer's state wins on merge by importing A into B first then updating B.
        let snap_a = store_a.lock().unwrap().export_snapshot().unwrap();
        store_b.import_snapshot(&snap_a).unwrap();
        let mut peer_newer = DayLog::new(d1, Utc::now().naive_utc());
        peer_newer.notes = "newer from peer".into();
        peer_newer.mood = "mood.good".into();
        store_b.upsert(peer_newer).unwrap();
        let snap_b = store_b.export_snapshot().unwrap();
        store_a.lock().unwrap().import_snapshot(&snap_b).unwrap();

        let (outcome, days) = apply_undo(&store_a, &undo);
        assert!(
            matches!(outcome, UndoOutcome::ModifiedExternally),
            "expected ModifiedExternally, got {outcome:?}"
        );
        let got = days.iter().find(|l| l.date == d1).unwrap();
        assert_eq!(got.notes, "newer from peer");
        assert_eq!(got.mood, "mood.good");

        drop(store_a);
        drop(store_b);
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn undo_writes_nothing_across_demo_exit_demo_start_delete_all_and_lock_unlock() {
        let dir = tmp_dir("undo-boundaries");
        let store = Mutex::new(Store::open(&dir).unwrap());
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();

        // 1. Demo exit: save inside demo, exit demo, press Undo -> real entries stay empty.
        let sample = crate::demo::demo(Purpose::Cycle, d).logs;
        store.lock().unwrap().enter_demo(&sample, Default::default()).unwrap();
        let mut demo_note = DayLog::new(d, Utc::now().naive_utc());
        demo_note.notes = "demo note".into();
        let (undo_demo, _) = save_day_with_undo(&store, d, demo_note).0.unwrap();
        store.lock().unwrap().exit_demo().unwrap();
        let (outcome, days) = apply_undo(&store, &undo_demo);
        assert!(matches!(outcome, UndoOutcome::DatasetChanged));
        assert!(days.is_empty(), "demo Undo leaked into real entries: {days:?}");

        // 2. Demo start: save real entry, enter demo, press Undo -> demo unchanged.
        let mut real_note = DayLog::new(d, Utc::now().naive_utc());
        real_note.notes = "real note".into();
        let (undo_real, _) = save_day_with_undo(&store, d, real_note).0.unwrap();
        store.lock().unwrap().enter_demo(&sample, Default::default()).unwrap();
        let before_demo = store.lock().unwrap().all_days().unwrap();
        let (outcome, days) = apply_undo(&store, &undo_real);
        assert!(matches!(outcome, UndoOutcome::DatasetChanged));
        assert_eq!(days, before_demo);
        store.lock().unwrap().exit_demo().unwrap();

        // 3. Delete all data: clear day -> Delete all -> press Undo -> deleted note stays gone.
        let (undo_clear, _) = clear_day_with_undo(&store, d);
        let undo_clear = undo_clear.unwrap();
        store.lock().unwrap().delete_all_data().unwrap();
        let (outcome, days) = apply_undo(&store, &undo_clear);
        assert!(matches!(outcome, UndoOutcome::DatasetChanged));
        assert!(days.is_empty(), "Undo resurrected data after delete_all_data");

        // 4. Lock and unlock: save -> lock -> unlock -> stale Undo writes nothing.
        let pass = b"correct horse";
        store.lock().unwrap().setup_lock(pass).unwrap();
        let mut before_lock = DayLog::new(d, Utc::now().naive_utc());
        before_lock.notes = "before lock".into();
        let (undo_lock, _) = save_day_with_undo(&store, d, before_lock).0.unwrap();
        store.lock().unwrap().lock().unwrap();
        let (outcome_locked, _) = apply_undo(&store, &undo_lock);
        assert!(matches!(outcome_locked, UndoOutcome::DatasetChanged));
        store.lock().unwrap().unlock(pass).unwrap();
        let (outcome_after_unlock, days) = apply_undo(&store, &undo_lock);
        assert!(matches!(outcome_after_unlock, UndoOutcome::DatasetChanged));
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "before lock");

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_empty_day_deletes_entry_and_never_celebrates_removals() {
        let dir = tmp_dir("empty-delete");
        let store = Mutex::new(Store::open(&dir).unwrap());
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();

        let mut with_mood = DayLog::new(d, Utc::now().naive_utc());
        with_mood.mood = "mood.good".into();
        let (res, days) = save_day_with_undo(&store, d, with_mood.clone());
        let (_, celebrate_add) = res.unwrap();
        assert!(celebrate_add);
        assert_eq!(days.len(), 1);

        // Removing the mood leaves no fields -> deletes the day cleanly, no confetti.
        let cleared = DayLog::new(d, Utc::now().naive_utc());
        assert!(is_log_empty(&cleared));
        let (res, days) = save_day_with_undo(&store, d, cleared);
        let (undo_empty, celebrate_del) = res.unwrap();
        assert!(!celebrate_del, "removing mood must not celebrate");
        assert!(days.is_empty(), "empty entry must be deleted, not stored");
        assert_eq!(undo_empty.saved, None);
        assert_eq!(undo_empty.previous.as_ref().map(|l| l.mood.as_str()), Some("mood.good"));

        // Removing one symptom while keeping another also must not celebrate.
        let mut two_syms = DayLog::new(d, Utc::now().naive_utc());
        two_syms.symptoms = vec![Symptom::Cramps, Symptom::Fatigue];
        let mut one_sym = two_syms.clone();
        one_sym.symptoms = vec![Symptom::Cramps];
        assert!(!should_celebrate_save(Some(&two_syms), Some(&one_sym)));

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_classification_follows_rem_width_height_and_text_scale() {
        // 100% text (16 px root)
        let at_100 = |w: f64, h: f64| classify_layout(w / 16.0, h / 16.0);
        assert_eq!(at_100(390.0, 844.0), LayoutSize::Compact);
        assert_eq!(at_100(639.0, 900.0), LayoutSize::Compact);
        assert_eq!(at_100(640.0, 900.0), LayoutSize::MediumNarrow);
        assert_eq!(at_100(700.0, 900.0), LayoutSize::MediumNarrow);
        assert_eq!(at_100(820.0, 1180.0), LayoutSize::Medium);
        // Phone in landscape (wide enough for rail, too short for tall Wide sidebar)
        assert_eq!(at_100(844.0, 390.0), LayoutSize::Medium);
        assert_eq!(at_100(1180.0, 420.0), LayoutSize::Medium);
        // Tablet landscape & PC
        assert_eq!(at_100(1180.0, 820.0), LayoutSize::Wide);
        assert_eq!(at_100(1440.0, 900.0), LayoutSize::Wide);
        // 200% text (32 px root): tablet portrait drops to Compact, PC drops to MediumNarrow
        let at_200 = |w: f64, h: f64| classify_layout(w / 32.0, h / 32.0);
        assert_eq!(at_200(820.0, 1180.0), LayoutSize::Compact);
        assert_eq!(at_200(1180.0, 820.0), LayoutSize::Compact);
        assert_eq!(at_200(1440.0, 900.0), LayoutSize::MediumNarrow);
    }

    #[test]
    fn height_only_resize_while_text_focused_keeps_layout_frozen() {
        let mut tracker = LayoutTracker::default();
        assert_eq!(tracker.update(1180.0, 820.0, 16.0, false), LayoutSize::Wide);
        // On-screen keyboard shrinks height to 420 px while note has focus: stays Wide.
        assert_eq!(tracker.update(1180.0, 420.0, 16.0, true), LayoutSize::Wide);
        // Once focus leaves the text field, the real height applies.
        assert_eq!(tracker.update(1180.0, 420.0, 16.0, false), LayoutSize::Medium);
        // Restoring height returns to Wide.
        assert_eq!(tracker.update(1180.0, 820.0, 16.0, false), LayoutSize::Wide);
        // Width change while focused (e.g. rotating tablet or narrowing desktop window)
        // still updates the layout.
        assert_eq!(tracker.update(820.0, 420.0, 16.0, true), LayoutSize::Medium);
    }

    #[test]
    fn undo_writes_nothing_after_import() {
        let dir = tmp_dir("undo-import");
        let store = Mutex::new(Store::open(&dir).unwrap());
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();

        let mut local = DayLog::new(d1, Utc::now().naive_utc());
        local.notes = "before import".into();
        let (undo_before_import, _) = save_day_with_undo(&store, d1, local).0.unwrap();

        // Importing a bundle advances `data_generation` so pre-import Undo
        // cannot revert or overwrite across an import boundary.
        let mut imported = DayLog::new(d2, Utc::now().naive_utc());
        imported.bleeding = true;
        imported.flow = Flow::Heavy;
        store.lock().unwrap().import_days(&[imported]).unwrap();

        let (outcome, days) = apply_undo(&store, &undo_before_import);
        assert!(matches!(outcome, UndoOutcome::DatasetChanged));
        assert_eq!(days.len(), 2);
        assert!(days.iter().any(|l| l.date == d1 && l.notes == "before import"));
        assert!(days.iter().any(|l| l.date == d2 && l.bleeding));

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
