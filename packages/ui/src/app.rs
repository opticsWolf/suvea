//! Root component. Wires theme + locale signals, reads/writes app data through
//! the [`store::Store`] (CRDT source of truth + read cache + disk), shows the
//! forecast, and demonstrates export. The calendar grid is a scaffold
//! placeholder to be filled in the next UI phase.
//!
//! P2P sync: a background thread runs the pairing/sync runtime
//! (`crate::sync`); the view sees it through thread-safe signals (status,
//! pairing state, days, device-list version) and a handle for pairing,
//! removal and sync actions. Device state lives in the encrypted snapshot
//! container, never in a side file.
//! Data flow: user edits -> `Store::upsert` (writes the entries document, persists
//! the snapshot, rebuilds the `rusqlite` cache) -> the view signal is re-seeded
//! from the cache -> forecast + calendar re-render.
//!
//! Note: Dioxus `rsx!` uses braced syntax (`div { class: "x", child }`), not
//! HTML `<div class="x">`. Dynamic children must be wrapped in braces:
//! `{ expr }`.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::local_today;
use menstrual_core::model::DayLog;
use menstrual_core::purpose::{Aim, Purpose};
use menstrual_core::predictions::{period_starts, Typical};
use menstrual_core::reminders::{reminders_due, Reminder, ReminderKind, ReminderSettings};

use crate::i18n::{format_date, format_timestamp, normalize_locale, t, t_plural_small};
use crate::lock::{
    biometric_kind_name, AutoLockEvent, AutoLockHandle, AutoLockState, LockPlatform, LockScreen,
};
use crate::share::{ExportFormat, FileSharer};
use crate::store::{OpenFailure, Store, StoreError};
use crate::sync::{spawn as spawn_sync, PairingUiState, SyncStatus};
use crate::theme::{Appearance, Theme};
use crate::ui::actions::{
    enter_demo_action, exit_demo_action, start_lock_setup_action, FileSharerWrapper,
    SyncHandleWrapper,
};
use crate::ui::calendar::CalendarScreen;
use crate::ui::first_start::{offers_biometrics, should_show_first_start, FirstStartScreen};
use crate::ui::fonts::font_face_css;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::contacts::{Contacts, ContactsScreen};
use crate::ui::insights::InsightsScreen;
use crate::ui::learn::{ArticleLink, LearnScreen, StoryViewer};
use crate::ui::log_sheet::LogSheet;
use crate::ui::purpose::PurposeScreen;
use crate::ui::settings::data::{DataScreen, DataSheet};
use crate::ui::settings::devices::{with_device_name, DevicesScreen, PairSheet};
use crate::ui::settings::licenses::LicensesScreen;
use crate::ui::settings::lock_settings::LockSettingsScreen;
use crate::ui::settings::reminders::RemindersScreen;
use crate::ui::settings::text_size::{use_text_size, TextSize};
use crate::views::forecast_for;
use crate::ui::report::{DoctorReport, ReportStep};
use crate::ui::settings::{SettingsHomeScreen, SettingsRoute};
use crate::ui::shell::{
    apply_undo, save_day_with_undo, trigger_save_burst, BottomNav, LayoutSize, LayoutTracker, Tab,
    ToastBanner, ToastState, UndoAction, UndoOutcome,
};
use crate::ui::today::TodayView;
use crate::ui::APP_CSS;
use menstrual_core::contact::Contact;

/// Resolve the persisted appearance setting into the runtime state.
fn appearance_from_prefs(prefs: &crate::prefs::Prefs) -> Appearance {
    Appearance {
        selected: Theme::from_saved(&prefs.theme),
        use_system_dark: prefs.use_system_dark,
        system_dark: false,
    }
}

/// Listen to the device's `prefers-color-scheme` while the app is open and
/// update the effective theme. Best-effort: targets without a DOM/matchMedia
/// simply keep the persisted choice.
fn watch_system_dark(mut appearance: Signal<Appearance>, mut theme: Signal<Theme>) {
    let script = r#"(async function(){
  if (!window.matchMedia) { dioxus.send(false); return; }
  var mq = window.matchMedia('(prefers-color-scheme: dark)');
  dioxus.send(!!mq.matches);
  function report(ev) { dioxus.send(!!ev.matches); }
  if (mq.addEventListener) { mq.addEventListener('change', report); }
  else if (mq.addListener) { mq.addListener(report); }
  await new Promise(function(){});
})()"#;
    let mut eval = dioxus::document::eval(script);
    spawn(async move {
        while let Ok(dark) = eval.recv::<bool>().await {
            let mut app = appearance();
            if app.system_dark != dark {
                app.system_dark = dark;
                appearance.set(app);
                theme.set(app.effective());
            }
        }
    });
}

/// Watch viewport dimensions in `rem` units (reacting to window resizes,
/// orientation turns, and 200% text scaling) so Rust and CSS (`data-layout`)
/// always agree, while freezing height-only layout changes (such as an
/// on-screen keyboard opening) and keeping the focused text field visible.
fn watch_layout_size(mut layout: Signal<LayoutSize>) {
    let script = r#"(async function(){
  if (window.__suveaLayoutCleanup) { try { window.__suveaLayoutCleanup(); } catch (e) {} }
  var lastKey = null;
  var blurTimer = null;
  var scrollTimer = null;
  var nonTextTypes = {
    button: 1, checkbox: 1, color: 1, file: 1, hidden: 1,
    image: 1, radio: 1, range: 1, reset: 1, submit: 1
  };
  function isTextField(el) {
    if (!el || el === document.body || el === document.documentElement) return false;
    if (el.isContentEditable) return true;
    var tag = el.tagName;
    if (tag === 'TEXTAREA') return true;
    if (tag === 'INPUT') {
      var t = (el.type || 'text').toLowerCase();
      return !nonTextTypes[t];
    }
    return false;
  }
  function scrollFocusedNow() {
    var cur = document.activeElement;
    if (!isTextField(cur)) return;
    var r = cur.getBoundingClientRect();
    if (r.height <= 0) return;
    var sc = cur.closest ? cur.closest('.sheet, .view') : null;
    if (sc) {
      var sr = sc.getBoundingClientRect();
      var pad = Math.min(16, Math.max(4, (sr.height - r.height) / 4));
      if (r.top < sr.top + pad) {
        sc.scrollTop -= (sr.top + pad - r.top);
      } else if (r.bottom > sr.bottom - pad) {
        sc.scrollTop += (r.bottom - (sr.bottom - pad));
      }
      return;
    }
    if (r.top < 2 || r.bottom > window.innerHeight - 2) {
      try { cur.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' }); }
      catch (e) {}
    }
  }
  function keepFocusedVisible() {
    if (!isTextField(document.activeElement)) return;
    requestAnimationFrame(scrollFocusedNow);
    if (scrollTimer) clearTimeout(scrollTimer);
    scrollTimer = setTimeout(scrollFocusedNow, 60);
  }
  function report(keepVisible) {
    var rootPx = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    var wPx = window.innerWidth;
    var hPx = window.innerHeight;
    var focused = isTextField(document.activeElement);
    var key = Math.round(wPx) + 'x' + Math.round(hPx) + '@' + Math.round(rootPx * 10) + ':' + (focused ? 1 : 0);
    if (key !== lastKey) {
      lastKey = key;
      try { dioxus.send([wPx, hPx, rootPx, focused]); } catch (e) {}
    }
    if (keepVisible && focused) keepFocusedVisible();
  }
  function onResize() { report(true); }
  function onFocusIn() {
    if (blurTimer) { clearTimeout(blurTimer); blurTimer = null; }
    report(true);
  }
  function onFocusOut() {
    if (blurTimer) clearTimeout(blurTimer);
    blurTimer = setTimeout(function() { blurTimer = null; report(false); }, 0);
  }
  report(false);
  window.addEventListener('resize', onResize, { passive: true });
  if (window.visualViewport) window.visualViewport.addEventListener('resize', onResize, { passive: true });
  document.addEventListener('focusin', onFocusIn, true);
  document.addEventListener('focusout', onFocusOut, true);
  var ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(onResize) : null;
  if (ro) ro.observe(document.documentElement);
  var mo = typeof MutationObserver !== 'undefined' ? new MutationObserver(onResize) : null;
  if (mo) mo.observe(document.documentElement, { attributes: true, attributeFilter: ['style', 'class'] });
  window.__suveaLayoutCleanup = function() {
    if (blurTimer) clearTimeout(blurTimer);
    if (scrollTimer) clearTimeout(scrollTimer);
    window.removeEventListener('resize', onResize);
    if (window.visualViewport) window.visualViewport.removeEventListener('resize', onResize);
    document.removeEventListener('focusin', onFocusIn, true);
    document.removeEventListener('focusout', onFocusOut, true);
    if (ro) ro.disconnect();
    if (mo) mo.disconnect();
  };
  await new Promise(function(){});
})()"#;
    let mut eval = dioxus::document::eval(script);
    spawn(async move {
        let mut tracker = LayoutTracker::default();
        while let Ok((w_px, h_px, root_px, text_focused)) =
            eval.recv::<(f64, f64, f64, bool)>().await
        {
            let next = tracker.update(w_px, h_px, root_px, text_focused);
            if *layout.peek() != next {
                layout.set(next);
            }
        }
    });
}

/// Decide whether a lifecycle change should cancel an active pairing code /
/// camera scan. Plain focus loss (e.g. clicking another desktop window or an
/// OS camera permission dialog) must NOT cancel; only hiding, minimising,
/// suspending to background, or locking cancels.
pub(crate) fn should_cancel_pairing(
    focused_only: bool,
    minimized: bool,
    suspended: bool,
    hidden: bool,
    permission_prompt_active: bool,
    locked: bool,
) -> bool {
    if locked {
        return true;
    }
    if permission_prompt_active {
        return false;
    }
    if focused_only {
        return false;
    }
    minimized || suspended || hidden
}

/// Non-blocking check for whether a passphrase lock is set up. Returns `None`
/// when the store mutex is currently held (e.g. during passphrase verification
/// or a save) so the UI timer and input handlers never freeze the window.
pub(crate) fn try_has_lock(store: &Arc<Mutex<Store>>) -> Option<bool> {
    match store.try_lock() {
        Ok(guard) => Some(guard.has_lock()),
        Err(_) => None,
    }
}

/// Events reported by the WebView visibility & input activity watcher.
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "t")]
enum PageActivityMsg {
    #[serde(rename = "input")]
    Input,
    #[serde(rename = "hidden")]
    Hidden { exempt: bool },
    #[serde(rename = "visible")]
    Visible,
    #[serde(rename = "permission")]
    Permission { active: bool, hidden: bool },
    #[serde(rename = "picker")]
    FilePicker { active: bool, hidden: bool },
}

/// Watch WebView visibility changes and user input (`pointerdown`, `keydown`,
/// `touchstart`, `wheel`, `input`, throttled to 1/s) so desktop inactivity
/// resets only on real input and mobile backgrounding locks immediately
/// (unless a camera permission dialog or file picker is open).
#[allow(clippy::too_many_arguments)]
fn watch_page_activity(
    sync: Arc<crate::sync::SyncHandle>,
    auto_lock: Arc<Mutex<AutoLockState>>,
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    selected: Signal<Option<NaiveDate>>,
    draft: Signal<Option<DayLog>>,
    pending_draft: Signal<Option<DayLog>>,
    locked: Signal<bool>,
    demo_mode: Signal<bool>,
    toast: Signal<Option<ToastState>>,
    mut page_hidden: Signal<bool>,
) {
    let script = r#"(async function(){
  var lastInput = 0;
  function isExempt() {
    return !!(window.__suveaPermissionPromptActive || window.__suveaFilePickerActive);
  }
  function onInput() {
    var now = Date.now();
    if (now - lastInput >= 1000) {
      lastInput = now;
      try { dioxus.send({ t: "input" }); } catch (e) {}
    }
  }
  function onVis() {
    if (document.hidden) {
      try { dioxus.send({ t: "hidden", exempt: isExempt() }); } catch (e) {}
    } else {
      try { dioxus.send({ t: "visible" }); } catch (e) {}
    }
  }
  function onPageHide() {
    try { dioxus.send({ t: "hidden", exempt: isExempt() }); } catch (e) {}
  }
  window.addEventListener("suvea-permission-prompt", function (ev) {
    var d = ev && ev.detail;
    var active = typeof d === "object" && d !== null ? !!d.active : !!d;
    var hidden = typeof d === "object" && d !== null ? !!d.hidden : !!document.hidden;
    try { dioxus.send({ t: "permission", active: active, hidden: hidden }); } catch (e) {}
  });
  document.addEventListener("click", function (ev) {
    var el = ev && ev.target;
    if (el && el.tagName === "INPUT" && el.type === "file") {
      window.__suveaFilePickerActive = true;
      try { dioxus.send({ t: "picker", active: true, hidden: !!document.hidden }); } catch (e) {}
      var clearPicker = function () {
        window.__suveaFilePickerActive = false;
        window.removeEventListener("focus", clearPicker);
        try { dioxus.send({ t: "picker", active: false, hidden: !!document.hidden }); } catch (e) {}
      };
      window.addEventListener("focus", clearPicker, { once: true });
    }
  }, { capture: true });
  ["pointerdown", "keydown", "touchstart", "wheel", "input"].forEach(function (ev) {
    document.addEventListener(ev, onInput, { passive: true, capture: true });
  });
  document.addEventListener("visibilitychange", onVis);
  window.addEventListener("pagehide", onPageHide);
  if (document.hidden) { onVis(); }
  await new Promise(function(){});
})()"#;
    let mut eval = dioxus::document::eval(script);
    spawn(async move {
        while let Ok(msg) = eval.recv::<PageActivityMsg>().await {
            let now = crate::lock::lock_clock_secs();
            let already_locked = locked();
            match msg {
                PageActivityMsg::Permission { active, hidden } => {
                    let Some(has_lock) =
                        (!already_locked).then(|| try_has_lock(&store())).flatten()
                    else {
                        if let Ok(mut st) = auto_lock.lock() {
                            let _ = st.step(
                                AutoLockEvent::PermissionPrompt(active),
                                now,
                                false,
                                already_locked,
                            );
                        }
                        continue;
                    };
                    let must_lock = auto_lock
                        .lock()
                        .map(|mut st| {
                            if !active && !hidden {
                                st.step(AutoLockEvent::Foregrounded, now, has_lock, already_locked)
                            } else {
                                st.step(
                                    AutoLockEvent::PermissionPrompt(active),
                                    now,
                                    has_lock,
                                    already_locked,
                                )
                            }
                        })
                        .unwrap_or(false);
                    if must_lock {
                        lock_and_clear_nonblocking(
                            store,
                            logs,
                            selected,
                            draft,
                            pending_draft,
                            locked,
                            demo_mode,
                            toast,
                            sync.as_ref(),
                        );
                    }
                }
                PageActivityMsg::FilePicker { active, hidden } => {
                    let Some(has_lock) =
                        (!already_locked).then(|| try_has_lock(&store())).flatten()
                    else {
                        if let Ok(mut st) = auto_lock.lock() {
                            let _ = st.step(
                                AutoLockEvent::FilePicker(active),
                                now,
                                false,
                                already_locked,
                            );
                        }
                        continue;
                    };
                    let must_lock = auto_lock
                        .lock()
                        .map(|mut st| {
                            if !active && !hidden {
                                st.step(AutoLockEvent::Foregrounded, now, has_lock, already_locked)
                            } else {
                                st.step(
                                    AutoLockEvent::FilePicker(active),
                                    now,
                                    has_lock,
                                    already_locked,
                                )
                            }
                        })
                        .unwrap_or(false);
                    if must_lock {
                        lock_and_clear_nonblocking(
                            store,
                            logs,
                            selected,
                            draft,
                            pending_draft,
                            locked,
                            demo_mode,
                            toast,
                            sync.as_ref(),
                        );
                    }
                }
                PageActivityMsg::Input => {
                    if already_locked {
                        continue;
                    }
                    let Some(has_lock) = try_has_lock(&store()) else {
                        continue;
                    };
                    let must_lock = auto_lock
                        .lock()
                        .map(|mut st| {
                            st.step(AutoLockEvent::UserInput, now, has_lock, already_locked)
                        })
                        .unwrap_or(false);
                    if must_lock {
                        lock_and_clear_nonblocking(
                            store,
                            logs,
                            selected,
                            draft,
                            pending_draft,
                            locked,
                            demo_mode,
                            toast,
                            sync.as_ref(),
                        );
                    }
                }
                PageActivityMsg::Hidden { exempt } => {
                    page_hidden.set(true);
                    let perm_active = exempt
                        || auto_lock
                            .lock()
                            .map(|st| {
                                st.permission_prompt_active() || st.biometric_prompt_active()
                            })
                            .unwrap_or(false);
                    if should_cancel_pairing(false, false, false, true, perm_active, already_locked)
                    {
                        sync.cancel_pairing();
                        crate::qr_scan::stop_scan();
                    }
                    if already_locked {
                        if let Ok(mut st) = auto_lock.lock() {
                            let _ = st.step(AutoLockEvent::Backgrounded, now, true, true);
                        }
                        continue;
                    }
                    let ev = if LockPlatform::current() == LockPlatform::Mobile {
                        AutoLockEvent::Backgrounded
                    } else {
                        AutoLockEvent::WindowInactive
                    };
                    let Some(has_lock) = try_has_lock(&store()) else {
                        if let Ok(mut st) = auto_lock.lock() {
                            let _ = st.step(ev, now, true, already_locked);
                        }
                        continue;
                    };
                    let must_lock = auto_lock
                        .lock()
                        .map(|mut st| st.step(ev, now, has_lock, already_locked))
                        .unwrap_or(false);
                    if must_lock {
                        lock_and_clear_nonblocking(
                            store,
                            logs,
                            selected,
                            draft,
                            pending_draft,
                            locked,
                            demo_mode,
                            toast,
                            sync.as_ref(),
                        );
                    }
                }
                PageActivityMsg::Visible => {
                    page_hidden.set(false);
                    if already_locked {
                        if let Ok(mut st) = auto_lock.lock() {
                            let _ = st.step(AutoLockEvent::Foregrounded, now, true, true);
                        }
                        continue;
                    }
                    let Some(has_lock) = try_has_lock(&store()) else {
                        if let Ok(mut st) = auto_lock.lock() {
                            let _ = st.step(AutoLockEvent::Foregrounded, now, true, already_locked);
                        }
                        continue;
                    };
                    let must_lock = auto_lock
                        .lock()
                        .map(|mut st| {
                            st.step(AutoLockEvent::Foregrounded, now, has_lock, already_locked)
                        })
                        .unwrap_or(false);
                    if must_lock {
                        lock_and_clear_nonblocking(
                            store,
                            logs,
                            selected,
                            draft,
                            pending_draft,
                            locked,
                            demo_mode,
                            toast,
                            sync.as_ref(),
                        );
                    }
                }
            }
        }
    });
}

/// Seed the view signal from the read cache.
pub(crate) fn seed_logs(store: &Signal<Arc<Mutex<Store>>>, logs: &mut Signal<Vec<DayLog>, SyncStorage>) {
    let store_value = (*store)();
    let first_seed = logs.read().is_empty();
    let days = {
        let guard = store_value.lock().unwrap();
        match guard.all_days() {
            Ok(days) => days,
            Err(StoreError::Locked) => Vec::new(),
            Err(e) => {
                tracing::warn!(error = %e, "could not load data from cache");
                Vec::new()
            }
        }
    };
    if first_seed {
        tracing::info!(days = days.len(), "seeded view from cache");
    }
    let mut g = logs.write();
    *g = days;
}

/// Whether `draft` has user-entered changes relative to the stored `existing`
/// entry for that day (ignoring `updated_at`, which changes when opening an
/// empty editor).
pub(crate) fn draft_has_unsaved_changes(draft: &DayLog, existing: Option<&DayLog>) -> bool {
    match existing {
        Some(saved) => {
            draft.bleeding != saved.bleeding
                || draft.flow != saved.flow
                || draft.symptoms != saved.symptoms
                || draft.mood != saved.mood
                || draft.notes != saved.notes
                || draft.extra != saved.extra
        }
        None => {
            draft.bleeding
                || draft.flow != menstrual_core::model::Flow::None
                || !draft.symptoms.is_empty()
                || !draft.mood.is_empty()
                || !draft.notes.is_empty()
                || !draft.extra.is_empty()
        }
    }
}

/// Save any unsaved day-editor draft into the encrypted `store` before locking.
///
/// - If saving succeeds, returns `Ok(None)` (the draft is safely encrypted on disk).
/// - If saving fails, returns `Ok(Some(draft))` so the caller keeps the draft
///   **only in memory** of the locked session (never plaintext on disk) and
///   offers it again after unlocking.
/// - Always locks `store` when a lock exists.
pub(crate) fn lock_store_preserving_draft(
    store: &mut Store,
    draft: Option<DayLog>,
) -> Result<Option<DayLog>, StoreError> {
    if !store.has_lock() {
        return Ok(None);
    }
    let mut stashed = None;
    if !store.is_locked() && !store.is_demo() {
        if let Some(d) = draft {
            let existing = store
                .all_days()
                .ok()
                .and_then(|days| days.into_iter().find(|l| l.date == d.date));
            if draft_has_unsaved_changes(&d, existing.as_ref()) {
                if let Err(e) = store.upsert(d.clone()) {
                    tracing::warn!(
                        error = %e,
                        "could not save unsaved day draft before locking; holding in memory only"
                    );
                    stashed = Some(d);
                }
            }
        }
    }
    store.lock()?;
    Ok(stashed)
}

/// Clear all plaintext entry data (including any Undo toast holding an old
/// note) from the view state.
pub(crate) fn clear_entry_view(
    logs: &mut Vec<DayLog>,
    draft: &mut Option<DayLog>,
    selected: &mut Option<NaiveDate>,
    toast: &mut Option<ToastState>,
) {
    logs.clear();
    *draft = None;
    *selected = None;
    *toast = None;
}

/// Lock the store when a passphrase lock exists, save any unsaved day editor
/// draft to the encrypted store (or keep it only in memory if saving fails),
/// drop every plaintext entry from the view signals, stop camera/pairing/sync,
/// and unmount all open panels by flipping `locked` to `true`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lock_and_clear(
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    selected: Signal<Option<NaiveDate>>,
    draft: Signal<Option<DayLog>>,
    pending_draft: Signal<Option<DayLog>>,
    locked: Signal<bool>,
    demo_mode: Signal<bool>,
    toast: Signal<Option<ToastState>>,
    sync: &crate::sync::SyncHandle,
) -> bool {
    lock_and_clear_impl(
        store,
        logs,
        selected,
        draft,
        pending_draft,
        locked,
        demo_mode,
        toast,
        sync,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn lock_and_clear_nonblocking(
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    selected: Signal<Option<NaiveDate>>,
    draft: Signal<Option<DayLog>>,
    pending_draft: Signal<Option<DayLog>>,
    locked: Signal<bool>,
    demo_mode: Signal<bool>,
    toast: Signal<Option<ToastState>>,
    sync: &crate::sync::SyncHandle,
) -> bool {
    lock_and_clear_impl(
        store,
        logs,
        selected,
        draft,
        pending_draft,
        locked,
        demo_mode,
        toast,
        sync,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn lock_and_clear_impl(
    store: Signal<Arc<Mutex<Store>>>,
    mut logs: Signal<Vec<DayLog>, SyncStorage>,
    mut selected: Signal<Option<NaiveDate>>,
    mut draft: Signal<Option<DayLog>>,
    mut pending_draft: Signal<Option<DayLog>>,
    mut locked: Signal<bool>,
    mut demo_mode: Signal<bool>,
    mut toast: Signal<Option<ToastState>>,
    sync: &crate::sync::SyncHandle,
    nonblocking: bool,
) -> bool {
    let open_draft = if selected().is_some() {
        draft()
    } else {
        None
    };
    let arc = (*store)();
    // `Store::lock` marks the view gate locked while the store guard is held;
    // a refresh that already read days then sees the locked gate and skips,
    // and holding the gate while clearing prevents an in-flight write from
    // landing after the clear. No store guard is held while waiting on the
    // gate, so the lock order is never reversed.
    let mut guard = if nonblocking {
        match arc.try_lock() {
            Ok(g) => g,
            Err(_) => return false,
        }
    } else {
        match arc.lock() {
            Ok(g) => g,
            Err(_) => return false,
        }
    };
    let result = if guard.has_lock() {
        match lock_store_preserving_draft(&mut guard, open_draft) {
            Ok(stashed) => Some((guard.view_gate_handle(), stashed)),
            Err(_) => None,
        }
    } else {
        None
    };
    drop(guard);
    let Some((gate, stashed)) = result else {
        return false;
    };
    if let Some(unsaved) = stashed {
        pending_draft.set(Some(unsaved));
    }
    {
        let _gate_guard = gate.lock().ok();
        let mut l = logs.write();
        let mut d = draft.write();
        let mut s = selected.write();
        let mut t_state = toast.write();
        clear_entry_view(&mut *l, &mut *d, &mut *s, &mut *t_state);
    }
    demo_mode.set(false);
    crate::qr_scan::stop_scan();
    sync.cancel_pairing();
    sync.set_paused(true);
    locked.set(true);
    true
}

/// App handle to the opened store, passed by pointer-equality to `MainApp`.
#[derive(Clone)]
pub(crate) struct StoreHandle(pub Arc<Mutex<Store>>);

impl PartialEq for StoreHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone)]
enum StartState {
    Open(StoreHandle),
    Failed(OpenFailure),
}

/// Root wrapper: open the store before mounting anything else. Sync and the
/// reminder thread live in `MainApp`, so they never start while the recovery
/// screen is up. A data folder that exists but cannot be read shows recovery
/// instead of silently starting an empty log somewhere else.
#[component]
pub fn App() -> Element {
    let mut start = use_signal(|| match Store::default_open() {
        Ok(store) => StartState::Open(StoreHandle(Arc::new(Mutex::new(store)))),
        Err(failure) => StartState::Failed(failure),
    });
    let (initial_locale, initial_appearance) = match start() {
        StartState::Failed(failure) => {
            let prefs = crate::prefs::Prefs::load(&failure.dir);
            (
                normalize_locale(&prefs.locale).to_string(),
                appearance_from_prefs(&prefs),
            )
        }
        StartState::Open(_) => ("en".to_string(), Appearance::default()),
    };
    let recovery_locale = use_signal(|| initial_locale);
    let recovery_appearance = use_signal(|| initial_appearance);
    let recovery_theme = use_signal(|| initial_appearance.effective());
    let on_opened = Callback::new(move |handle: StoreHandle| {
        start.set(StartState::Open(handle));
    });
    // An unlock that verified the passphrase but found damaged/missing entries
    // returns to the same recovery screen; the old MainApp unmounts so sync
    // and its view are gone.
    let mut recovery_locale_set = recovery_locale;
    let mut recovery_appearance_set = recovery_appearance;
    let mut recovery_theme_set = recovery_theme;
    let on_recover = Callback::new(move |failure: OpenFailure| {
        let prefs = crate::prefs::Prefs::load(&failure.dir);
        recovery_locale_set.set(normalize_locale(&prefs.locale).to_string());
        let app = appearance_from_prefs(&prefs);
        recovery_appearance_set.set(app);
        recovery_theme_set.set(app.effective());
        start.set(StartState::Failed(failure));
    });
    use_effect(crate::hyphen::install);
    let TextSize(mut text_size) = use_text_size();
    use_effect(move || {
        let dir = match start() {
            StartState::Open(StoreHandle(store)) => store.lock().map(|g| g.data_dir().to_path_buf()).ok(),
            StartState::Failed(failure) => Some(failure.dir),
        };
        if let Some(dir) = dir {
            text_size.set(crate::prefs::Prefs::load(&dir).text_size);
        }
    });
    match start() {
        StartState::Open(handle) => rsx! {
            MainApp { store_handle: handle, on_recover: on_recover }
        },
        StartState::Failed(failure) => rsx! {
            RecoveryScreen {
                failure: failure,
                locale: recovery_locale,
                appearance: recovery_appearance,
                theme: recovery_theme,
                on_opened: on_opened,
            }
        },
    }
}

#[component]
fn RecoveryScreen(
    failure: OpenFailure,
    locale: Signal<String>,
    appearance: Signal<Appearance>,
    theme: Signal<Theme>,
    on_opened: Callback<StoreHandle>,
) -> Element {
    // Keep the recovery screen on the user's style and follow the device dark
    // setting while it is open (same watcher as the main app).
    let watch_appearance = appearance;
    let watch_theme = theme;
    use_effect(move || {
        watch_system_dark(watch_appearance, watch_theme);
    });
    let locale_read = locale().to_string();
    let status = use_signal(String::new);
    let error = use_signal(String::new);
    let status_text = status().to_string();
    let error_text = error().to_string();
    let (title, body) = if failure.device_key {
        (
            t(&locale_read, "recovery.key_title"),
            t(&locale_read, "recovery.key_body"),
        )
    } else if failure.no_data_dir {
        (
            t(&locale_read, "recovery.no_dir_title"),
            t(&locale_read, "recovery.no_dir_body"),
        )
    } else if failure.missing_entries {
        (
            t(&locale_read, "recovery.missing_title"),
            t(&locale_read, "recovery.missing_body"),
        )
    } else {
        (
            t(&locale_read, "recovery.title"),
            t(&locale_read, "recovery.body"),
        )
    };

    let dir_retry = failure.dir.clone();
    let loc_retry = locale_read.clone();
    let mut err_retry = error;
    let mut status_retry = status;
    let dir_copy = failure.dir.clone();
    let loc_copy = locale_read.clone();
    let mut status_copy = status;
    let mut err_copy = error;
    let dir_fresh = failure.dir.clone();
    let loc_fresh = locale_read.clone();
    let mut status_fresh = status;
    let mut err_fresh = error;

    let theme_css = theme().css();
    let theme_id = theme().id();
    let theme_vars = format!(":root {{{theme_css}}}");

    let recovery_shell_class = if cfg!(target_os = "windows") {
        "app-shell recovery win-titlebar"
    } else {
        "app-shell recovery"
    };
    #[cfg(target_os = "windows")]
    let titlebar = rsx! {
        crate::titlebar_windows::WindowsTitleBar {
            locale: locale_read.clone(),
            show_brand: true,
        }
    };
    #[cfg(not(target_os = "windows"))]
    let titlebar = rsx! {};

    rsx! {
        div {
            class: "{recovery_shell_class}",
            lang: "{locale_read}",
            "data-s": "{theme_id}",
            style: "{theme_css}",
            style { { font_face_css() } }
            style { { APP_CSS } }
            style { { theme_vars } }

            div { class: "blob a", aria_hidden: "true" }
            div { class: "blob b", aria_hidden: "true" }

            div {
                class: "full recovery-full",
                "data-testid": "recovery-screen",
                div { class: "recovery-inner",
                    div { class: "orb orb-sm", aria_hidden: "true",
                        ProtoIconSvg { icon: ProtoIcon::Lock }
                    }
                    div { class: "card", style: "width:100%;text-align:left;",
                        h1 { class: "hi", style: "margin:0 0 8px;font-size:1.3rem;", "{title}" }
                        p { class: "mu", style: "margin:0 0 16px;font-size:.9rem;line-height:1.45;", "{body}" }
                        if !status_text.is_empty() {
                            p { style: "color:var(--fg);font-size:.84rem;margin:0 0 10px;word-break:break-word;", role: "status", "{status_text}" }
                        }
                        if !error_text.is_empty() {
                            p { class: "err-text", role: "alert", style: "margin:0 0 10px;", "{error_text}" }
                        }
                        div { class: "recovery-actions",
                            button {
                                class: "btn-proto",
                                "data-testid": "recovery-retry",
                                onclick: move |_| {
                                    let res = if failure.no_data_dir {
                                        Store::default_open().map_err(|f| f.message)
                                    } else {
                                        Store::open(&dir_retry).map_err(|e| e.to_string())
                                    };
                                    match res {
                                        Ok(store) => on_opened.call(StoreHandle(Arc::new(Mutex::new(store)))),
                                        Err(e) => {
                                            tracing::error!(error = %e, "retry open failed");
                                            status_retry.set(String::new());
                                            err_retry.set(t(&loc_retry, "recovery.retry_failed"));
                                        }
                                    }
                                },
                                "{t(&locale_read, \"recovery.try_again\")}"
                            }
                            if !failure.no_data_dir {
                                button {
                                    class: "btn-proto g",
                                    "data-testid": "recovery-copy",
                                    onclick: move |_| {
                                        let dest_root = crate::share::file_output_dir(&dir_copy);
                                        let stamp = crate::lock::now_secs();
                                        match crate::store::save_recovery_copy(&dir_copy, &dest_root, stamp) {
                                            Ok(path) => {
                                                err_copy.set(String::new());
                                                status_copy.set(
                                                    t(&loc_copy, "recovery.copied")
                                                        .replace("{path}", &path.display().to_string()),
                                                );
                                            }
                                            Err(e) => {
                                                tracing::error!(error = %e, "recovery copy failed");
                                                status_copy.set(String::new());
                                                err_copy.set(t(&loc_copy, "recovery.copy_failed"));
                                            }
                                        }
                                    },
                                    "{t(&locale_read, \"recovery.save_copy\")}"
                                }
                                button {
                                    class: "btn-proto r",
                                    "data-testid": "recovery-fresh",
                                    onclick: move |_| {
                                        let stamp = crate::lock::now_secs();
                                        match crate::store::start_fresh_keep_old(&dir_fresh, stamp) {
                                            Ok(_) => match Store::open(&dir_fresh) {
                                                Ok(store) => {
                                                    on_opened.call(StoreHandle(Arc::new(Mutex::new(store))));
                                                }
                                                Err(e) => {
                                                    tracing::error!(error = %e, "open after start fresh failed");
                                                    status_fresh.set(String::new());
                                                    err_fresh.set(t(&loc_fresh, "recovery.fresh_failed"));
                                                }
                                            },
                                            Err(e) => {
                                                tracing::error!(error = %e, "start fresh rename failed");
                                                status_fresh.set(String::new());
                                                err_fresh.set(t(&loc_fresh, "recovery.fresh_failed"));
                                            }
                                        }
                                    },
                                    "{t(&locale_read, \"recovery.start_fresh\")}"
                                }
                            }
                        }
                    }
                }
            }
            {titlebar}
        }
    }
}

/// Pure single-level back-navigation decision (Escape / Android back button).
/// Returns `true` when one navigation level was popped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackAction {
    ClosePairSheet,
    CloseDataSheet,
    CloseStory,
    SettingsHome,
    CloseSettings,
    /// Leave "Connect an existing device", back to First Start.
    LeaveSetupConnect,
    FirstStartPrev,
    TabToday,
    None,
}

pub(crate) fn decide_back_action(
    pair_sheet: PairSheet,
    data_sheet: DataSheet,
    story_open: bool,
    settings_route: Option<SettingsRoute>,
    settings_split: bool,
    setup_connect: bool,
    first_start_visible: bool,
    first_start_step: u8,
    active_tab: Tab,
) -> BackAction {
    if setup_connect {
        return BackAction::LeaveSetupConnect;
    }
    if pair_sheet != PairSheet::None {
        return BackAction::ClosePairSheet;
    }
    if data_sheet != DataSheet::None {
        return BackAction::CloseDataSheet;
    }
    if story_open {
        return BackAction::CloseStory;
    }
    match settings_route {
        Some(_) if settings_split => return BackAction::CloseSettings,
        Some(
            SettingsRoute::Purpose
            | SettingsRoute::Devices
            | SettingsRoute::Reminders
            | SettingsRoute::Lock
            | SettingsRoute::Data
            | SettingsRoute::Contacts
            | SettingsRoute::Licenses,
        ) => {
            return BackAction::SettingsHome;
        }
        Some(SettingsRoute::Home) => return BackAction::CloseSettings,
        None => {}
    }
    if first_start_visible && first_start_step > 0 {
        return BackAction::FirstStartPrev;
    }
    if !first_start_visible && active_tab != Tab::Today {
        return BackAction::TabToday;
    }
    BackAction::None
}

#[component]
fn MainApp(store_handle: StoreHandle, on_recover: Callback<OpenFailure>) -> Element {
    let initial_store = store_handle.0.clone();
    let theme = use_signal(Theme::default);
    let appearance = use_signal(Appearance::default);
    // Android system bars follow the theme (see system_bars_android): paint
    // once at startup and again on every switch. iOS only needs to know
    // whether its clock has to be dark or light.
    #[cfg(target_os = "android")]
    use_effect(move || {
        crate::system_bars_android::apply(theme());
    });
    #[cfg(target_os = "ios")]
    use_effect(move || {
        crate::system_bars_ios::apply(appearance());
    });
    let mut locale = use_signal(|| "en".to_string());
    // Active tab in the prototype v3 bottom bar (defaults to Today).
    let mut active_tab = use_signal(Tab::default);
    // Prototype v3 in-shell Settings navigation route (None = main tabs).
    let mut settings_route: Signal<Option<SettingsRoute>> = use_signal(|| None);
    // Remember the active right-hand Settings pane in Medium/Wide split view.
    let mut settings_last_pane = use_signal(|| SettingsRoute::Devices);
    // Open sub-sheets inside Devices and Your Data (tracked here so Escape /
    // Android back pops one level cleanly).
    let mut pair_sheet = use_signal(|| PairSheet::None);
    let mut data_sheet = use_signal(|| DataSheet::None);
    // Full-screen Learn article (None = closed).
    let mut open_story: Signal<Option<ArticleLink>> = use_signal(|| None);
    // The info of the day on show, kept while other parts of the app are open.
    let daily_shown = use_signal(|| (chrono::NaiveDate::MIN, 0usize));
    // First-start onboarding state (in-memory only so Skipping writes nothing).
    let mut first_start_dismissed = use_signal(bool::default);
    let mut first_start_step = use_signal(|| 0u8);
    // "Connect an existing device" was opened from First Start: only the devices
    // screen is on show, without the bottom bar, and leaving it goes back there.
    let mut setup_connect = use_signal(bool::default);
    // A passphrase was set during First Start; the next step confirms it.
    let mut first_start_locked = use_signal(bool::default);
    // The calendar for the date in First Start is open.
    let mut start_date_open = use_signal(bool::default);
    // The doctor's report, and the medical contact being edited.
    let mut report_step = use_signal(ReportStep::default);
    let mut edited_contact: Signal<Option<Contact>> = use_signal(|| None);
    // Whether the document is hidden/backgrounded (pauses all CSS animations).
    let page_hidden = use_signal(bool::default);
    // Floating toast with optional Undo + auto-dismiss sequence counter.
    let mut toast_sig: Signal<Option<ToastState>> = use_signal(|| None);
    let mut toast_seq = use_signal(|| 0u64);
    // Explicit `Signal<T>` annotation forces `use_signal`'s `T` to be inferred
    // before the closure body (avoids `T` collapsing to the closure type).
    let store: Signal<Arc<Mutex<Store>>> = use_signal(move || initial_store);
    // Lock gate: starts closed when a passphrase lock exists. The overlay
    // covers the app until the passphrase unwraps the MEK.
    let locked = use_signal(|| store().lock().unwrap().is_locked());
    // In-memory demo mode indicator (sample cycles never touch the real log).
    let demo_mode = use_signal(|| store().lock().unwrap().is_demo());
    // Thread-safe: the sync background thread refreshes this list after every
    // successful exchange.
    let logs: Signal<Vec<DayLog>, SyncStorage> = use_signal_sync(Vec::new);
    // Local calendar date; refreshed on window focus so an app left open past
    // midnight keeps its "today" marker and reminders current.
    let today_sig = use_signal(local_today);

    // Seed the view from the cache (rebuilt from the CRDT on open) exactly
    // once. Re-seeding on every render writes `logs`, which schedules another
    // render in a loop; unlock/save/import/delete/sync reseed explicitly.
    let mut logs_seed = logs;
    use_hook(move || {
        seed_logs(&store, &mut logs_seed);
    });

    // Export + share backend. On desktop exports go to the user's Downloads
    // folder; mobile keeps the app data folder until a native share sheet is
    // wired. The share status is a plain signal (export runs on the UI
    // thread, not the sync runtime).
    let data_dir = {
        let store_arc = (*store)();
        let guard = store_arc.lock().unwrap();
        guard.data_dir().to_path_buf()
    };
    let rem_prefs_now = crate::prefs::Prefs::load(&data_dir);
    let notify_dir = data_dir.clone();
    // A single "app started" line. The component body re-runs on every render,
    // so this must run once — use_hook's initialiser runs only on first render.
    // The hook persists in the component's storage even without keeping the
    // returned (unit) handle, so no `let` binding is needed.
    let startup_dir = data_dir.clone();
    let mut appearance_start = appearance;
    let mut theme_start = theme;
    use_hook(move || {
        tracing::info!(dir = %startup_dir.display(), "Süvea started");
        // Restore display choices (appearance + locale); unknown values fall
        // back to defaults, never breaking startup.
        let prefs = crate::prefs::Prefs::load(&startup_dir);
        let app = appearance_from_prefs(&prefs);
        appearance_start.set(app);
        theme_start.set(app.effective());
        locale.set(normalize_locale(&prefs.locale).to_string());
    });
    // Track system dark-mode changes while the app is open. The switch only
    // changes the effective style when it is on (and Midnight was not chosen
    // directly, which always wins).
    let watch_appearance = appearance;
    let watch_theme = theme;
    use_effect(move || {
        watch_system_dark(watch_appearance, watch_theme);
    });
    // Track viewport size in `rem` for adaptive navigation, split settings,
    // and docked log panel. Defaults to Compact so phones have zero flash.
    let layout_sig = use_context_provider(|| Signal::new(LayoutSize::Compact));
    use_effect(move || {
        watch_layout_size(layout_sig);
    });
    let sharer = Arc::new(FileSharer::new(crate::share::file_output_dir(&data_dir)));
    let export_format = use_signal(ExportFormat::default);

    // The day the detail editor is open for (None = closed) + its draft.
    // Lifted here so both the calendar day-cells and the "Log today" button
    // can open the editor through the same `open_day` path.
    let selected = use_signal(|| None as Option<NaiveDate>);
    let draft = use_signal(|| None as Option<DayLog>);
    // On Wide screens with a docked log panel, clicking a different day while
    // unsaved edits exist queues that day here until the user saves/discards.
    let mut pending_day_switch = use_signal(|| None as Option<NaiveDate>);
    // In-memory-only stash for an unsaved day draft if saving to the encrypted
    // store failed right before locking (never written to disk in plaintext).
    let pending_draft = use_signal(|| None as Option<DayLog>);
    let mut draft_restored_notice = use_signal(bool::default);
    // Set when biometric unlock reported an invalidated or missing key, so
    // after passphrase unlock we clear the stale record and offer to turn it on again.
    let mut biometric_reenroll: Signal<Option<menstrual_core::security::BiometricKind>> =
        use_signal(|| None);
    // Phones: true between the OS pausing and resuming the app. The iOS Face ID
    // sheet pauses the app too, without ever hiding the page.
    let app_paused = use_signal(bool::default);

    // Device sync runtime window into the view: status, pairing screen
    // state, and a version counter bumped whenever the paired-device list or
    // last-sync stamps change. Sync is on by default (`Prefs::sync_enabled`).
    let status = use_signal_sync(|| SyncStatus::Idle);
    let pairing_state = use_signal_sync(|| PairingUiState::Idle);
    let peers_version = use_signal_sync(|| 0u64);
    let sync_enabled = use_signal(|| rem_prefs_now.sync_enabled);
    let sync = use_hook(move || {
        Arc::new(spawn_sync(
            (*store)(),
            status,
            logs,
            peers_version,
            pairing_state,
            locked() || demo_mode(),
            sync_enabled(),
        ))
    });

    // Shared pure auto-lock state machine (mobile: immediate on background;
    // desktop: 5-minute idle timer even while minimised/unfocused, plus
    // immediate lock on OS session lock or sleep).
    let auto_lock = use_hook(|| {
        Arc::new(Mutex::new(AutoLockState::new(
            LockPlatform::current(),
            crate::lock::lock_clock_secs(),
        )))
    });

    // Phones: hand over the coming reminders after every change of the entries
    // (own or synced), after unlocking and on a new day. Settings do it
    // themselves when they are saved.
    let remind_auto_lock = auto_lock.clone();
    use_effect(move || {
        let _ = (logs.read(), today_sig());
        if locked() || demo_mode() || !crate::notify::PHONE {
            return;
        }
        let (coming, dir) = match store().lock() {
            Ok(guard) => (crate::notify::reschedule(&guard), guard.data_dir().to_path_buf()),
            Err(_) => return,
        };
        let mut prefs = crate::prefs::Prefs::load(&dir);
        if !coming || prefs.rem_asked {
            return;
        }
        // Ask once, when there is something to remind of.
        prefs.rem_asked = true;
        if let Err(e) = prefs.save(&dir) {
            tracing::warn!(error = %e, "could not save UI prefs");
            return;
        }
        // The system's question covers the app, which must not lock it.
        if let Ok(mut st) = remind_auto_lock.lock() {
            let now = crate::lock::lock_clock_secs();
            let _ = st.step(AutoLockEvent::PermissionPrompt(true), now, true, false);
        }
        crate::notify::ask_permission();
    });

    let sync_activity = sync.clone();
    let auto_lock_activity = auto_lock.clone();
    use_effect(move || {
        watch_page_activity(
            sync_activity.clone(),
            auto_lock_activity.clone(),
            store,
            logs,
            selected,
            draft,
            pending_draft,
            locked,
            demo_mode,
            toast_sig,
            page_hidden,
        );
    });

    // Background 1-second timer (and Windows OS lock/sleep channel) that locks
    // while the app is minimised or behind other windows so returning after 5
    // minutes never flashes entries first. Uses non-blocking `try_has_lock`
    // so a running passphrase check never freezes the UI thread.
    let timer_auto_lock = auto_lock.clone();
    let timer_sync = sync.clone();
    use_effect(move || {
        let auto_lock = timer_auto_lock.clone();
        let sync = timer_sync.clone();
        spawn(async move {
            #[cfg(target_os = "windows")]
            let (_os_watcher, mut os_rx) = crate::os_lock_windows::spawn();

            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                #[cfg(target_os = "windows")]
                let event = tokio::select! {
                    _ = interval.tick() => AutoLockEvent::Tick,
                    msg = os_rx.recv() => {
                        if msg.is_some() {
                            AutoLockEvent::SystemLockOrSleep
                        } else {
                            AutoLockEvent::Tick
                        }
                    }
                };
                #[cfg(not(target_os = "windows"))]
                let event = {
                    interval.tick().await;
                    AutoLockEvent::Tick
                };

                if locked() {
                    continue;
                }
                let Some(has_lock) = try_has_lock(&store()) else {
                    continue;
                };
                let must_lock = auto_lock
                    .lock()
                    .map(|mut st| {
                        st.step(event, crate::lock::lock_clock_secs(), has_lock, false)
                    })
                    .unwrap_or(false);
                if must_lock {
                    lock_and_clear_nonblocking(
                        store,
                        logs,
                        selected,
                        draft,
                        pending_draft,
                        locked,
                        demo_mode,
                        toast_sig,
                        sync.as_ref(),
                    );
                }
            }
        });
    });

    // OS toasts for due reminders ride their own background thread (see
    // `notify`); it re-reads prefs + log, so no signals cross threads here.
    use_hook(move || {
        crate::notify::spawn_checker(notify_dir);
    });
    // Lifecycle events (mobile `Suspended` locks immediately unless the camera
    // permission dialog or file picker is open; desktop focus/minimise cancels
    // pairing when minimised and checks expiry on return).
    let lock_store = store;
    let lock_gate = locked;
    let lock_sync = sync.clone();
    let lock_logs = logs;
    let lock_selected = selected;
    let lock_draft = draft;
    let lock_pending = pending_draft;
    let lock_demo = demo_mode;
    let lock_toast = toast_sig;
    let auto_lock_ev = auto_lock.clone();
    let mut today_focus = today_sig;
    let mut appearance_event = appearance;
    let mut theme_event = theme;
    let mut app_paused_event = app_paused;
    dioxus::desktop::use_wry_event_handler(move |event, _| {
        use dioxus::desktop::tao::event::Event;
        use dioxus::desktop::WindowEvent;
        match event {
            Event::WindowEvent {
                event: WindowEvent::Focused(false),
                ..
            } => {
                // Plain focus loss on desktop does not lock or cancel pairing.
                if lock_gate() {
                    return;
                }
                let Some(has_lock) = try_has_lock(&lock_store()) else {
                    return;
                };
                let must_lock = auto_lock_ev
                    .lock()
                    .map(|mut st| {
                        st.step(
                            AutoLockEvent::WindowInactive,
                            crate::lock::lock_clock_secs(),
                            has_lock,
                            false,
                        )
                    })
                    .unwrap_or(false);
                if must_lock {
                    lock_and_clear_nonblocking(
                        lock_store,
                        lock_logs,
                        lock_selected,
                        lock_draft,
                        lock_pending,
                        lock_gate,
                        lock_demo,
                        lock_toast,
                        lock_sync.as_ref(),
                    );
                }
            }
            Event::Suspended => {
                // Before locking, so a lock screen mounted by this event knows
                // it must not ask for biometrics yet.
                app_paused_event.set(true);
                // Use the real permission/biometric prompt state from `AutoLockState`
                // so Android's `onPause` / `Suspended` during an OS system dialog
                // does NOT cancel pairing or stop scanning.
                let perm_active = auto_lock_ev
                    .lock()
                    .map(|st| st.permission_prompt_active() || st.biometric_prompt_active())
                    .unwrap_or(false);
                let already_locked = lock_gate();
                if should_cancel_pairing(false, false, true, false, perm_active, already_locked) {
                    lock_sync.cancel_pairing();
                    crate::qr_scan::stop_scan();
                }
                let now = crate::lock::lock_clock_secs();
                if already_locked {
                    if let Ok(mut st) = auto_lock_ev.lock() {
                        let _ = st.step(AutoLockEvent::Backgrounded, now, true, true);
                    }
                    return;
                }
                let Some(has_lock) = try_has_lock(&lock_store()) else {
                    if let Ok(mut st) = auto_lock_ev.lock() {
                        let _ = st.step(AutoLockEvent::Backgrounded, now, true, false);
                    }
                    return;
                };
                let must_lock = auto_lock_ev
                    .lock()
                    .map(|mut st| st.step(AutoLockEvent::Backgrounded, now, has_lock, false))
                    .unwrap_or(false);
                if must_lock {
                    lock_and_clear_nonblocking(
                        lock_store,
                        lock_logs,
                        lock_selected,
                        lock_draft,
                        lock_pending,
                        lock_gate,
                        lock_demo,
                        lock_toast,
                        lock_sync.as_ref(),
                    );
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } if size.width == 0 || size.height == 0 => {
                // Windows reports a 0x0 size when the window is minimised.
                let perm_active = auto_lock_ev
                    .lock()
                    .map(|st| st.permission_prompt_active())
                    .unwrap_or(false);
                if should_cancel_pairing(false, true, false, false, perm_active, lock_gate()) {
                    lock_sync.cancel_pairing();
                    crate::qr_scan::stop_scan();
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested | WindowEvent::Destroyed,
                ..
            } => {
                lock_sync.cancel_pairing();
                crate::qr_scan::stop_scan();
            }
            Event::Resumed
            | Event::WindowEvent {
                event: WindowEvent::Focused(true),
                ..
            } => {
                if *app_paused_event.peek() {
                    app_paused_event.set(false);
                }
                let now_date = local_today();
                if today_focus() != now_date {
                    today_focus.set(now_date);
                }
                let now = crate::lock::lock_clock_secs();
                if lock_gate() {
                    if let Ok(mut st) = auto_lock_ev.lock() {
                        let _ = st.step(AutoLockEvent::Foregrounded, now, true, true);
                    }
                    return;
                }
                let Some(has_lock) = try_has_lock(&lock_store()) else {
                    if let Ok(mut st) = auto_lock_ev.lock() {
                        let _ = st.step(AutoLockEvent::Foregrounded, now, true, false);
                    }
                    return;
                };
                let must_lock = auto_lock_ev
                    .lock()
                    .map(|mut st| st.step(AutoLockEvent::Foregrounded, now, has_lock, false))
                    .unwrap_or(false);
                if must_lock {
                    lock_and_clear_nonblocking(
                        lock_store,
                        lock_logs,
                        lock_selected,
                        lock_draft,
                        lock_pending,
                        lock_gate,
                        lock_demo,
                        lock_toast,
                        lock_sync.as_ref(),
                    );
                }
            }
            Event::WindowEvent {
                event: WindowEvent::ThemeChanged(system_theme),
                ..
            } => {
                let dark = matches!(
                    system_theme,
                    dioxus::desktop::tao::window::Theme::Dark
                );
                let mut app = appearance_event();
                if app.system_dark != dark {
                    app.system_dark = dark;
                    appearance_event.set(app);
                    theme_event.set(app.effective());
                }
            }
            _ => {}
        }
    });
    let today_now = today_sig();
    // No logged period -> core returns None and every forecast surface stays
    // empty (no invented dates).
    // Read with the entries: every change and every sync writes `logs`.
    let (typical_now, aim_now) = {
        let _ = logs.read();
        store().lock().map(|g| (g.typical(), g.aim())).unwrap_or_default()
    };
    let contacts_version = use_signal(|| 0u32);
    let contacts_list = use_memo(move || {
        let _ = (logs.read(), contacts_version());
        store().lock().map(|g| g.contacts()).unwrap_or_default()
    });
    use_context_provider(|| Contacts { list: contacts_list, version: contacts_version });
    let conceive_now = aim_now.purpose == Purpose::Conceive;
    let shows_fertile = aim_now.shows_fertile();
    let forecast = forecast_for(&logs.read(), &typical_now, today_now, &aim_now);
    // Due reminders: same core decision fn as the OS-toast checker thread.
    // Session-dismissible; hidden while the lock gate is closed.
    let mut rem_dismissed = use_signal(bool::default);
    let due_reminders = reminders_due(
        forecast.as_ref(),
        today_now,
        &ReminderSettings {
            period: rem_prefs_now.rem_period,
            fertile: rem_prefs_now.rem_fertile,
            lead_days: rem_prefs_now.rem_lead_days,
        },
    );
    let show_reminders =
        !locked() && !demo_mode() && !rem_dismissed() && !due_reminders.is_empty();
    // Phones have no such switch: their notifications are always neutral, and
    // this banner is only seen in the unlocked app.
    let rem_details_now = rem_prefs_now.rem_details || crate::notify::PHONE;
    let locale_str = locale.read().clone();
    let tab_now = active_tab();
    let logs_snapshot = logs();

    // Helper to display a toast with optional Undo and 4.5s auto-dismiss.
    let mut show_toast = move |message: String, undo: Option<UndoAction>| {
        let next_id = toast_seq() + 1;
        toast_seq.set(next_id);
        toast_sig.set(Some(ToastState {
            id: next_id,
            message,
            undo,
        }));
        spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(4500)).await;
            if toast_seq() == next_id {
                toast_sig.set(None);
            }
        });
    };

    // Leaving demo mode restores the real entries unchanged via shared action.
    let demo_error = use_signal(String::new);
    let demo_error_text = demo_error().to_string();
    let store_demo = store;
    let sync_demo = sync.clone();
    let mut demo_logs = logs;
    let mut demo_selected = selected;
    let mut demo_draft = draft;
    let mut demo_mode_out = demo_mode;
    let loc_demo = locale_str.clone();
    let mut demo_error_out = demo_error;
    let mut demo_exit_toast = toast_sig;
    let mut exit_demo_cb = move || {
        match exit_demo_action(
            &store_demo,
            &mut demo_logs,
            &mut demo_selected,
            &mut demo_draft,
            &mut demo_mode_out,
            &mut demo_exit_toast,
            sync_demo.as_ref(),
        ) {
            Ok(()) => demo_error_out.set(String::new()),
            Err(e) => {
                tracing::error!(error = %e, "exit demo failed");
                demo_error_out.set(t(&loc_demo, "demo.failed"));
            }
        }
    };

    let store_load_demo = store;
    let sync_load_demo = sync.clone();
    let mut load_demo_logs = logs;
    let mut load_demo_sel = selected;
    let mut load_demo_draft = draft;
    let mut load_demo_flag = demo_mode;
    let loc_load_demo = locale_str.clone();
    let mut load_demo_err = demo_error;
    let mut load_demo_toast = toast_sig;
    let on_load_demo = Callback::new(move |_| {
        match enter_demo_action(
            &store_load_demo,
            &mut load_demo_logs,
            &mut load_demo_sel,
            &mut load_demo_draft,
            &mut load_demo_flag,
            &mut load_demo_toast,
            sync_load_demo.as_ref(),
            aim_now.purpose,
        ) {
            Ok(_) => load_demo_err.set(String::new()),
            Err(e) => {
                tracing::error!(error = %e, "demo data: enter failed");
                load_demo_err.set(t(&loc_load_demo, "save.demo_failed"));
            }
        }
    });

    // Check whether any paired device exists (used by First Start gate so
    // onboarding never shows while a paired device is waiting for sync).
    let _pv_watch = peers_version();
    let paired_devices_empty = store()
        .lock()
        .ok()
        .and_then(|g| g.paired_device_infos().ok())
        .map(|list| list.is_empty())
        .unwrap_or(false);
    // An empty view can also mean that reading failed, so ask the store itself.
    let really_empty = logs_snapshot.is_empty()
        && store()
            .lock()
            .ok()
            .and_then(|g| g.all_days().ok())
            .is_some_and(|days| days.is_empty());
    let show_first_start = settings_route().is_none()
        && should_show_first_start(
            locked(),
            demo_mode(),
            really_empty,
            paired_devices_empty,
            first_start_dismissed(),
        );

    let leave_setup_connect = Callback::new(move |_: ()| {
        setup_connect.set(false);
        settings_route.set(None);
        let paired = store()
            .lock()
            .ok()
            .and_then(|g| g.paired_device_infos().ok())
            .is_some_and(|list| !list.is_empty());
        // Connected: setup is complete. Otherwise First Start shows again.
        if paired {
            first_start_dismissed.set(true);
            first_start_step.set(0);
            active_tab.set(Tab::Today);
        }
    });

    // Global Escape + WebView/Android history back listener: pops one level
    // (sheet -> story -> settings sub-screen -> settings -> first start step -> Today)
    // while deferring to LogSheet's own Escape handler so unsaved edits are never lost.
    let sync_back = sync.clone();
    let back_locked = locked;
    let back_selected = selected;
    let mut back_pair_sheet = pair_sheet;
    let mut back_data_sheet = data_sheet;
    let mut back_story = open_story;
    let mut back_settings = settings_route;
    let mut back_fs_step = first_start_step;
    let mut back_tab = active_tab;
    let back_demo = demo_mode;
    let back_logs = logs;
    let back_store = store;
    let back_fs_dismissed = first_start_dismissed;
    use_effect(move || {
        let sync_back = sync_back.clone();
        let script = r#"(async function(){
  if (window.__suveaBackCleanup) { try { window.__suveaBackCleanup(); } catch (e) {} }
  // Sheets and stories close themselves on Escape; reacting here as well would
  // go back two levels at once.
  function onKey(e) {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    if (e.target && e.target.closest && e.target.closest('.sheet-wrap, .article')) return;
    goBack();
  }
  function goBack() {
    var sheet = document.querySelector('.log-sheet-dialog');
    if (sheet) {
      sheet.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      return;
    }
    try { dioxus.send('back'); } catch (err) {}
  }
  // One spare history entry exists while there is a level to go back to. The
  // system back button uses it up, so it is put back at once; when the app
  // reaches the top level the entry is removed and back leaves the app.
  var guard = window.__suveaBackGuard = window.__suveaBackGuard || { on: false, skip: 0 };
  guard.set = function(on) {
    if (on === guard.on) return;
    guard.on = on;
    if (on) { history.pushState({ suvea: true }, ''); }
    else { guard.skip++; history.back(); }
  };
  function onPop() {
    if (guard.skip > 0) { guard.skip--; return; }
    if (!guard.on) return;
    history.pushState({ suvea: true }, '');
    goBack();
  }
  document.addEventListener('keydown', onKey);
  window.addEventListener('popstate', onPop);
  window.__suveaBackCleanup = function() {
    document.removeEventListener('keydown', onKey);
    window.removeEventListener('popstate', onPop);
  };
  await new Promise(function(){});
})()"#;
        let mut eval = dioxus::document::eval(script);
        spawn(async move {
            while let Ok(_kind) = eval.recv::<String>().await {
                if !back_locked() && report_step() != ReportStep::Closed {
                    report_step.set(report_step().back());
                    continue;
                }
                if back_locked() || back_selected().is_some() {
                    continue;
                }
                if edited_contact.read().is_some() {
                    edited_contact.set(None);
                    continue;
                }
                if start_date_open() {
                    start_date_open.set(false);
                    continue;
                }
                let paired_empty = back_store()
                    .lock()
                    .ok()
                    .and_then(|g| g.paired_device_infos().ok())
                    .map(|l| l.is_empty())
                    .unwrap_or(false);
                let fs_vis = back_settings().is_none()
                    && should_show_first_start(
                        false,
                        back_demo(),
                        back_logs.read().is_empty(),
                        paired_empty,
                        back_fs_dismissed(),
                    );
                match decide_back_action(
                    back_pair_sheet(),
                    back_data_sheet(),
                    back_story().is_some(),
                    back_settings(),
                    layout_sig().supports_settings_split() && !setup_connect(),
                    setup_connect(),
                    fs_vis,
                    back_fs_step(),
                    back_tab(),
                ) {
                    BackAction::ClosePairSheet => {
                        sync_back.cancel_pairing();
                        crate::qr_scan::stop_scan();
                        back_pair_sheet.set(PairSheet::None);
                    }
                    BackAction::LeaveSetupConnect => {
                        // The devices screen cancels pairing when it closes.
                        leave_setup_connect.call(());
                    }
                    BackAction::CloseDataSheet => {
                        back_data_sheet.set(DataSheet::None);
                    }
                    BackAction::CloseStory => {
                        back_story.set(None);
                    }
                    BackAction::SettingsHome => {
                        if back_settings() == Some(SettingsRoute::Devices) {
                            sync_back.cancel_pairing();
                            crate::qr_scan::stop_scan();
                        }
                        back_settings.set(Some(SettingsRoute::Home));
                    }
                    BackAction::CloseSettings => {
                        if back_settings() == Some(SettingsRoute::Devices)
                            || (layout_sig().supports_settings_split()
                                && settings_last_pane() == SettingsRoute::Devices)
                        {
                            sync_back.cancel_pairing();
                            crate::qr_scan::stop_scan();
                        }
                        back_settings.set(None);
                    }
                    BackAction::FirstStartPrev => {
                        back_fs_step.set(back_fs_step().saturating_sub(1));
                    }
                    BackAction::TabToday => {
                        back_tab.set(Tab::Today);
                    }
                    BackAction::None => {}
                }
            }
        });
    });

    // Tell the back handler whether there is a level to go back to, so the
    // Android back button triggers `popstate` instead of closing the app.
    let can_go_back = !locked()
        && (selected().is_some()
            || report_step() != ReportStep::Closed
            || edited_contact.read().is_some()
            || decide_back_action(
                pair_sheet(),
                data_sheet(),
                open_story().is_some(),
                settings_route(),
                layout_sig().supports_settings_split() && !setup_connect(),
                setup_connect(),
                show_first_start,
                first_start_step(),
                active_tab(),
            ) != BackAction::None);
    let mut back_guard = use_signal(|| false);
    if *back_guard.peek() != can_go_back {
        back_guard.set(can_go_back);
    }
    use_effect(move || {
        let on = back_guard();
        let _ = dioxus::document::eval(&format!(
            "setTimeout(function(){{ var g = window.__suveaBackGuard; if (g && g.set) g.set({on}); }}, 0);"
        ));
    });

    // A delete or import sheet must not wait behind the lock screen.
    use_effect(move || {
        if locked() {
            pair_sheet.set(PairSheet::None);
            data_sheet.set(DataSheet::None);
            start_date_open.set(false);
            report_step.set(ReportStep::Closed);
            edited_contact.set(None);
        }
    });

    let theme_now = theme();
    let theme_css = theme_now.css();
    let theme_id = theme_now.id();
    let theme_vars = format!(":root {{{theme_css}}}");
    // All screens share one scroll container: start each one at the top.
    use_effect(move || {
        let _ = (active_tab(), settings_route());
        let _ = dioxus::document::eval(
            "var v = document.querySelector('.view'); if (v) v.scrollTop = 0;",
        );
    });
    // Keep the visible default pane synchronized with `settings_route` whenever
    // split Settings is active, so interacting with the default pane (e.g.
    // pairing in Devices) and then shrinking below the split threshold keeps
    // that sub-page mounted instead of collapsing back to Home.
    use_effect(move || {
        if layout_sig().supports_settings_split()
            && !setup_connect()
            && settings_route() == Some(SettingsRoute::Home)
        {
            settings_route.set(Some(settings_last_pane()));
        }
    });

    // A leftover "Saved" toast must not cover the buttons of a sheet opened after it.
    use_effect(move || {
        if pair_sheet() != PairSheet::None || data_sheet() != DataSheet::None {
            toast_sig.set(None);
        }
    });

    let animations_paused = locked() || page_hidden();
    let shell_class = match (animations_paused, cfg!(target_os = "windows")) {
        (true, true) => "app-shell animations-paused win-titlebar",
        (false, true) => "app-shell win-titlebar",
        (true, false) => "app-shell animations-paused",
        (false, false) => "app-shell",
    };

    // Cheap copies (Dioxus Signals are `Copy`) for callbacks.
    let theme_handler = theme;
    let logs_handler = logs;
    let store_handler = store;
    let today_handler = today_sig;
    let sharer_handler = sharer;
    let format_handler = export_format;
    let mut selected_open = selected;
    let mut draft_open = draft;
    let on_open_day = Callback::new(move |date: NaiveDate| {
        toast_sig.set(None);
        let logs_now = logs_handler();
        if let Some(cur_date) = selected_open() {
            if cur_date == date {
                return;
            }
            let existing = logs_now.iter().find(|l| l.date == cur_date);
            if !crate::ui::log_sheet::can_close_immediately(draft_open.read().as_ref(), existing) {
                pending_day_switch.set(Some(date));
                return;
            }
        }
        pending_day_switch.set(None);
        crate::calendar::open_day(&logs_now, &mut selected_open, &mut draft_open, date);
    });
    let on_log_today = Callback::new(move |_| {
        on_open_day.call(today_handler());
    });
    let on_open_settings = Callback::new(move |_| {
        // Close an unmodified docked log panel when switching to Settings so
        // split-pane Settings gets full width; preserve unsaved edits if any.
        if let Some(cur_date) = selected() {
            let logs_now = logs_handler();
            let existing = logs_now.iter().find(|l| l.date == cur_date);
            if crate::ui::log_sheet::can_close_immediately(draft.read().as_ref(), existing) {
                pending_day_switch.set(None);
                draft_open.set(None);
                selected_open.set(None);
            }
        }
        if layout_sig().supports_settings_split() && !setup_connect() {
            settings_route.set(Some(settings_last_pane()));
        } else {
            settings_route.set(Some(SettingsRoute::Home));
        }
    });
    let on_open_purpose = Callback::new(move |_| {
        on_open_settings.call(());
        settings_last_pane.set(SettingsRoute::Purpose);
        settings_route.set(Some(SettingsRoute::Purpose));
    });
    let mut show_reminder = use_signal(|| false);
    let on_open_reminder = Callback::new(move |_| {
        show_reminder.set(true);
        on_open_purpose.call(());
    });
    let on_open_calendar = Callback::new(move |_| {
        settings_route.set(None);
        active_tab.set(Tab::Calendar);
    });
    let on_select_tab = Callback::new(move |tab: Tab| {
        settings_route.set(None);
        pair_sheet.set(PairSheet::None);
        data_sheet.set(DataSheet::None);
        open_story.set(None);
        active_tab.set(tab);
    });
    let on_open_story = Callback::new(move |article: ArticleLink| {
        open_story.set(Some(article));
    });
    let on_close_story = Callback::new(move |_| {
        open_story.set(None);
        crate::focus::close_dialog();
    });
    let on_first_start_skip = Callback::new(move |_| {
        // Skipping writes nothing to disk.
        first_start_dismissed.set(true);
    });
    let on_first_start_done = Callback::new(move |_| {
        first_start_dismissed.set(true);
        first_start_step.set(0);
        active_tab.set(Tab::Today);
    });
    let on_first_start_connect = Callback::new(move |_| {
        setup_connect.set(true);
        settings_route.set(Some(SettingsRoute::Devices));
    });
    let sync_fs_lock = sync.clone();
    let mut logs_fs_lock = logs;
    let mut sel_fs_lock = selected;
    let mut draft_fs_lock = draft;
    let mut demo_fs_lock = demo_mode;
    let mut toast_fs_lock = toast_sig;
    let mut locked_fs_lock = locked;
    let on_first_start_lock = Callback::new(move |_| {
        let _ = start_lock_setup_action(
            &store_handler,
            &mut logs_fs_lock,
            &mut sel_fs_lock,
            &mut draft_fs_lock,
            &mut demo_fs_lock,
            &mut toast_fs_lock,
            &mut locked_fs_lock,
            sync_fs_lock.as_ref(),
        );
    });
    let sync_fs_relock = sync.clone();
    let on_first_start_relock = Callback::new(move |_| {
        crate::ui::actions::lock_now_action(
            store_handler,
            logs,
            selected,
            draft,
            pending_draft,
            locked,
            demo_mode,
            toast_sig,
            sync_fs_relock.as_ref(),
        );
    });
    let on_deleted_all = Callback::new(move |_| {
        first_start_locked.set(false);
        settings_route.set(None);
        first_start_step.set(0);
        active_tab.set(Tab::Today);
    });

    // An entry made on Today itself (mood, pill) is saved immediately, deletes
    // the day when it takes back the only one, shows a toast with Undo, and
    // celebrates only additions (never removals).
    let mut logs_mood = logs;
    let loc_mood = locale_str.clone();
    let save_today = Callback::new(move |edit: Rc<dyn Fn(&mut DayLog)>| {
        let date = today_handler();
        let existing = logs_mood.read().iter().find(|l| l.date == date).cloned();
        let mut next = existing
            .unwrap_or_else(|| DayLog::new(date, chrono::Utc::now().naive_utc()));
        edit(&mut next);
        next.updated_at = chrono::Utc::now().naive_utc();
        let arc = (*store_handler)();
        let (res, days) = save_day_with_undo(&arc, date, next);
        match res {
            Ok((undo, celebrate)) => {
                let mut g = logs_mood.write();
                *g = days;
                let msg = if undo.saved.is_none() {
                    t(&loc_mood, "toast.removed")
                } else {
                    t(&loc_mood, "toast.saved")
                };
                show_toast(msg, Some(undo));
                if celebrate {
                    trigger_save_burst(true);
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "saving an entry on Today failed");
                show_toast(t(&loc_mood, "save.failed"), None);
            }
        }
    });
    let on_quick_mood = Callback::new(move |mood: String| {
        save_today.call(Rc::new(move |log| {
            if log.mood == mood { log.mood.clear() } else { log.mood = mood.clone() }
        }));
    });
    let on_pill = Callback::new(move |_| save_today.call(Rc::new(DayLog::toggle_pill)));

    // Log sheet callbacks: close & saved (closes sheet + toast with Undo + burst
    // only when something was added/changed, never on removals/clears). If the
    // user clicked another day while the docked panel had unsaved edits, finish
    // switching to that day cleanly.
    let mut selected_close = selected;
    let mut draft_close = draft;
    let on_sheet_close = Callback::new(move |_| {
        if let Some(next_date) = pending_day_switch.write().take() {
            let logs_now = logs_handler();
            crate::calendar::open_day(&logs_now, &mut selected_close, &mut draft_close, next_date);
            return;
        }
        draft_close.set(None);
        selected_close.set(None);
        crate::focus::close_dialog();
    });
    let mut selected_saved = selected;
    let mut draft_saved = draft;
    let loc_saved = locale_str.clone();
    let on_sheet_saved = Callback::new(move |(undo, celebrate): (UndoAction, bool)| {
        if let Some(next_date) = pending_day_switch.write().take() {
            let logs_now = logs_handler();
            crate::calendar::open_day(&logs_now, &mut selected_saved, &mut draft_saved, next_date);
        } else {
            draft_saved.set(None);
            selected_saved.set(None);
            crate::focus::close_dialog();
        }
        let msg = if undo.saved.is_none() {
            t(&loc_saved, "toast.removed")
        } else {
            t(&loc_saved, "toast.saved")
        };
        show_toast(msg, Some(undo));
        if celebrate {
            trigger_save_burst(active_tab() == Tab::Today);
        }
    });

    // Future-day tap explanation toast from Calendar.
    let on_future_toast = Callback::new(move |msg: String| {
        show_toast(msg, None);
    });
    let mut logs_typical = logs;
    let loc_typical = locale_str.clone();
    let on_typical = Callback::new(move |typical: Typical| {
        let saved = store_handler().lock().unwrap().set_typical(typical);
        match saved {
            Ok(()) => crate::calendar::reseed(&store_handler, &mut logs_typical),
            Err(e) => {
                tracing::error!(error = %e, "saving the usual lengths failed");
                show_toast(t(&loc_typical, "save.failed"), None);
            }
        }
    });

    let mut logs_aim = logs;
    let loc_aim = locale_str.clone();
    let on_aim = Callback::new(move |aim: Aim| {
        let saved = store_handler().lock().unwrap().set_aim(aim);
        match saved {
            Ok(()) => crate::calendar::reseed(&store_handler, &mut logs_aim),
            Err(e) => {
                tracing::error!(error = %e, "saving the purpose failed");
                show_toast(t(&loc_aim, "save.failed"), None);
            }
        }
    });

    let mut logs_back = logs;
    let loc_back = locale_str.clone();
    let on_period_back = Callback::new(move |first_day: NaiveDate| {
        let saved = store_handler().lock().unwrap().period_back(first_day);
        match saved {
            Ok(()) => crate::calendar::reseed(&store_handler, &mut logs_back),
            Err(e) => {
                tracing::error!(error = %e, "saving the first period failed");
                show_toast(t(&loc_back, "save.failed"), None);
            }
        }
    });

    // Toast Undo action: restores the exact old state for that date only when
    // the dataset generation still matches AND the day was not modified
    // externally (e.g. by sync) in the meantime.
    let mut logs_undo = logs;
    let loc_undo = locale_str.clone();
    let on_toast_undo = Callback::new(move |action: UndoAction| {
        let arc = (*store_handler)();
        let (outcome, days) = apply_undo(&arc, &action);
        match outcome {
            UndoOutcome::Restored => {
                let mut g = logs_undo.write();
                *g = days;
                show_toast(t(&loc_undo, "toast.undone"), None);
            }
            UndoOutcome::DatasetChanged => {
                toast_sig.set(None);
            }
            UndoOutcome::ModifiedExternally => {
                show_toast(t(&loc_undo, "toast.undo_conflict"), None);
            }
            UndoOutcome::Failed(e) => {
                tracing::error!(error = %e, "undo failed");
                show_toast(t(&loc_undo, "toast.undo_failed"), None);
            }
        }
    });

    let auto_lock_unlock = auto_lock.clone();
    let store_unlock = store_handler;
    let mut pending_unlock = pending_draft;
    let mut selected_unlock = selected;
    let mut draft_unlock = draft;
    let mut notice_unlock = draft_restored_notice;
    let on_unlocked_after = Callback::new(move |_| {
        if let Ok(mut st) = auto_lock_unlock.lock() {
            st.reset(crate::lock::lock_clock_secs());
        }
        if biometric_reenroll().is_some() {
            if let Ok(mut guard) = store_unlock().lock() {
                guard.clear_stale_biometrics();
            }
        }
        if let Some(unsaved) = pending_unlock.write().take() {
            let date = unsaved.date;
            draft_unlock.set(Some(unsaved));
            selected_unlock.set(Some(date));
            notice_unlock.set(true);
        }
        // A passphrase set on the privacy step of First Start: go on from there,
        // unless that step still has fingerprint or face to offer.
        if *first_start_step.peek() == 1
            && !store_unlock().lock().is_ok_and(|guard| offers_biometrics(&guard))
        {
            first_start_locked.set(true);
            first_start_step.set(2);
        }
    });
    let on_biometric_reenroll_needed = Callback::new(move |kind| {
        biometric_reenroll.set(Some(kind));
    });

    let layout_now = layout_sig();
    let selected_date_now = selected();
    let settings_now = settings_route();
    let story_now = open_story();
    let on_report = Callback::new(move |_| report_step.set(ReportStep::Choices));
    // Something covers the whole window.
    let story_open = story_now.is_some() || report_step() == ReportStep::Preview;
    let shell_style = if locked() || show_first_start || settings_now.is_some() {
        format!("{theme_css}--ph:var(--l);--ph-text:var(--l-text);")
    } else {
        theme_css.to_string()
    };

    rsx! {
        div {
            class: "{shell_class}",
            lang: "{locale}",
            "data-s": "{theme_id}",
            "data-layout": "{layout_now.data_attr()}",
            "data-purpose": if conceive_now { "conceive" },
            "data-fertile": if !shows_fertile { "off" },
            style: "{shell_style}",

            style { { font_face_css() } }
            style { { APP_CSS } }
            style { { theme_vars } }

            // Soft ambient background shapes (paused when hidden or locked).
            div { class: "blob a", aria_hidden: "true" }
            div { class: "blob b", aria_hidden: "true" }

            // While locked, mount ONLY the passphrase gate: nothing about
            // entries, cycle, or devices is present behind the overlay.
            if locked() {
                LockScreen {
                    store: store_handler,
                    locked: locked,
                    logs: logs_handler,
                    locale: locale,
                    sync: SyncHandleWrapper(sync.clone()),
                    auto_lock: AutoLockHandle(auto_lock.clone()),
                    page_hidden: page_hidden,
                    app_paused: app_paused,
                    on_recover: on_recover,
                    on_unlocked_after: on_unlocked_after,
                    on_biometric_reenroll_needed: on_biometric_reenroll_needed,
                }
            } else if show_first_start {
                FirstStartScreen {
                    locale: locale,
                    appearance: appearance,
                    today: today_now,
                    store: store_handler,
                    logs: logs_handler,
                    step: first_start_step,
                    just_locked: first_start_locked,
                    locked: locked,
                    auto_lock: AutoLockHandle(auto_lock.clone()),
                    page_hidden: page_hidden,
                    app_paused: app_paused,
                    biometric_reenroll: biometric_reenroll,
                    date_open: start_date_open,
                    on_skip: on_first_start_skip,
                    on_connect_device: on_first_start_connect,
                    on_setup_lock: on_first_start_lock,
                    on_lock: on_first_start_relock,
                    on_done: on_first_start_done,
                }
            } else {
                // Adaptive navigation: bottom bar on Compact, rail on Medium,
                // sidebar on Wide. Placed before `<main>` so Tab order matches
                // left-to-right visual order on tablet and PC.
                if !setup_connect() {
                    BottomNav {
                        active: tab_now,
                        settings_active: settings_now.is_some(),
                        locale: locale_str.clone(),
                        on_select: on_select_tab,
                        on_log_today: on_log_today,
                        on_settings: on_open_settings,
                    }
                }

                // Single scrollable view container with comfortable centred column.
                // It stays in place under an open article, out of reach.
                main { class: "view", "inert": story_open.then_some("true"),
                    div { class: "view-inner",
                        if draft_restored_notice() {
                            div { class: "card card-accent", role: "status",
                                div { class: "banner-row",
                                    span { class: "banner-text", "{t(locale_str.as_str(), \"lock.draft_restored\")}" }
                                    button {
                                        class: "icon-btn",
                                        aria_label: t(locale_str.as_str(), "a11y.close"),
                                        onclick: move |_| { draft_restored_notice.set(false); },
                                        ProtoIconSvg { icon: ProtoIcon::X, size: 16 }
                                    }
                                }
                            }
                        }

                        if let Some(kind) = biometric_reenroll() {
                            {
                                let reenroll_msg = t(locale_str.as_str(), "lock.bio_reenroll_banner")
                                    .replace("{name}", &biometric_kind_name(locale_str.as_str(), kind));
                                rsx! {
                                    div { class: "card card-accent", role: "status", "data-testid": "bio-reenroll-banner",
                                        div { class: "banner-row",
                                            span { class: "banner-text", "{reenroll_msg}" }
                                            button {
                                                class: "btn-proto sm-btn",
                                                "data-testid": "bio-reenroll-open",
                                                onclick: move |_| {
                                                    settings_route.set(Some(SettingsRoute::Lock));
                                                },
                                                "{t(locale_str.as_str(), \"lock.bio_reenroll_action\")}"
                                            }
                                            button {
                                                class: "icon-btn",
                                                aria_label: t(locale_str.as_str(), "a11y.close"),
                                                onclick: move |_| { biometric_reenroll.set(None); },
                                                ProtoIconSvg { icon: ProtoIcon::X, size: 16 }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if demo_mode() {
                            div { class: "card card-accent demo-banner", "data-testid": "demo-banner",
                                div { class: "banner-row",
                                    span { class: "banner-badge", "{t(locale_str.as_str(), \"demo.badge\")}" }
                                    span { class: "banner-text", "{t(locale_str.as_str(), \"demo.banner\")}" }
                                    button {
                                        class: "btn-proto g sm-btn",
                                        "data-testid": "demo-exit",
                                        onclick: move |_| { exit_demo_cb(); },
                                        "{t(locale_str.as_str(), \"demo.exit\")}"
                                    }
                                }
                            }
                        }
                        if !demo_error_text.is_empty() {
                            p { class: "err-text", "{demo_error_text}" }
                        }

                        if show_reminders && settings_now.is_none() {
                            div { class: "card card-accent", "data-testid": "reminder-banner",
                                for (i, r) in due_reminders.into_iter().enumerate() {
                                    div { key: "{i}", class: "banner-row",
                                        ProtoIconSvg { icon: ProtoIcon::Bell, size: 18 }
                                        span { class: "banner-text", "{reminder_body(locale_str.as_str(), &r, rem_details_now)}" }
                                        div { class: "banner-actions",
                                            button {
                                                class: "btn-proto sm-btn",
                                                onclick: move |_| {
                                                    active_tab.set(Tab::Calendar);
                                                },
                                                "{t(locale_str.as_str(), \"rem.view\")}"
                                            }
                                            button {
                                                class: "icon-btn",
                                                aria_label: t(locale_str.as_str(), "rem.dismiss"),
                                                onclick: move |_| { rem_dismissed.set(true); },
                                                ProtoIconSvg { icon: ProtoIcon::X, size: 16 }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(route) = settings_now {
                            {
                                // Single shared tree for both split-pane and page-by-page
                                // Settings: the list and active sub-page occupy fixed sibling
                                // slots so resizing never unmounts a sub-page (preserving
                                // active pairing codes, scans, open sheets, and typed text),
                                // while leaving a sub-page still unmounts it and runs `use_drop`.
                                let is_split =
                                    layout_now.supports_settings_split() && !setup_connect();
                                let show_list = is_split || route == SettingsRoute::Home;
                                let active_detail = if is_split {
                                    Some(match route {
                                        SettingsRoute::Home => settings_last_pane(),
                                        other => other,
                                    })
                                } else if route == SettingsRoute::Home {
                                    None
                                } else {
                                    Some(route)
                                };
                                let sub_show_back = !is_split;
                                let sub_on_back = Callback::new(move |_| {
                                    if setup_connect() {
                                        leave_setup_connect.call(());
                                    } else if layout_sig().supports_settings_split() {
                                        settings_route.set(None);
                                    } else {
                                        settings_route.set(Some(SettingsRoute::Home));
                                    }
                                });
                                rsx! {
                                    div {
                                        class: if is_split { "settings-split" } else { "settings-single" },
                                        "data-testid": is_split.then_some("settings-split"),
                                        if show_list {
                                            div {
                                                class: if is_split { "settings-list" } else { "settings-pane-pass" },
                                                SettingsHomeScreen {
                                                    locale: locale,
                                                    theme: theme_handler,
                                                    appearance: appearance,
                                                    store: store_handler,
                                                    peers_version: peers_version,
                                                    sync_enabled: sync_enabled,
                                                    aim: aim_now,
                                                    show_back: !is_split,
                                                    active_pane: is_split.then_some(
                                                        active_detail.unwrap_or(SettingsRoute::Devices),
                                                    ),
                                                    on_back: Callback::new(move |_| settings_route.set(None)),
                                                    on_open: Callback::new(move |r| {
                                                        if r != SettingsRoute::Home {
                                                            settings_last_pane.set(r);
                                                        }
                                                        settings_route.set(Some(r));
                                                    }),
                                                }
                                            }
                                        }
                                        if let Some(detail) = active_detail {
                                            div {
                                                class: if is_split { "settings-detail" } else { "settings-pane-pass" },
                                                match detail {
                                                    SettingsRoute::Devices | SettingsRoute::Home => rsx! {
                                                        DevicesScreen {
                                                            locale: locale,
                                                            theme: theme_handler,
                                                            store: store_handler,
                                                            sync: SyncHandleWrapper(sync.clone()),
                                                            status: status,
                                                            pairing_state: pairing_state,
                                                            peers_version: peers_version,
                                                            sync_enabled: sync_enabled,
                                                            demo_mode: demo_mode,
                                                            pair_sheet: pair_sheet,
                                                            in_setup: setup_connect(),
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                        }
                                                    },
                                                    SettingsRoute::Purpose => rsx! {
                                                        PurposeScreen {
                                                            locale: locale,
                                                            appearance: appearance,
                                                            store: store_handler,
                                                            aim: aim_now,
                                                            today: today_now,
                                                            last_period: period_starts(&logs_snapshot).last().copied(),
                                                            show_reminder: show_reminder,
                                                            on_aim: on_aim,
                                                            on_period_back: on_period_back,
                                                            on_open_story: on_open_story,
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                        }
                                                    },
                                                    SettingsRoute::Reminders => rsx! {
                                                        RemindersScreen {
                                                            locale: locale,
                                                            appearance: appearance,
                                                            store: store_handler,
                                                            show_fertile: shows_fertile,
                                                            aim: aim_now,
                                                            today: today_now,
                                                            on_aim: on_aim,
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                        }
                                                    },
                                                    SettingsRoute::Lock => rsx! {
                                                        LockSettingsScreen {
                                                            locale: locale,
                                                            store: store_handler,
                                                            logs: logs_handler,
                                                            selected: selected,
                                                            draft: draft,
                                                            pending_draft: pending_draft,
                                                            locked: locked,
                                                            demo_mode: demo_mode,
                                                            toast: toast_sig,
                                                            sync: SyncHandleWrapper(sync.clone()),
                                                            auto_lock: AutoLockHandle(auto_lock.clone()),
                                                            page_hidden: page_hidden,
                                                            app_paused: app_paused,
                                                            biometric_reenroll: biometric_reenroll,
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                        }
                                                    },
                                                    SettingsRoute::Contacts => rsx! {
                                                        ContactsScreen {
                                                            locale: locale,
                                                            store: store_handler,
                                                            editing: edited_contact,
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                        }
                                                    },
                                                    SettingsRoute::Licenses => rsx! {
                                                        LicensesScreen {
                                                            locale: locale,
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                        }
                                                    },
                                                    SettingsRoute::Data => rsx! {
                                                        DataScreen {
                                                            locale: locale,
                                                            store: store_handler,
                                                            logs: logs_handler,
                                                            selected: selected,
                                                            draft: draft,
                                                            demo_mode: demo_mode,
                                                            toast: toast_sig,
                                                            sharer: FileSharerWrapper(sharer_handler.clone()),
                                                            export_format: format_handler,
                                                            peers_version: peers_version,
                                                            first_start_dismissed: first_start_dismissed,
                                                            sync: SyncHandleWrapper(sync.clone()),
                                                            data_sheet: data_sheet,
                                                            show_back: sub_show_back,
                                                            on_back: sub_on_back,
                                                            on_deleted_all: on_deleted_all,
                                                            on_report: on_report,
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            match tab_now {
                                Tab::Today => rsx! {
                                    TodayView {
                                        logs: logs_snapshot.clone(),
                                        typical: typical_now,
                                        aim: aim_now,
                                        today: today_now,
                                        locale: locale_str.clone(),
                                        demo_mode: demo_mode(),
                                        selected_day: selected_date_now,
                                        on_settings: on_open_settings,
                                        on_open_day: on_open_day,
                                        on_quick_mood: on_quick_mood,
                                        on_load_demo: on_load_demo,
                                        on_future_toast: on_future_toast,
                                        on_open_calendar: on_open_calendar,
                                        on_aim: on_aim,
                                        on_open_purpose: on_open_purpose,
                                        on_open_reminder: on_open_reminder,
                                        on_pill: on_pill,
                                        on_open_story: on_open_story,
                                        on_period_back: on_period_back,
                                    }
                                },
                                Tab::Calendar => rsx! {
                                    CalendarScreen {
                                        logs: logs_snapshot.clone(),
                                        typical: typical_now,
                                        aim: aim_now,
                                        on_typical: on_typical,
                                        today: today_now,
                                        locale: locale_str.clone(),
                                        demo_mode: demo_mode(),
                                        selected_day: selected_date_now,
                                        on_settings: on_open_settings,
                                        on_open_day: on_open_day,
                                        on_future_toast: on_future_toast,
                                        on_load_demo: on_load_demo,
                                    }
                                },
                                Tab::Insights => rsx! {
                                    InsightsScreen {
                                        logs: logs_snapshot.clone(),
                                        typical: typical_now,
                                        aim: aim_now,
                                        today: today_now,
                                        locale: locale_str.clone(),
                                        on_settings: on_open_settings,
                                        on_open_story: on_open_story,
                                        on_report: on_report,
                                    }
                                },
                                Tab::Learn => rsx! {
                                    LearnScreen {
                                        today: today_now,
                                        locale: locale_str.clone(),
                                        daily_shown: daily_shown,
                                        on_settings: on_open_settings,
                                        on_open_story: on_open_story,
                                    }
                                },
                            }
                        }
                    }
                }

                // Log sheet (bottom sheet on Compact, modal dialog on Medium,
                // docked non-modal side panel on Wide so the calendar stays usable).
                if let Some(sel_date) = selected_date_now {
                    LogSheet {
                        date: sel_date,
                        today: today_now,
                        store: store_handler,
                        logs: logs_handler,
                        locale: locale,
                        draft: draft,
                        aim: aim_now,
                        docked: layout_now.is_wide() && settings_now.is_none(),
                        pending_switch: pending_day_switch,
                        on_saved: on_sheet_saved,
                        on_close: on_sheet_close,
                    }
                }

                // Floating toast with Undo.
                ToastBanner {
                    toast: toast_sig(),
                    locale: locale_str.clone(),
                    on_undo: on_toast_undo,
                }

                if report_step() != ReportStep::Closed {
                    DoctorReport {
                        locale: locale_str.clone(),
                        logs: logs_snapshot.clone(),
                        aim: aim_now,
                        today: today_now,
                        store: store_handler,
                        step: report_step,
                    }
                }

                if let Some(article) = story_now {
                    StoryViewer {
                        article: article,
                        locale: locale_str.clone(),
                        on_open: on_open_story,
                        on_close: on_close_story,
                    }
                }
            }
            {render_windows_titlebar(
                locale_str.clone(),
                locked() || show_first_start || story_open || setup_connect() || layout_now.is_compact(),
            )}
        }
    }
}

#[cfg(target_os = "windows")]
fn render_windows_titlebar(locale: String, show_brand: bool) -> Element {
    rsx! {
        crate::titlebar_windows::WindowsTitleBar {
            locale: locale,
            show_brand: show_brand,
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn render_windows_titlebar(_locale: String, _show_brand: bool) -> Element {
    rsx! {}
}

/// Rendered reminder line: today / tomorrow / in-N-days per kind.
/// Shared by the in-app banner and the OS-toast checker.
pub(crate) fn reminder_text(locale: &str, r: &Reminder) -> String {
    let (today_k, tomorrow_k, soon_k) = match r.kind {
        ReminderKind::PeriodDue => ("rem.today_period", "rem.tomorrow_period", "rem.soon_period"),
        ReminderKind::FertileStarts => ("rem.today_fertile", "rem.tomorrow_fertile", "rem.soon_fertile"),
    };
    let key = match r.days_until {
        0 => today_k,
        1 => tomorrow_k,
        _ => soon_k,
    };
    let today = r.date - chrono::Duration::days(r.days_until);
    if r.days_until >= 2 {
        t_plural_small(locale, soon_k, &format!("{soon_k}_few"), soon_k, r.days_until as u64)
            .replace("{date}", &format_date(locale, r.date, today))
    } else {
        t(locale, key)
            .replace("{date}", &format_date(locale, r.date, today))
            .replace("{n}", &r.days_until.to_string())
    }
}

/// Text used for notification surfaces: neutral by default so nothing about
/// cycles appears on the lock screen or notification shade; the user can opt
/// into cycle details in Settings.
pub(crate) fn reminder_body(locale: &str, r: &Reminder, details: bool) -> String {
    if details {
        reminder_text(locale, r)
    } else {
        t(locale, "rem.neutral")
    }
}

/// Translate a [`SyncStatus`] for the view. Unreachable devices are shown
/// as "Last synced …" / "Not synced yet", never as an error; only a failed
/// endpoint start carries a stable error key (`sync.error.<key>`).
pub fn sync_status_text(locale: &str, s: &SyncStatus) -> String {
    match s {
        SyncStatus::Off => t(locale, "sync.status.off"),
        SyncStatus::Idle => String::new(),
        SyncStatus::Syncing { peer } => with_device_name(&t(locale, "sync.status.syncing"), peer),
        SyncStatus::LastSynced { at: Some(ts) } => t(locale, "sync.last_synced").replace(
            "{when}",
            &format_timestamp(locale, ts, local_today()),
        ),
        SyncStatus::LastSynced { at: None } => t(locale, "sync.never_synced_retry"),
        SyncStatus::StartFailed { key } => format!(
            "{}: {}",
            t(locale, "sync.status.start_failed"),
            t(locale, &format!("sync.error.{key}"))
        ),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn mk(kind: ReminderKind, y: i32, m: u32, d: u32, n: i64) -> Reminder {
        Reminder {
            kind,
            date: chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap(),
            days_until: n,
        }
    }

    #[test]
    fn reminder_lines_pick_today_tomorrow_and_count_forms() {
        assert_eq!(
            reminder_text("en", &mk(ReminderKind::PeriodDue, 2026, 9, 10, 0)),
            "Period due today (Thu 10 Sep)"
        );
        assert_eq!(
            reminder_text("en", &mk(ReminderKind::PeriodDue, 2026, 9, 10, 1)),
            "Period due tomorrow (Thu 10 Sep)"
        );
        assert_eq!(
            reminder_text("en", &mk(ReminderKind::PeriodDue, 2026, 9, 10, 3)),
            "Period in 3 days (Thu 10 Sep)"
        );
        assert_eq!(
            reminder_text("de", &mk(ReminderKind::FertileStarts, 2026, 9, 10, 2)),
            "Fruchtbares Fenster beginnt in 2 Tagen (Do. 10. Sept.)"
        );
    }

    #[test]
    fn notification_text_is_neutral_unless_details_are_enabled() {
        let r = mk(ReminderKind::PeriodDue, 2026, 9, 10, 0);
        assert_eq!(reminder_body("en", &r, false), "You have a reminder.");
        assert_eq!(reminder_body("de", &r, false), "Du hast eine Erinnerung.");
        assert_eq!(reminder_body("en", &r, true), reminder_text("en", &r));
        assert!(reminder_body("en", &r, true).contains("Thu 10 Sep"));
    }

    #[test]
    fn appearance_from_prefs_maps_saved_theme_and_switch() {
        let mut prefs = crate::prefs::Prefs::default();
        prefs.theme = "midnight".into();
        prefs.use_system_dark = false;
        let app = appearance_from_prefs(&prefs);
        assert_eq!(app.selected, Theme::Midnight);
        assert!(!app.use_system_dark);
        assert_eq!(app.effective(), Theme::Midnight);

        prefs.theme = "bloom".into();
        let app = appearance_from_prefs(&prefs);
        assert_eq!(app.selected, Theme::Bloom);
        assert_eq!(app.effective(), Theme::Bloom);
    }

    #[test]
    fn unreachable_sync_is_shown_as_last_synced_not_as_an_error() {
        let text = sync_status_text("en", &SyncStatus::LastSynced { at: None });
        assert_eq!(text, "Not synced yet. Will keep trying.");
        assert!(!text.to_lowercase().contains("failed"));
        let text = sync_status_text(
            "en",
            &SyncStatus::LastSynced {
                at: Some("2025-01-01 12:00".into()),
            },
        );
        assert!(text.starts_with("Last synced "));
        assert!(!text.to_lowercase().contains("failed"));
        let text = sync_status_text(
            "de",
            &SyncStatus::LastSynced {
                at: Some("2025-01-01 12:00".into()),
            },
        );
        assert!(text.starts_with("Zuletzt synchronisiert"));
        assert_eq!(
            sync_status_text("en", &SyncStatus::Off),
            "Sync is off"
        );
        assert_eq!(
            sync_status_text("de", &SyncStatus::Off),
            "Sync ist aus"
        );
        assert_eq!(
            sync_status_text("en", &SyncStatus::Syncing { peer: "Phone".into() }),
            "Syncing with \u{2068}Phone\u{2069}…"
        );
        assert!(sync_status_text("en", &SyncStatus::Idle).is_empty());
    }

    #[test]
    fn styles_use_on_accent_token_and_theme_focus_ring() {
        assert!(!APP_CSS.contains("color: #fff;"));
        assert!(APP_CSS.contains("color: var(--on)"));
        assert!(APP_CSS.contains("outline: 3px solid var(--ac);"));
        assert!(APP_CSS.contains("accent-color: var(--ac)"));
        assert!(APP_CSS.contains("animations-paused"));
        assert!(APP_CSS.contains("prefers-reduced-motion: reduce"));
    }

    #[test]
    fn clearing_entry_view_drops_logs_draft_selection_and_toast() {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut log = DayLog::new(d, chrono::Utc::now().naive_utc());
        log.notes = "private".into();
        let mut logs = vec![log.clone()];
        let mut draft = Some(log.clone());
        let mut selected = Some(d);
        let mut toast = Some(ToastState {
            id: 1,
            message: "Saved".into(),
            undo: Some(UndoAction {
                date: d,
                generation: 1,
                previous: Some(log.clone()),
                saved: Some(log),
            }),
        });

        clear_entry_view(&mut logs, &mut draft, &mut selected, &mut toast);

        assert!(logs.is_empty(), "logs signal would keep plaintext entries");
        assert!(draft.is_none(), "open editor draft survived locking");
        assert!(selected.is_none(), "editor selection survived locking");
        assert!(toast.is_none(), "toast with private note survived locking");
    }

    #[test]
    fn pairing_cancels_only_when_hidden_minimized_suspended_or_locked() {
        // Plain focus loss (clicking another desktop window) must NOT cancel.
        assert!(!should_cancel_pairing(true, false, false, false, false, false));
        // Permission dialog must NOT cancel even if visibility flickers.
        assert!(!should_cancel_pairing(false, false, false, true, true, false));
        assert!(!should_cancel_pairing(true, false, false, true, true, false));
        // Minimising, suspending, hiding, or locking DOES cancel.
        assert!(should_cancel_pairing(false, true, false, false, false, false));
        assert!(should_cancel_pairing(false, false, true, false, false, false));
        assert!(should_cancel_pairing(false, false, false, true, false, false));
        assert!(should_cancel_pairing(false, false, false, false, true, true));
    }

    #[test]
    fn locking_saves_unsaved_draft_encrypted_or_keeps_in_memory_only_on_failure() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-lock-draft-{nanos}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pass = b"correct horse";

        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(pass).unwrap();
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut unsaved1 = DayLog::new(d1, chrono::Utc::now().naive_utc());
        unsaved1.notes = "unsaved draft saved encrypted".into();

        // 1. Happy path: draft is saved to the encrypted store before locking,
        //    no in-memory stash needed, and plaintext never appears on disk.
        let stashed = lock_store_preserving_draft(&mut store, Some(unsaved1)).unwrap();
        assert!(stashed.is_none());
        assert!(store.is_locked());
        let raw = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(menstrual_core::security::SnapshotCipher::is_encrypted(&raw));
        assert!(!raw
            .windows(b"unsaved draft saved encrypted".len())
            .any(|w| w == b"unsaved draft saved encrypted"));
        store.unlock(pass).unwrap();
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "unsaved draft saved encrypted");

        // 2. Failure path: block snapshot writes so saving fails -> store STILL
        //    locks, draft is returned in memory only, and NEVER written to disk.
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let mut unsaved2 = DayLog::new(d2, chrono::Utc::now().naive_utc());
        unsaved2.notes = "memory only draft 99ab".into();
        let blocker = dir.join("svea.tmp");
        std::fs::create_dir(&blocker).unwrap();
        let stashed = lock_store_preserving_draft(&mut store, Some(unsaved2.clone())).unwrap();
        assert!(store.is_locked(), "store must still lock when draft save fails");
        assert_eq!(stashed, Some(unsaved2));
        // Confirm no file in `dir` contains the unsaved text in readable form.
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            if entry.path().is_file() {
                let bytes = std::fs::read(entry.path()).unwrap();
                assert!(
                    !bytes
                        .windows(b"memory only draft 99ab".len())
                        .any(|w| w == b"memory only draft 99ab"),
                    "failed draft leaked in plaintext to {:?}",
                    entry.path()
                );
            }
        }
        std::fs::remove_dir(&blocker).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn try_has_lock_returns_none_without_blocking_when_store_is_busy() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-try-lock-{nanos}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Mutex::new(Store::open(&dir).unwrap()));
        assert_eq!(try_has_lock(&store), Some(false));

        // Hold the store mutex on a background thread (simulating Argon2id
        // passphrase verification) and verify `try_has_lock` returns `None`
        // immediately without blocking the UI thread.
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let store_bg = store.clone();
        let handle = std::thread::spawn(move || {
            let _guard = store_bg.lock().unwrap();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        locked_rx.recv().unwrap();

        let start = std::time::Instant::now();
        assert_eq!(try_has_lock(&store), None);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(50),
            "try_has_lock blocked while store mutex was held"
        );

        release_tx.send(()).unwrap();
        handle.join().unwrap();
        assert_eq!(try_has_lock(&store), Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suspended_respects_real_permission_prompt_state_from_auto_lock() {
        let mut st = AutoLockState::new(LockPlatform::Mobile, 1_000);
        // Permission prompt active -> `Suspended` must NOT cancel pairing/scan.
        assert!(!st.step(AutoLockEvent::PermissionPrompt(true), 1_001, true, false));
        assert!(
            !should_cancel_pairing(false, false, true, false, st.permission_prompt_active(), false),
            "Suspended must not cancel QR scan while permission prompt is active"
        );
        // Once the user returns (ending the exception), a later `Suspended` DOES cancel.
        assert!(!st.step(AutoLockEvent::Foregrounded, 1_005, true, false));
        assert!(
            should_cancel_pairing(false, false, true, false, st.permission_prompt_active(), false),
            "Suspended must cancel pairing once permission prompt ended"
        );
    }

    #[test]
    fn connecting_during_setup_goes_back_to_setup_at_once() {
        for sheet in [PairSheet::None, PairSheet::Host, PairSheet::Guest] {
            assert_eq!(
                decide_back_action(sheet, DataSheet::None, false, Some(SettingsRoute::Devices), false, true, false, 2, Tab::Today),
                BackAction::LeaveSetupConnect
            );
        }
    }

    #[test]
    fn back_navigation_pops_one_level_in_strict_priority_order() {
        assert_eq!(
            decide_back_action(PairSheet::Host, DataSheet::Export, true, Some(SettingsRoute::Devices), false, false, false, 0, Tab::Calendar),
            BackAction::ClosePairSheet
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::DeleteAll, true, Some(SettingsRoute::Data), false, false, false, 0, Tab::Calendar),
            BackAction::CloseDataSheet
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, true, None, false, false, false, 0, Tab::Learn),
            BackAction::CloseStory
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, false, Some(SettingsRoute::Reminders), false, false, false, 0, Tab::Calendar),
            BackAction::SettingsHome
        );
        // In Medium/Wide split-pane Settings, both list and sub-page are visible
        // at once, so Back/Escape closes Settings in one step (sheets still pop first).
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, false, Some(SettingsRoute::Reminders), true, false, false, 0, Tab::Calendar),
            BackAction::CloseSettings
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::Export, false, Some(SettingsRoute::Data), true, false, false, 0, Tab::Calendar),
            BackAction::CloseDataSheet
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, false, Some(SettingsRoute::Home), false, false, false, 0, Tab::Calendar),
            BackAction::CloseSettings
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, false, None, false, false, true, 2, Tab::Today),
            BackAction::FirstStartPrev
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, false, None, false, false, false, 0, Tab::Insights),
            BackAction::TabToday
        );
        assert_eq!(
            decide_back_action(PairSheet::None, DataSheet::None, false, None, false, false, false, 0, Tab::Today),
            BackAction::None
        );
    }
}
