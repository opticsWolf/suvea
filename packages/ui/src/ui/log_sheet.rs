//! Prototype v3 slide-up Log Sheet: flow drops, moods, symptom chips, note,
//! clear day, and Save.
//!
//! Closes via drag handle, Escape, X button, or tapping the scrim outside.
//! When unsaved changes exist, closing displays a sticky in-view confirmation
//! bar (Keep editing / Discard / Save), moves focus to "Keep editing", and
//! returns focus when keeping edits. Saving an empty day deletes it cleanly
//! (no empty rows stored or synced) and never fires confetti on removal.

use std::sync::{Arc, Mutex};

use chrono::{Datelike, NaiveDate, Weekday};
use dioxus::html::Key;
use dioxus::prelude::*;

use menstrual_core::model::{DayLog, Flow, Symptom};

use crate::app::draft_has_unsaved_changes;
use crate::calendar::{mood_options, symptom_options};
use crate::i18n::{format_date, t};
use crate::store::Store;
use crate::ui::art::{Art, Illustration};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::purpose::{temperature_wrong, ConceiveEntries};
use crate::ui::shell::{clear_day_with_undo, save_day_with_undo, UndoAction};
use crate::ui::text_field::TextField;

/// Prototype v3 flow options with progressive picture sizes (`px`).
const FLOW_DROPS: [(Flow, &'static str, u32); 6] = [
    (Flow::None, "flow.none", 30),
    (Flow::Spotting, "flow.spotting", 15),
    (Flow::Light, "flow.light", 20),
    (Flow::Moderate, "flow.moderate", 25),
    (Flow::Heavy, "flow.heavy", 30),
    (Flow::VeryHeavy, "flow.very_heavy", 36),
];

/// Own icon of each symptom in `symptom_options()`. `Other` is not offered there.
pub(crate) fn symptom_art(s: Symptom) -> Option<Art> {
    Some(match s {
        Symptom::Cramps => Art::SymCramps,
        Symptom::Headache => Art::SymHeadache,
        Symptom::BreastsTenderness => Art::SymBreasts,
        Symptom::Nausea => Art::SymNausea,
        Symptom::Fatigue => Art::SymFatigue,
        Symptom::Cravings => Art::SymCravings,
        Symptom::Acne => Art::SymAcne,
        Symptom::Bloating => Art::SymBloating,
        Symptom::MoodSwings => Art::SymMoodSwings,
        Symptom::Libido => Art::SymLibido,
        Symptom::Other => return None,
    })
}

fn full_weekday_key(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => "weekday.mon",
        Weekday::Tue => "weekday.tue",
        Weekday::Wed => "weekday.wed",
        Weekday::Thu => "weekday.thu",
        Weekday::Fri => "weekday.fri",
        Weekday::Sat => "weekday.sat",
        Weekday::Sun => "weekday.sun",
    }
}

/// Pure close-guard decision (unit-testable): returns `true` when closing may
/// proceed immediately, `false` when the unsaved-changes confirmation must show.
pub(crate) fn can_close_immediately(draft: Option<&DayLog>, existing: Option<&DayLog>) -> bool {
    match draft {
        Some(d) => !draft_has_unsaved_changes(d, existing),
        None => true,
    }
}

/// Focus helper when the sticky unsaved-changes guard opens: save current
/// focus (e.g. note textarea) and focus "Keep editing" once it is in the DOM.
fn focus_unsaved_guard() {
    let script = r#"(function(){
  var active = document.activeElement;
  if (active && (!active.closest || !active.closest('[data-testid="unsaved-guard"]'))) {
    window.__suveaUnsavedReturn = active;
  }
  var tries = 0;
  function go() {
    var keep = document.querySelector('[data-testid="unsaved-keep"]');
    if (keep) {
      keep.focus({ preventScroll: true });
      return;
    }
    if (++tries < 12) {
      requestAnimationFrame(go);
    }
  }
  go();
})()"#;
    let _ = dioxus::document::eval(script);
}

/// Restore focus to whatever control inside the sheet had focus before the
/// unsaved-changes guard opened.
fn restore_focus_from_unsaved_guard() {
    let script = r#"(function(){
  var prev = window.__suveaUnsavedReturn;
  window.__suveaUnsavedReturn = null;
  function restore() {
    if (prev && document.contains(prev) && prev.focus) {
      prev.focus({ preventScroll: true });
    }
  }
  restore();
  requestAnimationFrame(restore);
})()"#;
    let _ = dioxus::document::eval(script);
}

/// Adaptive Log Sheet:
/// - Compact: slide-up bottom sheet (`docked = false`).
/// - Medium: centered modal dialog (`docked = false`).
/// - Wide: non-modal docked right side panel (`docked = true`) so the calendar
///   stays interactive while logging.
#[component]
pub fn LogSheet(
    date: NaiveDate,
    today: NaiveDate,
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    locale: Signal<String>,
    draft: Signal<Option<DayLog>>,
    /// Show the entries about getting pregnant.
    conceive: bool,
    /// Show whether the pill was taken.
    pill: bool,
    #[props(default = false)] docked: bool,
    mut pending_switch: Signal<Option<NaiveDate>>,
    /// `(UndoAction, celebrate)` — `celebrate` is false when deleting/removing.
    on_saved: Callback<(UndoAction, bool)>,
    on_close: Callback<()>,
) -> Element {
    let mut logs = logs;
    let mut draft = draft;
    let mut error = use_signal(String::new);
    let mut confirm_discard = use_signal(|| false);
    let temperature_typed = use_signal(|| None::<(NaiveDate, String)>);
    let mut drag_close_seq = use_signal(|| 0u64);

    // Reset transient panel messages when switching days in place (Wide docked panel).
    use_effect(use_reactive!(|date| {
        let _ = date;
        error.set(String::new());
        confirm_discard.set(false);
    }));

    // If the user clicked a different day in Calendar while this panel has
    // unsaved edits, surface the sticky unsaved-changes guard immediately.
    use_effect(move || {
        if pending_switch().is_some() {
            confirm_discard.set(true);
            focus_unsaved_guard();
        }
    });

    // Move focus to "Keep editing" once Dioxus commits the sticky unsaved-changes
    // banner to the DOM.
    use_effect(move || {
        if confirm_discard() {
            focus_unsaved_guard();
        }
    });

    let loc = locale();
    let existing = logs.read().iter().find(|l| l.date == date).cloned();
    let has_existing = existing.is_some();

    // Trap keyboard focus only when modal (Compact / Medium). When docked on
    // Wide, release the trap without stealing focus so the user can interact
    // with the calendar or keep typing seamlessly across resizes.
    use_effect(use_reactive!(|docked| {
        if docked {
            crate::focus::release_trap();
        } else {
            crate::focus::open_dialog(".log-sheet-dialog");
        }
    }));

    // Smooth transform-only drag-to-close on the `.grab` handle (zero Rust
    // re-renders during drag; notifies Rust when pulled > 80px).
    use_effect(move || {
        let script = r#"(async function(){
  var grab = document.querySelector('.log-sheet-grab');
  var sheet = document.querySelector('.log-sheet-dialog');
  if (!grab || !sheet) return;
  if (window.__suveaSheetCleanup) {
    try { window.__suveaSheetCleanup(); } catch (e) {}
  }
  var startY = null;
  var onDown = function(e) {
    startY = e.clientY;
    sheet.style.transition = 'none';
    try { grab.setPointerCapture(e.pointerId); } catch (err) {}
  };
  var onMove = function(e) {
    if (startY === null) return;
    var dy = Math.max(0, e.clientY - startY);
    sheet.style.transform = 'translateY(' + dy + 'px)';
  };
  var onUp = function(e) {
    if (startY === null) return;
    var dy = e.clientY - startY;
    startY = null;
    sheet.style.transition = 'transform 0.22s ease';
    sheet.style.transform = '';
    if (dy > 80) {
      try { dioxus.send('drag-close'); } catch (err) {}
    }
  };
  grab.addEventListener('pointerdown', onDown);
  grab.addEventListener('pointermove', onMove);
  grab.addEventListener('pointerup', onUp);
  grab.addEventListener('pointercancel', onUp);
  window.__suveaSheetCleanup = function() {
    grab.removeEventListener('pointerdown', onDown);
    grab.removeEventListener('pointermove', onMove);
    grab.removeEventListener('pointerup', onUp);
    grab.removeEventListener('pointercancel', onUp);
  };
  await new Promise(function(){});
})()"#;
        let mut eval = dioxus::document::eval(script);
        spawn(async move {
            while let Ok(msg) = eval.recv::<String>().await {
                if msg == "drag-close" {
                    drag_close_seq.set(drag_close_seq() + 1);
                }
            }
        });
    });

    // React to a completed downward drag on `.grab` through the same unsaved guard.
    let existing_for_drag = existing.clone();
    let close_for_drag = on_close;
    let mut last_drag_seen = use_signal(|| 0u64);
    if drag_close_seq() != last_drag_seen() {
        last_drag_seen.set(drag_close_seq());
        if can_close_immediately(draft.read().as_ref(), existing_for_drag.as_ref()) {
            close_for_drag.call(());
        } else {
            confirm_discard.set(true);
            focus_unsaved_guard();
        }
    }

    let existing_for_attempt = existing.clone();
    let attempt_close = Callback::new(move |_| {
        if can_close_immediately(draft.read().as_ref(), existing_for_attempt.as_ref()) {
            confirm_discard.set(false);
            on_close.call(());
        } else {
            confirm_discard.set(true);
            focus_unsaved_guard();
        }
    });

    let loc_save = loc.clone();
    let do_save = Callback::new(move |_| {
        let Some(mut log) = (*draft.read()).clone() else {
            return;
        };
        if temperature_wrong(temperature_typed.read().as_ref(), date) {
            confirm_discard.set(false);
            error.set(t(&loc_save, "log.temperature_bad"));
            return;
        }
        log.updated_at = chrono::Utc::now().naive_utc();
        let arc = (*store)();
        let (res, days) = save_day_with_undo(&arc, date, log);
        match res {
            Ok((undo, celebrate)) => {
                error.set(String::new());
                confirm_discard.set(false);
                let mut g = logs.write();
                *g = days;
                on_saved.call((undo, celebrate));
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to save day log");
                confirm_discard.set(false);
                error.set(t(&loc_save, "save.failed"));
            }
        }
    });

    let loc_clear = loc.clone();
    let mut do_clear = move || {
        let arc = (*store)();
        let (res, days) = clear_day_with_undo(&arc, date);
        match res {
            Ok(undo) => {
                error.set(String::new());
                confirm_discard.set(false);
                let mut g = logs.write();
                *g = days;
                on_saved.call((undo, false));
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to clear day");
                error.set(t(&loc_clear, "save.clear_failed"));
            }
        }
    };

    let current = draft();
    let cur_flow = current.as_ref().map(|l| l.flow).unwrap_or(Flow::None);
    let cur_mood = current.as_ref().map(|l| l.mood.clone()).unwrap_or_default();
    let cur_syms = current.as_ref().map(|l| l.symptoms.clone()).unwrap_or_default();
    let cur_notes =
        use_memo(move || draft.read().as_ref().map(|l| l.notes.clone()).unwrap_or_default());

    let heading = if date == today {
        t(&loc, "calendar.today")
    } else {
        t(&loc, full_weekday_key(date.weekday()))
    };
    let subdate = format_date(&loc, date, today);
    let flow_label_now = FLOW_DROPS
        .iter()
        .find(|(f, _, _)| *f == cur_flow)
        .map(|(_, k, _)| t(&loc, k))
        .unwrap_or_default();
    let mood_label_now = if cur_mood.is_empty() {
        String::new()
    } else {
        t(&loc, &cur_mood)
    };
    let sym_count_str = if cur_syms.is_empty() {
        String::new()
    } else {
        cur_syms.len().to_string()
    };
    let error_text = error();

    rsx! {
        if !docked {
            div {
                class: "scrim",
                "data-testid": "sheet-scrim",
                onclick: move |_| attempt_close.call(()),
            }
        }
        div {
            class: if docked { "sheet-wrap sheet-docked" } else { "sheet-wrap" },
            onkeydown: move |ev: KeyboardEvent| {
                if ev.key() == Key::Escape {
                    ev.stop_propagation();
                    attempt_close.call(());
                }
            },
            div {
                class: "sheet log-sheet-dialog",
                role: if docked { "region" } else { "dialog" },
                aria_modal: (!docked).then_some(true),
                aria_label: "{t(&loc, \"day.detail.title\")} {subdate}",
                tabindex: "-1",

                // Drag handle
                div { class: "grab log-sheet-grab", aria_hidden: "true" }

                // Sticky unsaved-changes guard banner: stays pinned inside the
                // visible top of the sheet even when scrolled down to the note.
                if confirm_discard() {
                    div {
                        class: "unsaved-bar",
                        role: "alert",
                        "data-testid": "unsaved-guard",
                        div { style: "font-weight:700;font-size:.9rem;", "{t(&loc, \"sheet.unsaved_title\")}" }
                        div { class: "mu sm", style: "margin-top:2px;", "{t(&loc, \"sheet.unsaved_body\")}" }
                        div { class: "unsaved-actions",
                            button {
                                class: "btn-proto g sm-btn",
                                "data-testid": "unsaved-keep",
                                onclick: move |_| {
                                    pending_switch.set(None);
                                    confirm_discard.set(false);
                                    restore_focus_from_unsaved_guard();
                                },
                                "{t(&loc, \"sheet.keep_editing\")}"
                            }
                            button {
                                class: "btn-proto r sm-btn",
                                "data-testid": "unsaved-discard",
                                onclick: move |_| {
                                    confirm_discard.set(false);
                                    on_close.call(());
                                },
                                "{t(&loc, \"sheet.discard\")}"
                            }
                            button {
                                class: "btn-proto sm-btn",
                                "data-testid": "unsaved-save",
                                onclick: move |_| do_save.call(()),
                                "{t(&loc, \"day.detail.save\")}"
                            }
                        }
                    }
                }

                // Header
                div { class: "top", style: "margin-bottom:4px;",
                    div { class: "top-text",
                        div { class: "hi", "{heading}" }
                        div { class: "mu", "{subdate}" }
                    }
                    button {
                        class: "rb",
                        "data-testid": "sheet-close",
                        aria_label: "{t(&loc, \"a11y.close\")}",
                        title: "{t(&loc, \"a11y.close\")}",
                        onclick: move |_| attempt_close.call(()),
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }

                // Bleeding / Flow drops
                div { class: "lab",
                    "{t(&loc, \"day.detail.bleeding\")}"
                    span { "{flow_label_now}" }
                }
                div { class: "flow", role: "group", aria_label: "{t(&loc, \"day.detail.bleeding\")}",
                    for (idx, (flow_val, fkey, drop_px)) in FLOW_DROPS.into_iter().enumerate() {
                        button {
                            key: "{idx}",
                            "data-testid": "flow-{idx}",
                            aria_label: "{t(&loc, fkey)}",
                            title: "{t(&loc, fkey)}",
                            aria_pressed: cur_flow == flow_val,
                            onclick: move |_| {
                                confirm_discard.set(false);
                                let mut g = draft.write();
                                if let Some(l) = g.as_mut() {
                                    l.flow = flow_val;
                                    l.bleeding = flow_val != Flow::None;
                                }
                            },
                            span { style: "width:{drop_px}px;height:{drop_px}px;",
                                Illustration {
                                    art: if flow_val == Flow::None { Art::FlowNone } else { Art::FlowDrop },
                                    class: "flow-art",
                                }
                            }
                        }
                    }
                }

                // Mood
                div { class: "lab",
                    "{t(&loc, \"day.detail.mood\")}"
                    span { "{mood_label_now}" }
                }
                div { class: "moods", role: "group", aria_label: "{t(&loc, \"day.detail.mood\")}",
                    for (idx, (art, mkey)) in mood_options().into_iter().enumerate() {
                        button {
                            key: "{mkey}",
                            "data-testid": "mood-{idx}",
                            aria_label: "{t(&loc, mkey)}",
                            title: "{t(&loc, mkey)}",
                            aria_pressed: cur_mood == mkey,
                            onclick: move |_| {
                                confirm_discard.set(false);
                                let mut g = draft.write();
                                if let Some(l) = g.as_mut() {
                                    if l.mood == mkey {
                                        l.mood.clear();
                                    } else {
                                        l.mood = mkey.to_string();
                                    }
                                }
                            },
                            Illustration { art, class: "mood-art" }
                        }
                    }
                }

                // Symptoms
                div { class: "lab",
                    "{t(&loc, \"day.detail.symptoms\")}"
                    span { "{sym_count_str}" }
                }
                div { class: "chips", role: "group", aria_label: "{t(&loc, \"day.detail.symptoms\")}",
                    for (idx, (sym, skey)) in symptom_options().into_iter().enumerate() {
                        button {
                            key: "{skey}",
                            "data-testid": "symptom-{idx}",
                            aria_pressed: cur_syms.contains(&sym),
                            onclick: move |_| {
                                confirm_discard.set(false);
                                let mut g = draft.write();
                                if let Some(l) = g.as_mut() {
                                    if let Some(pos) = l.symptoms.iter().position(|s| *s == sym) {
                                        l.symptoms.remove(pos);
                                    } else {
                                        l.symptoms.push(sym);
                                    }
                                }
                            },
                            if let Some(art) = symptom_art(sym) {
                                Illustration { art, class: "sym-art" }
                            }
                            "{t(&loc, skey)}"
                        }
                    }
                }

                if pill {
                    div { class: "lab", "{t(&loc, \"prevent.method\")}" }
                    div { class: "chips",
                        button {
                            "data-testid": "log-pill",
                            aria_pressed: current.as_ref().is_some_and(DayLog::pill_taken),
                            onclick: move |_| {
                                confirm_discard.set(false);
                                if let Some(log) = draft.write().as_mut() {
                                    log.toggle_pill();
                                }
                            },
                            "{t(&loc, \"prevent.taken\")}"
                        }
                    }
                }

                if conceive {
                    ConceiveEntries {
                        locale: loc.clone(),
                        date: date,
                        draft: draft,
                        typed: temperature_typed,
                        on_edit: move |_| {
                            confirm_discard.set(false);
                            error.set(String::new());
                        },
                    }
                }

                // Note
                div { style: "margin-top:14px;",
                    TextField {
                        class: "inp",
                        "data-testid": "log-note",
                        rows: 2,
                        aria_label: "{t(&loc, \"day.detail.notes\")}",
                        placeholder: "{t(&loc, \"sheet.note_placeholder\")}",
                        text: cur_notes,
                        on_type: move |typed: String| {
                            confirm_discard.set(false);
                            let mut g = draft.write();
                            if let Some(l) = g.as_mut() {
                                l.notes = typed;
                            }
                        },
                    }
                }

                if !error_text.is_empty() {
                    p { class: "err-text", role: "alert", "data-testid": "log-error", "{error_text}" }
                }

                // Actions: Clear day (when an entry exists) + Save
                div { class: "sheet-actions",
                    if has_existing {
                        button {
                            class: "btn-proto g btn-clear",
                            "data-testid": "log-clear",
                            onclick: move |_| do_clear(),
                            "{t(&loc, \"day.detail.clear\")}"
                        }
                    }
                    button {
                        class: "btn-proto btn-save",
                        "data-testid": "log-save",
                        onclick: move |_| do_save.call(()),
                        "{t(&loc, \"day.detail.save\")}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_guard_allows_clean_close_and_blocks_dirty_close() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let blank = DayLog::new(d, chrono::Utc::now().naive_utc());
        assert!(can_close_immediately(Some(&blank), None));

        let mut dirty = blank.clone();
        dirty.mood = "mood.good".into();
        assert!(!can_close_immediately(Some(&dirty), None));

        // Same as saved -> clean close.
        assert!(can_close_immediately(Some(&dirty), Some(&dirty)));

        // Note edited -> dirty.
        let mut note_edited = dirty.clone();
        note_edited.notes = "tired".into();
        assert!(!can_close_immediately(Some(&note_edited), Some(&dirty)));
    }
}
