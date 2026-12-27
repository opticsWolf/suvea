//! Prototype v3 Lock sub-screen: orb status card, Lock now / Set up lock,
//! change passphrase, and renew encryption key (all using `Zeroizing` buffers
//! and zeroized on unmount).

use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;
use zeroize::Zeroizing;

use menstrual_core::model::DayLog;
use menstrual_core::security::{
    generate_biometric_id, validate_new_passphrase, BiometricAvailability, BiometricError,
    BiometricKind, SecurityError,
};

use crate::i18n::t;
use crate::lock::{
    back_in_front, biometric_kind_name, biometric_prompt_texts, lock_clock_secs, lock_error_text,
    zeroize_string_signal, AutoLockEvent, AutoLockHandle,
};
use crate::store::Store;
use crate::ui::actions::{lock_now_action, start_lock_setup_action, SyncHandleWrapper};
use crate::ui::busy::{painted, Busy, BusyScreen};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::settings::SubScreenHeader;
use crate::ui::shell::ToastState;
use crate::ui::strength::{strength_of, StrengthMeter};
use crate::ui::text_field::TextField;

/// Lock settings sub-screen component.
#[component]
pub fn LockSettingsScreen(
    locale: Signal<String>,
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    selected: Signal<Option<NaiveDate>>,
    draft: Signal<Option<DayLog>>,
    pending_draft: Signal<Option<DayLog>>,
    locked: Signal<bool>,
    demo_mode: Signal<bool>,
    toast: Signal<Option<ToastState>>,
    sync: SyncHandleWrapper,
    auto_lock: AutoLockHandle,
    page_hidden: Signal<bool>,
    app_paused: Signal<bool>,
    biometric_reenroll: Signal<Option<BiometricKind>>,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    let loc = locale();
    let (has_lock, device_encrypted, bio_availability, bio_initial_enabled) = store()
        .lock()
        .map(|g| {
            (
                g.has_lock(),
                g.is_device_encrypted(),
                g.biometric_availability(),
                g.biometrics_enabled(),
            )
        })
        .unwrap_or((false, false, None, false));
    let (state_title, state_hint) = if device_encrypted {
        ("set.lock.encrypted_title", "lock.hint_setup_phone")
    } else {
        ("set.lock.not_encrypted_title", "lock.hint_setup")
    };

    let mut bio_enabled = use_signal(move || bio_initial_enabled);
    let mut bio_busy = use_signal(bool::default);
    let mut bio_status = use_signal(String::new);
    let mut bio_is_err = use_signal(bool::default);
    let mut show_change = use_signal(bool::default);
    let mut show_rotate = use_signal(bool::default);
    let mut old_pw = use_signal(String::new);
    let mut new_pw = use_signal(String::new);
    let mut cf_pw = use_signal(String::new);
    let mut rot_pw = use_signal(String::new);
    // A passphrase or key is being changed.
    let mut busy = use_signal(|| None::<Busy>);
    let pw_status = use_signal(String::new);
    let pw_is_err = use_signal(bool::default);

    // Zeroize every typed passphrase on unmount.
    let (mut old_drop, mut new_drop, mut cf_drop, mut rot_drop) = (old_pw, new_pw, cf_pw, rot_pw);
    use_drop(move || {
        zeroize_string_signal(&mut old_drop);
        zeroize_string_signal(&mut new_drop);
        zeroize_string_signal(&mut cf_drop);
        zeroize_string_signal(&mut rot_drop);
    });

    let sync_lock = sync.clone();
    let lock_now_cb = Callback::new(move |_| {
        lock_now_action(
            store,
            logs,
            selected,
            draft,
            pending_draft,
            locked,
            demo_mode,
            toast,
            &sync_lock.0,
        );
    });

    let sync_setup = sync.clone();
    let mut logs_setup = logs;
    let mut sel_setup = selected;
    let mut draft_setup = draft;
    let mut demo_setup = demo_mode;
    let mut toast_setup = toast;
    let mut locked_setup = locked;
    let lock_setup_cb = Callback::new(move |_| {
        if let Err(e) = start_lock_setup_action(
            &store,
            &mut logs_setup,
            &mut sel_setup,
            &mut draft_setup,
            &mut demo_setup,
            &mut toast_setup,
            &mut locked_setup,
            &sync_setup.0,
        ) {
            tracing::error!(error = %e, "demo exit before lock setup failed");
        }
    });

    let loc_c = loc.clone();
    let (mut old_c, mut new_c, mut cf_c, mut pw_c, mut err_c) =
        (old_pw, new_pw, cf_pw, pw_status, pw_is_err);
    let change_action = Callback::new(move |_| {
        let o = Zeroizing::new(old_c());
        let n = Zeroizing::new(new_c());
        let c = Zeroizing::new(cf_c());
        if validate_new_passphrase(n.as_bytes()).is_err() {
            err_c.set(true);
            pw_c.set(t(&loc_c, "lock.too_short"));
            return;
        }
        if *n != *c {
            err_c.set(true);
            pw_c.set(t(&loc_c, "lock.mismatch"));
            return;
        }
        drop(c);
        if busy.peek().is_some() {
            return;
        }
        busy.set(Some(Busy::Locking));
        let loc_c = loc_c.clone();
        spawn(async move {
            painted().await;
            let res = { store().lock().unwrap().change_passphrase(o.as_bytes(), n.as_bytes()) };
            drop(o);
            drop(n);
            busy.set(None);
            match res {
                Ok(()) => {
                    zeroize_string_signal(&mut old_c);
                    zeroize_string_signal(&mut new_c);
                    zeroize_string_signal(&mut cf_c);
                    err_c.set(false);
                    pw_c.set(t(&loc_c, "lock.changed"));
                }
                Err(e) => {
                    if !matches!(
                        e,
                        crate::store::StoreError::Security(
                            SecurityError::WrongPin
                                | SecurityError::PassphraseTooShort
                                | SecurityError::RetryAfter(_)
                        ) | crate::store::StoreError::Locked
                    ) {
                        tracing::error!(error = %e, "passphrase change failed");
                    }
                    err_c.set(true);
                    pw_c.set(lock_error_text(&loc_c, &e));
                }
            }
        });
    });

    let loc_r = loc.clone();
    let (mut rot_c, mut pw_r, mut err_r) = (rot_pw, pw_status, pw_is_err);
    let rotate_bio_kind = match bio_availability {
        Some(BiometricAvailability::Available(k) | BiometricAvailability::NotEnrolled(k)) => Some(k),
        _ => None,
    };
    let rotate_action = Callback::new(move |_| {
        let pw = Zeroizing::new(rot_c());
        if busy.peek().is_some() {
            return;
        }
        busy.set(Some(Busy::Locking));
        let loc_r = loc_r.clone();
        spawn(async move {
            painted().await;
            let (was_bio_on, res) = {
                let arc = store();
                let mut guard = arc.lock().unwrap();
                let was = guard.biometrics_enabled();
                let res = guard.rotate_key(pw.as_bytes());
                (was, res)
            };
            drop(pw);
            busy.set(None);
            match res {
                Ok(()) => {
                    zeroize_string_signal(&mut rot_c);
                    bio_enabled.set(false);
                    err_r.set(false);
                    if was_bio_on {
                        let kind = rotate_bio_kind.unwrap_or(BiometricKind::Generic);
                        let name = biometric_kind_name(&loc_r, kind);
                        pw_r.set(t(&loc_r, "lock.bio_rotated_off").replace("{name}", &name));
                    } else {
                        pw_r.set(t(&loc_r, "lock.rotated"));
                    }
                }
                Err(e) => {
                    if !matches!(
                        e,
                        crate::store::StoreError::Security(
                            SecurityError::WrongPin | SecurityError::RetryAfter(_)
                        ) | crate::store::StoreError::Locked
                    ) {
                        tracing::error!(error = %e, "key rotation failed");
                    }
                    err_r.set(true);
                    pw_r.set(lock_error_text(&loc_r, &e));
                }
            }
        });
    });

    // Biometrics toggle handler (phones only, when a passphrase lock exists).
    let loc_bio = loc.clone();
    let sync_bio = sync.clone();
    let auto_lock_bio = auto_lock.clone();
    let mut bio_reenroll_clear = biometric_reenroll;
    let toggle_biometrics = Callback::new(move |kind: BiometricKind| {
        if *bio_busy.peek() {
            return;
        }
        let name = biometric_kind_name(&loc_bio, kind);
        if bio_enabled() {
            let res = store().lock().unwrap().disable_biometrics();
            match res {
                Ok(()) => {
                    bio_enabled.set(false);
                    bio_reenroll_clear.set(None);
                    bio_is_err.set(false);
                    bio_status.set(t(&loc_bio, "lock.bio_disabled").replace("{name}", &name));
                }
                Err(e) => {
                    tracing::error!(error = %e, "disabling biometrics failed");
                    bio_is_err.set(true);
                    bio_status.set(lock_error_text(&loc_bio, &e));
                }
            }
            return;
        }

        let prep = store().lock().unwrap().biometric_enable_prep();
        let (backend, mek, old_id) = match prep {
            Ok(parts) => parts,
            Err(e) => {
                bio_is_err.set(true);
                bio_status.set(lock_error_text(&loc_bio, &e));
                return;
            }
        };
        bio_busy.set(true);
        bio_status.set(String::new());
        let id = generate_biometric_id();
        let prompt = biometric_prompt_texts(&loc_bio, kind, true);
        if let Ok(mut st) = auto_lock_bio.0.lock() {
            let _ = st.step(
                AutoLockEvent::BiometricPrompt(true),
                lock_clock_secs(),
                true,
                false,
            );
        }
        let loc_done = loc_bio.clone();
        let sync_done = sync_bio.clone();
        let auto_lock_done = auto_lock_bio.clone();
        spawn(async move {
            let id_wrap = id.clone();
            let backend_wrap = backend.clone();
            let wrapped = tokio::task::spawn_blocking(move || {
                let res = backend_wrap.wrap(&id_wrap, &mek, &prompt);
                (res, mek)
            })
            .await;

            let in_front = back_in_front(page_hidden, app_paused).await;
            let must_lock = auto_lock_done
                .0
                .lock()
                .map(|mut st| {
                    st.step(
                        AutoLockEvent::BiometricPrompt(false),
                        lock_clock_secs(),
                        true,
                        locked(),
                    )
                })
                .unwrap_or(false)
                || !in_front;
            bio_busy.set(false);

            if must_lock {
                backend.delete(&id);
                lock_now_action(
                    store,
                    logs,
                    selected,
                    draft,
                    pending_draft,
                    locked,
                    demo_mode,
                    toast,
                    &sync_done.0,
                );
                return;
            }

            let name_done = biometric_kind_name(&loc_done, kind);
            match wrapped {
                Ok((Ok(sealed), mek)) => {
                    let res = store()
                        .lock()
                        .unwrap()
                        .biometric_enable_commit(id, sealed, &mek, old_id);
                    drop(mek);
                    match res {
                        Ok(()) => {
                            bio_enabled.set(true);
                            bio_reenroll_clear.set(None);
                            bio_is_err.set(false);
                            bio_status.set(
                                t(&loc_done, "lock.bio_enabled").replace("{name}", &name_done),
                            );
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "committing biometrics failed");
                            bio_enabled.set(false);
                            bio_is_err.set(true);
                            bio_status.set(
                                t(&loc_done, "lock.bio_failed").replace("{name}", &name_done),
                            );
                        }
                    }
                }
                Ok((Err(BiometricError::Cancelled), _)) => {
                    bio_enabled.set(false);
                    bio_is_err.set(false);
                    bio_status.set(String::new());
                }
                Ok((Err(_), _)) | Err(_) => {
                    bio_enabled.set(false);
                    bio_is_err.set(true);
                    bio_status
                        .set(t(&loc_done, "lock.bio_failed").replace("{name}", &name_done));
                }
            }
        });
    });

    let pw_msg = pw_status();
    let pw_err = pw_is_err();
    let bio_msg = bio_status();
    let bio_err = bio_is_err();

    rsx! {
        BusyScreen { locale: loc.clone(), busy: busy() }
        div { class: "an", "data-testid": "lock-settings-screen",
            SubScreenHeader {
                title: t(&loc, "set.lock.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }

            // Prototype v3 orb card
            div { class: "card", style: "text-align:center;",
                div { class: "orb orb-sm", aria_hidden: "true",
                    ProtoIconSvg { icon: ProtoIcon::Lock }
                }
                if has_lock {
                    div { class: "h", "{t(&loc, \"set.lock.encrypted_title\")}" }
                    div { class: "mu", style: "margin-top:4px;", "{t(&loc, \"set.lock.no_reset\")}" }
                    button {
                        class: "btn-proto",
                        "data-testid": "lock-now",
                        style: "margin-top:16px;",
                        onclick: move |_| lock_now_cb.call(()),
                        "{t(&loc, \"lock.lock_now\")}"
                    }
                } else {
                    div { class: "h", "{t(&loc, state_title)}" }
                    div { class: "mu", style: "margin-top:4px;", "{t(&loc, state_hint)}" }
                    button {
                        class: "btn-proto",
                        "data-testid": "lock-setup",
                        style: "margin-top:16px;",
                        onclick: move |_| lock_setup_cb.call(()),
                        "{t(&loc, \"lock.setup_row\")}"
                    }
                }
            }

            if has_lock {
                if let Some(avail) = bio_availability {
                    match avail {
                        BiometricAvailability::Available(kind) => {
                            let label = t(&loc, "lock.bio_switch")
                                .replace("{name}", &biometric_kind_name(&loc, kind));
                            rsx! {
                                div { class: "card",
                                    button {
                                        class: "row",
                                        role: "switch",
                                        "data-testid": "lock-bio-switch",
                                        aria_checked: bio_enabled(),
                                        disabled: bio_busy(),
                                        onclick: move |_| toggle_biometrics.call(kind),
                                        div {
                                            b { "{label}" }
                                            div { class: "mu sm", "{t(&loc, \"lock.bio_hint\")}" }
                                        }
                                        span { class: "sw", aria_hidden: "true" }
                                    }
                                    if !bio_msg.is_empty() {
                                        p {
                                            class: if bio_err { "err-text" } else { "mu sm" },
                                            role: "status",
                                            "data-testid": "lock-bio-status",
                                            style: "margin:8px 0 0;",
                                            "{bio_msg}"
                                        }
                                    }
                                }
                            }
                        }
                        BiometricAvailability::NotEnrolled(_) => rsx! {
                            div { class: "card",
                                p {
                                    class: "mu",
                                    "data-testid": "lock-bio-not-enrolled",
                                    style: "margin:0;",
                                    "{t(&loc, \"lock.bio_not_enrolled\")}"
                                }
                            }
                        },
                        BiometricAvailability::Unavailable => rsx! {},
                    }
                }

                div { class: "card",
                    button {
                        class: "row",
                        "data-testid": "lock-change-toggle",
                        aria_expanded: show_change(),
                        onclick: move |_| show_change.set(!show_change()),
                        div { b { "{t(&loc, \"lock.change\")}" } }
                        ProtoIconSvg { icon: ProtoIcon::Next }
                    }
                    if show_change() {
                        div { class: "lock-form",
                            TextField {
                                class: "inp",
                                "data-testid": "lock-old-pass",
                                r#type: "password",
                                autocomplete: "off",
                                placeholder: "{t(&loc, \"lock.old\")}",
                                aria_label: "{t(&loc, \"lock.old\")}",
                                text: old_pw,
                                on_type: move |typed| old_pw.set(typed),
                            }
                            TextField {
                                class: "inp",
                                "data-testid": "lock-new-pass",
                                r#type: "password",
                                autocomplete: "off",
                                placeholder: "{t(&loc, \"lock.new\")}",
                                aria_label: "{t(&loc, \"lock.new\")}",
                                text: new_pw,
                                on_type: move |typed| new_pw.set(typed),
                            }
                            StrengthMeter { locale: loc.clone(), strength: strength_of(&new_pw.read()) }
                            TextField {
                                class: "inp",
                                "data-testid": "lock-confirm-pass",
                                r#type: "password",
                                autocomplete: "off",
                                placeholder: "{t(&loc, \"lock.confirm\")}",
                                aria_label: "{t(&loc, \"lock.confirm\")}",
                                text: cf_pw,
                                on_type: move |typed| cf_pw.set(typed),
                            }
                            button {
                                class: "btn-proto",
                                "data-testid": "lock-change-submit",
                                onclick: move |_| change_action.call(()),
                                "{t(&loc, \"lock.change\")}"
                            }
                        }
                    }

                    button {
                        class: "row",
                        "data-testid": "lock-rotate-toggle",
                        aria_expanded: show_rotate(),
                        onclick: move |_| show_rotate.set(!show_rotate()),
                        div { b { "{t(&loc, \"lock.rotate\")}" } }
                        ProtoIconSvg { icon: ProtoIcon::Next }
                    }
                    if show_rotate() {
                        div { class: "lock-form",
                            TextField {
                                class: "inp",
                                "data-testid": "lock-rotate-pass",
                                r#type: "password",
                                autocomplete: "off",
                                placeholder: "{t(&loc, \"lock.old\")}",
                                aria_label: "{t(&loc, \"lock.old\")}",
                                text: rot_pw,
                                on_type: move |typed| rot_pw.set(typed),
                            }
                            button {
                                class: "btn-proto",
                                "data-testid": "lock-rotate-submit",
                                onclick: move |_| rotate_action.call(()),
                                "{t(&loc, \"lock.rotate\")}"
                            }
                        }
                    }

                    if !pw_msg.is_empty() {
                        p {
                            class: if pw_err { "err-text" } else { "mu sm" },
                            role: "status",
                            style: "margin:10px 0 0;",
                            "{pw_msg}"
                        }
                    }
                }
            }
        }
    }
}
