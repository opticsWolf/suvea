//! Prototype v3 First Start onboarding in four steps.
//!
//! Appears ONLY when the store opened cleanly, is unlocked, is not in demo
//! mode, has zero logged entries AND zero paired devices (never on recovery,
//! failed load, or while waiting for a paired device's sync to arrive).
//!
//! - Step 0: Welcome ("Know your rhythm") + Connect an existing device + Skip.
//! - Step 1: Privacy & optional passphrase lock ("Kept on your devices", never forced).
//! - Step 2: What the app is used for; following the cycle unless changed.
//! - Step 3: First day of last period (strictly `<= today`), with "I don't know".
//!
//!   The usual cycle and period length can be added there too.
//!
//! Skipping writes nothing to disk; "I don't know" only keeps added
//! lengths and the purpose.

use std::sync::{Arc, Mutex};

use chrono::{Datelike, NaiveDate};
use dioxus::prelude::*;

use menstrual_core::model::{DayLog, Flow};
use menstrual_core::predictions::{Typical, DEFAULT_CYCLE_LENGTH_DAYS, DEFAULT_PERIOD_LENGTH_DAYS};
use menstrual_core::purpose::{Aim, Purpose};
use menstrual_core::security::{BiometricAvailability, BiometricKind};

use crate::calendar::reseed;
use crate::i18n::{format_date, locale_info, t, SUPPORTED_LOCALES};
use crate::lock::AutoLockHandle;
use crate::store::Store;
use crate::theme::Appearance;
use crate::ui::art::{Art, Illustration};
use crate::ui::biometric_switch::BiometricSwitch;
use crate::ui::date_picker::DatePicker;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::purpose::PurposeChoice;
use crate::ui::settings::{rem_prefs, save_prefs, LanguageGrid};
use crate::ui::typical::TypicalFields;

/// Pure eligibility gate for showing First Start.
pub(crate) fn should_show_first_start(
    locked: bool,
    demo_mode: bool,
    logs_empty: bool,
    paired_devices_empty: bool,
    dismissed: bool,
) -> bool {
    !locked && !demo_mode && logs_empty && paired_devices_empty && !dismissed
}

/// Whether to stay on the privacy step after a passphrase was set or entered,
/// because fingerprint or face can still be turned on there.
pub(crate) fn offers_biometrics(store: &Store) -> bool {
    store.has_lock()
        && !store.biometrics_enabled()
        && matches!(store.biometric_availability(), Some(BiometricAvailability::Available(_)))
}

/// Validate the optional last-period start date chosen on step 2.
///
/// - Empty string -> `Ok(None)` (user chose not to enter a date; write nothing).
/// - Valid ISO date `<= today` -> `Ok(Some(date))`.
/// - Future date (`date > today`) -> `Err("start.date_future")`.
/// - Malformed string -> `Err("start.date_invalid")`.
pub(crate) fn validate_first_start_date(
    raw: &str,
    today: NaiveDate,
) -> Result<Option<NaiveDate>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| "start.date_invalid")?;
    if parsed > today {
        return Err("start.date_future");
    }
    Ok(Some(parsed))
}

/// The last step, counted from 0.
const LAST: u8 = 3;

/// First Start full-screen view.
#[component]
pub fn FirstStartScreen(
    locale: Signal<String>,
    appearance: Signal<Appearance>,
    today: NaiveDate,
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    step: Signal<u8>,
    just_locked: Signal<bool>,
    locked: Signal<bool>,
    auto_lock: AutoLockHandle,
    page_hidden: Signal<bool>,
    app_paused: Signal<bool>,
    biometric_reenroll: Signal<Option<BiometricKind>>,
    /// The calendar for the date is open.
    date_open: Signal<bool>,
    on_skip: Callback<()>,
    on_connect_device: Callback<()>,
    on_setup_lock: Callback<()>,
    on_lock: Callback<()>,
    on_done: Callback<()>,
) -> Element {
    let mut locale_sig = locale;
    let locale = locale_sig();
    let mut step = step;
    let mut date_open = date_open;
    let mut logs = logs;
    let mut date_input = use_signal(String::new);
    let mut date_err = use_signal(String::new);
    let mut typical = use_signal(Typical::default);
    let mut purpose = use_signal(Purpose::default);
    let mut more_open = use_signal(bool::default);
    let mut lang_open = use_signal(|| false);
    let prefs_msg = use_signal(String::new);

    let (has_lock, device_encrypted, has_biometrics) = store()
        .lock()
        .map(|g| {
            let available =
                matches!(g.biometric_availability(), Some(BiometricAvailability::Available(_)));
            (g.has_lock(), g.is_device_encrypted(), available)
        })
        .unwrap_or_default();
    let biometrics_on = use_signal(|| store().lock().is_ok_and(|g| g.biometrics_enabled()));
    let privacy_body = if device_encrypted {
        t(&locale, "start.s2.body_phone")
    } else {
        t(&locale, "start.s2.body")
    };
    let cur_step = step().min(LAST);

    // Horizontal swipe between onboarding steps with non-passive touch handling.
    let mut swipe_dir = use_signal(|| 0i32);
    let mut swipe_seq = use_signal(|| 0u64);
    use_effect(move || {
        let script = r#"(async function(){
  var el = document.querySelector('[data-testid="first-start"]');
  if (!el) return;
  if (window.__suveaObCleanup) { try { window.__suveaObCleanup(); } catch (e) {} }
  var sx = 0, sy = 0, tracking = false, lockedX = false;
  function onStart(e) {
    if (e.target && e.target.closest && e.target.closest('input,button')) return;
    var pt = e.touches ? e.touches[0] : e;
    sx = pt.clientX; sy = pt.clientY; tracking = true; lockedX = false;
  }
  function onMove(e) {
    if (!tracking) return;
    var pt = e.touches ? e.touches[0] : e;
    var dx = pt.clientX - sx, dy = pt.clientY - sy;
    if (!lockedX && Math.abs(dx) > 12 && Math.abs(dx) > Math.abs(dy)) lockedX = true;
    if (lockedX && e.cancelable) e.preventDefault();
  }
  function onEnd(e) {
    if (!tracking) return;
    tracking = false;
    var pt = e.changedTouches ? e.changedTouches[0] : e;
    var dx = pt.clientX - sx;
    if (Math.abs(dx) > 50) {
      try { dioxus.send(dx < 0 ? 1 : -1); } catch (err) {}
    }
  }
  el.addEventListener('touchstart', onStart, { passive: true });
  el.addEventListener('touchmove', onMove, { passive: false });
  el.addEventListener('touchend', onEnd, { passive: true });
  window.__suveaObCleanup = function() {
    el.removeEventListener('touchstart', onStart);
    el.removeEventListener('touchmove', onMove);
    el.removeEventListener('touchend', onEnd);
  };
  await new Promise(function(){});
})()"#;
        let mut eval = dioxus::document::eval(script);
        spawn(async move {
            while let Ok(dir) = eval.recv::<i32>().await {
                swipe_dir.set(dir);
                swipe_seq.set(swipe_seq().wrapping_add(1));
            }
        });
    });

    let mut last_seq = use_signal(|| 0u64);
    if swipe_seq() != last_seq() {
        last_seq.set(swipe_seq());
        let dir = swipe_dir();
        if dir > 0 && cur_step < LAST {
            step.set(cur_step + 1);
        } else if dir < 0 && cur_step > 0 {
            step.set(cur_step - 1);
        }
    }

    let date_val = date_input();
    let parsed_preview = validate_first_start_date(&date_val, today).ok().flatten();
    let loc_finish = locale.clone();
    let on_primary = Callback::new(move |_| {
        let s = step();
        if s < LAST {
            step.set(s + 1);
            return;
        }
        match validate_first_start_date(&date_input(), today) {
            Ok(chosen) => {
                let log = chosen.map(|date| {
                let mut log = DayLog::new(date, chrono::Utc::now().naive_utc());
                log.bleeding = true;
                log.flow = Flow::Moderate;
                log
                });
                let res = {
                    let arc = store();
                    let mut guard = arc.lock().unwrap();
                    let named = match typical() {
                        none if none == Typical::default() => Ok(()),
                        named => guard.set_typical(named),
                    };
                    let aim = Aim::default().switched(purpose(), today, chosen);
                    named
                        .and_then(|()| if aim == guard.aim() { Ok(()) } else { guard.set_aim(aim) })
                        .and_then(|()| log.clone().map_or(Ok(()), |log| guard.upsert(log)))
                };
                match res {
                    // Nothing entered: write nothing and enter Today.
                    Ok(()) if log.is_none()
                        && typical() == Typical::default()
                        && purpose() == Purpose::default() => on_skip.call(()),
                    Ok(()) => {
                        date_err.set(String::new());
                        reseed(&store, &mut logs);
                        on_done.call(());
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "first start save failed");
                        date_err.set(t(&loc_finish, "save.failed"));
                    }
                }
            }
            Err(key) => {
                date_err.set(t(&loc_finish, key));
            }
        }
    });

    let more_hint = t(&locale, "start.more_hint")
        .replace("{cycle}", &DEFAULT_CYCLE_LENGTH_DAYS.to_string())
        .replace("{period}", &DEFAULT_PERIOD_LENGTH_DAYS.to_string());
    let err_now = date_err();

    rsx! {
        // Beside the steps, so that a swipe in it does not turn them.
        if cur_step == LAST && date_open() {
            DatePicker {
                locale: locale.clone(),
                title: t(&locale, "start.s3.title"),
                today: today,
                value: parsed_preview,
                on_pick: move |day: NaiveDate| {
                    date_input.set(day.to_string());
                    date_err.set(String::new());
                    date_open.set(false);
                },
                on_close: move |_| date_open.set(false),
            }
        }
        div {
            class: "full ob-full",
            "data-testid": "first-start",
            div { class: "ob-inner",
                // Top bar: Back on every step but the first, Skip on every step but the last
                div { class: "ob-top",
                    if cur_step > 0 {
                        button {
                            class: "rb",
                            "data-testid": "back",
                            aria_label: "{t(&locale, \"a11y.back\")}",
                            onclick: move |_| step.set(cur_step - 1),
                            ProtoIconSvg { icon: ProtoIcon::Back }
                        }
                    } else {
                        span {}
                    }
                    if cur_step < LAST {
                        button {
                            class: "btn-proto g sm-btn",
                            "data-testid": "start-skip",
                            onclick: move |_| on_skip.call(()),
                            "{t(&locale, \"start.skip\")}"
                        }
                    }
                }

                // Step content
                div { key: "{cur_step}", class: "c an",
                    if cur_step == 0 {
                        div { class: "orb", aria_hidden: "true",
                            ProtoIconSvg { icon: ProtoIcon::Drop }
                        }
                        h1 { class: "hi", style: "margin:0;", "{t(&locale, \"start.s1.title\")}" }
                        p { class: "mu ob-copy", "{t(&locale, \"start.s1.body\")}" }
                        button {
                            class: "ob-lang-btn",
                            "data-testid": "start-language",
                            aria_expanded: lang_open(),
                            aria_label: "{t(&locale, \"menu.language\")}: {locale_info(&locale).unwrap_or(&SUPPORTED_LOCALES[0]).native_name}",
                            onclick: move |_| lang_open.set(!lang_open()),
                            Illustration { art: Art::for_locale(&locale), class: "lang-pic" }
                            span { "{locale_info(&locale).unwrap_or(&SUPPORTED_LOCALES[0]).native_name}" }
                        }
                        if lang_open() {
                            div { class: "card ob-lang-card", "data-testid": "start-language-list",
                                LanguageGrid {
                                    current: locale.clone(),
                                    group_label: t(&locale, "menu.language"),
                                    on_pick: move |code: String| {
                                        locale_sig.set(code);
                                        let (p, f, l, d) = rem_prefs(&store);
                                        save_prefs(&locale_sig, &appearance, p, f, l, d, &store, prefs_msg);
                                        lang_open.set(false);
                                    },
                                }
                            }
                        }
                    } else if cur_step == 1 {
                        div { class: "orb", aria_hidden: "true",
                            ProtoIconSvg { icon: ProtoIcon::Lock }
                        }
                        h1 { class: "hi", style: "margin:0;", "{t(&locale, \"start.s2.title\")}" }
                        p { class: "mu ob-copy", "{privacy_body}" }
                        if has_lock {
                            LockedNote { locale: locale.clone() }
                            if has_biometrics {
                                div { class: "ob-typical",
                                    BiometricSwitch {
                                        locale: locale.clone(),
                                        store: store,
                                        enabled: biometrics_on,
                                        locked: locked,
                                        auto_lock: auto_lock,
                                        page_hidden: page_hidden,
                                        app_paused: app_paused,
                                        reenroll: biometric_reenroll,
                                        on_lock: on_lock,
                                    }
                                }
                            }
                        } else {
                            button {
                                class: "btn-proto g",
                                "data-testid": "start-lock",
                                style: "max-width:320px;margin-top:6px;",
                                onclick: move |_| on_setup_lock.call(()),
                                "{t(&locale, \"lock.setup_row\")}"
                            }
                        }
                    } else if cur_step == 2 {
                        if just_locked() {
                            LockedNote { locale: locale.clone() }
                        }
                        h1 { class: "hi", style: "margin:0;", "{t(&locale, \"purpose.start_title\")}" }
                        PurposeChoice {
                            locale: locale.clone(),
                            value: Some(purpose()),
                            on_pick: move |picked| purpose.set(picked),
                        }
                        p { class: "mu sm", "{t(&locale, \"purpose.note\")}" }
                    } else {
                        div { class: if more_open() { "orb orb-sm orb-xs" } else { "orb" }, aria_hidden: "true",
                            if let Some(d) = parsed_preview {
                                b { class: "ob-day-num", "{d.day()}" }
                            } else {
                                ProtoIconSvg { icon: ProtoIcon::Drop }
                            }
                        }
                        h1 { class: "hi", style: "margin:0;", "{t(&locale, \"start.s3.title\")}" }
                        p { class: "mu ob-copy", "{t(&locale, \"start.s3.hint\")}" }
                        button {
                            class: if parsed_preview.is_some() { "inp ob-date" } else { "inp ob-date empty" },
                            "data-testid": "start-date",
                            aria_haspopup: "dialog",
                            onclick: move |_| date_open.set(true),
                            span {
                                if let Some(d) = parsed_preview {
                                    "{format_date(&locale, d, today)}"
                                } else {
                                    "{t(&locale, \"start.date_empty\")}"
                                }
                            }
                            ProtoIconSvg { icon: ProtoIcon::Cal, size: 20 }
                        }
                        if !err_now.is_empty() {
                            p { class: "err-text", role: "alert", "data-testid": "start-date-error", "{err_now}" }
                        }
                        button {
                            class: "ob-more",
                            "data-testid": "start-more",
                            aria_expanded: more_open(),
                            onclick: move |_| more_open.set(!more_open()),
                            span { aria_hidden: "true", if more_open() { "−" } else { "+" } }
                            "{t(&locale, \"start.more\")}"
                        }
                        if more_open() {
                            div { class: "card ob-typical", "data-testid": "start-typical",
                                TypicalFields {
                                    locale: locale.clone(),
                                    value: typical(),
                                    on_change: move |value| typical.set(value),
                                }
                                p { class: "mu sm", "{more_hint}" }
                            }
                        }
                    }
                }

                // Bottom dots + primary & secondary actions
                div { class: "ob-foot",
                    div { class: "dots", aria_hidden: "true",
                        for k in 0..=LAST {
                            i { key: "{k}", class: if k == cur_step { "on" } else { "" } }
                        }
                    }
                    // On the first step, before anything can be skipped.
                    if cur_step == 0 {
                        p { class: "ob-health", "data-testid": "start-health",
                            b { "{t(&locale, \"start.health_title\")}" }
                            "{t(&locale, \"start.health_body\")}"
                        }
                    }
                    button {
                        class: "btn-proto",
                        "data-testid": "start-next",
                        onclick: move |_| on_primary.call(()),
                        if cur_step == LAST {
                            "{t(&locale, \"start.show_cycle\")}"
                        } else {
                            "{t(&locale, \"start.continue\")}"
                        }
                    }
                    if cur_step == LAST {
                        button {
                            class: "btn-proto g",
                            "data-testid": "start-skip",
                            style: "margin-top:8px;",
                            onclick: move |_| {
                                date_input.set(String::new());
                                on_primary.call(());
                            },
                            "{t(&locale, \"start.dont_know\")}"
                        }
                    }
                    button {
                        class: "ob-link",
                        "data-testid": "start-connect",
                        onclick: move |_| on_connect_device.call(()),
                        "{t(&locale, \"start.connect_device\")}"
                    }
                }
            }
        }
    }
}

/// Confirms that the passphrase lock is on.
#[component]
fn LockedNote(locale: String) -> Element {
    rsx! {
        p { class: "ob-locked", role: "status", "data-testid": "start-locked",
            ProtoIconSvg { icon: ProtoIcon::Lock }
            "{t(&locale, \"start.lock_active\")}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_start_gate_requires_unlocked_empty_unpaired_store() {
        assert!(should_show_first_start(false, false, true, true, false));
        // Locked -> never show
        assert!(!should_show_first_start(true, false, true, true, false));
        // Demo mode -> never show
        assert!(!should_show_first_start(false, true, true, true, false));
        // Already has logs -> never show
        assert!(!should_show_first_start(false, false, false, true, false));
        // Already paired (waiting for sync to arrive!) -> NEVER show
        assert!(!should_show_first_start(false, false, true, false, false));
        // Dismissed in this session -> don't re-show until delete-all resets it
        assert!(!should_show_first_start(false, false, true, true, true));
    }

    #[test]
    fn first_start_date_rejects_future_and_allows_blank_or_past() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        assert_eq!(validate_first_start_date("", today), Ok(None));
        assert_eq!(validate_first_start_date("   ", today), Ok(None));
        assert_eq!(
            validate_first_start_date("2026-12-25", today),
            Ok(Some(today))
        );
        assert_eq!(
            validate_first_start_date("2026-12-02", today),
            Ok(Some(NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()))
        );
        // Future date MUST be rejected.
        assert_eq!(
            validate_first_start_date("2026-12-26", today),
            Err("start.date_future")
        );
        assert_eq!(
            validate_first_start_date("not-a-date", today),
            Err("start.date_invalid")
        );
    }
}
