//! The switch for unlocking with fingerprint or face, on phones that have it.
//! Shown in the lock settings, and right after the first passphrase was set.

use std::sync::{Arc, Mutex};

use dioxus::prelude::*;

use menstrual_core::security::{
    generate_biometric_id, BiometricAvailability, BiometricError, BiometricKind,
};

use crate::i18n::t;
use crate::lock::{
    back_in_front, biometric_kind_name, biometric_prompt_texts, lock_clock_secs, lock_error_text,
    AutoLockEvent, AutoLockHandle,
};
use crate::store::Store;

/// Needs a passphrase lock that is open.
#[component]
pub fn BiometricSwitch(
    locale: String,
    store: Signal<Arc<Mutex<Store>>>,
    enabled: Signal<bool>,
    locked: Signal<bool>,
    auto_lock: AutoLockHandle,
    page_hidden: Signal<bool>,
    app_paused: Signal<bool>,
    reenroll: Signal<Option<BiometricKind>>,
    /// The app left the front while the system asked.
    on_lock: Callback<()>,
) -> Element {
    let (mut enabled, mut reenroll) = (enabled, reenroll);
    let mut busy = use_signal(bool::default);
    let mut status = use_signal(String::new);
    let mut failed = use_signal(bool::default);

    let loc_bio = locale.clone();
    let toggle = Callback::new(move |kind: BiometricKind| {
        if *busy.peek() {
            return;
        }
        let name = biometric_kind_name(&loc_bio, kind);
        if enabled() {
            let res = store().lock().unwrap().disable_biometrics();
            match res {
                Ok(()) => {
                    enabled.set(false);
                    reenroll.set(None);
                    failed.set(false);
                    status.set(t(&loc_bio, "lock.bio_disabled").replace("{name}", &name));
                }
                Err(e) => {
                    tracing::error!(error = %e, "disabling biometrics failed");
                    failed.set(true);
                    status.set(lock_error_text(&loc_bio, &e));
                }
            }
            return;
        }

        let prep = store().lock().unwrap().biometric_enable_prep();
        let (backend, mek, old_id) = match prep {
            Ok(parts) => parts,
            Err(e) => {
                failed.set(true);
                status.set(lock_error_text(&loc_bio, &e));
                return;
            }
        };
        busy.set(true);
        status.set(String::new());
        let id = generate_biometric_id();
        let prompt = biometric_prompt_texts(&loc_bio, kind, true);
        if let Ok(mut st) = auto_lock.0.lock() {
            let _ = st.step(
                AutoLockEvent::BiometricPrompt(true),
                lock_clock_secs(),
                true,
                false,
            );
        }
        let loc_done = loc_bio.clone();
        let auto_lock_done = auto_lock.clone();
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
            busy.set(false);

            if must_lock {
                backend.delete(&id);
                on_lock.call(());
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
                            enabled.set(true);
                            reenroll.set(None);
                            failed.set(false);
                            status.set(
                                t(&loc_done, "lock.bio_enabled").replace("{name}", &name_done),
                            );
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "committing biometrics failed");
                            enabled.set(false);
                            failed.set(true);
                            status.set(
                                t(&loc_done, "lock.bio_failed").replace("{name}", &name_done),
                            );
                        }
                    }
                }
                Ok((Err(BiometricError::Cancelled), _)) => {
                    enabled.set(false);
                    failed.set(false);
                    status.set(String::new());
                }
                Ok((Err(_), _)) | Err(_) => {
                    enabled.set(false);
                    failed.set(true);
                    status
                        .set(t(&loc_done, "lock.bio_failed").replace("{name}", &name_done));
                }
            }
        });
    });

    let message = status();
    let availability = store().lock().ok().and_then(|guard| guard.biometric_availability());
    match availability {
        Some(BiometricAvailability::Available(kind)) => {
            let label = t(&locale, "lock.bio_switch")
                .replace("{name}", &biometric_kind_name(&locale, kind));
            rsx! {
                div { class: "card",
                    button {
                        class: "row",
                        role: "switch",
                        "data-testid": "lock-bio-switch",
                        aria_checked: enabled(),
                        disabled: busy(),
                        onclick: move |_| toggle.call(kind),
                        div {
                            b { "{label}" }
                            div { class: "mu sm", "{t(&locale, \"lock.bio_hint\")}" }
                        }
                        span { class: "sw", aria_hidden: "true" }
                    }
                    if !message.is_empty() {
                        p {
                            class: if failed() { "err-text" } else { "mu sm" },
                            role: "status",
                            "data-testid": "lock-bio-status",
                            style: "margin:8px 0 0;",
                            "{message}"
                        }
                    }
                }
            }
        }
        Some(BiometricAvailability::NotEnrolled(_)) => rsx! {
            div { class: "card",
                p {
                    class: "mu",
                    "data-testid": "lock-bio-not-enrolled",
                    style: "margin:0;",
                    "{t(&locale, \"lock.bio_not_enrolled\")}"
                }
            }
        },
        Some(BiometricAvailability::Unavailable) | None => rsx! {},
    }
}
