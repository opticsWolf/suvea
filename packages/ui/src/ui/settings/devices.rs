//! Prototype v3 Devices sub-screen backed by the real Batch 5 P2P pairing &
//! sync engine (`menstrual-sync`).
//!
//! "Show code" and "Enter code" open in a slide-up pairing sheet so both the
//! QR code and the 12-character one-time code + countdown stay visible without
//! scrolling on 390×844 phones and compact desktop windows.

use std::sync::{Arc, Mutex};

use dioxus::html::Key;
use dioxus::prelude::*;
use zeroize::Zeroizing;

use menstrual_core::local_today;

use crate::app::sync_status_text;
use crate::i18n::{format_timestamp, t};
use crate::lock::zeroize_string_signal;
use crate::qr::render_qr_svg_with;
use crate::store::Store;
use crate::sync::{PairingUiState, SyncStatus};
use crate::theme::Theme;
use crate::ui::actions::SyncHandleWrapper;
use crate::ui::icons::{LeafMark, ProtoIcon, ProtoIconSvg};
use crate::ui::settings::SubScreenHeader;
use crate::ui::text_field::TextField;

/// Which pairing sheet is open in Devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairSheet {
    None,
    Host,
    Guest,
}

/// Persist the sync on/off switch, returning `Err(())` if saving fails.
fn save_sync_enabled_in_dir(dir: &std::path::Path, enabled: bool) -> Result<(), ()> {
    let mut prefs = crate::prefs::Prefs::load(dir);
    prefs.sync_enabled = enabled;
    prefs.save(dir).map_err(|_| ())
}

/// Apply a sync-switch toggle: persist first, and on failure keep the
/// previous state and report the failure to the UI.
pub(crate) fn apply_sync_toggle(dir: &std::path::Path, current: bool) -> Result<bool, &'static str> {
    let next = !current;
    save_sync_enabled_in_dir(dir, next)
        .map(|()| next)
        .map_err(|()| "save.settings_failed")
}

/// Remove a paired device synchronously from the store so a save failure is
/// immediately reported to the UI (and the device remains listed).
pub(crate) fn apply_remove_device(
    store: &Arc<Mutex<Store>>,
    id: menstrual_sync::EndpointId,
) -> Result<(), &'static str> {
    let mut guard = store.lock().map_err(|_| "sync.remove.failed")?;
    guard
        .remove_pairing(id)
        .map_err(|_| "sync.remove.failed")
}

/// Put a device name into a sentence. The two invisible marks keep a name in a
/// right-to-left script from reordering the words around it.
pub(crate) fn with_device_name(sentence: &str, name: &str) -> String {
    sentence.replace("{name}", &format!("\u{2068}{name}\u{2069}"))
}

/// Devices screen component.
#[component]
pub fn DevicesScreen(
    locale: Signal<String>,
    theme: Signal<Theme>,
    store: Signal<Arc<Mutex<Store>>>,
    sync: SyncHandleWrapper,
    status: Signal<SyncStatus, SyncStorage>,
    pairing_state: Signal<PairingUiState, SyncStorage>,
    peers_version: Signal<u64, SyncStorage>,
    sync_enabled: Signal<bool>,
    demo_mode: Signal<bool>,
    pair_sheet: Signal<PairSheet>,
    /// Opened from First Start: closing the pairing sheet leaves this screen too.
    in_setup: bool,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    let mut pair_sheet = pair_sheet;
    let loc = locale();
    let demo_now = demo_mode();
    let _pv = peers_version();
    let status_now = status();
    let pair_now = pairing_state();
    let sync_on = sync_enabled();
    let is_syncing = matches!(status_now, SyncStatus::Syncing { .. });

    let (device_name, paired_devices) = {
        let arc = store();
        let res = match arc.lock() {
            Ok(g) => {
                let name = g.device_name().unwrap_or_default();
                let infos = g
                    .paired_device_infos()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.confirmed)
                    .collect::<Vec<_>>();
                (name, infos)
            }
            Err(_) => (String::new(), Vec::new()),
        };
        res
    };

    let initial_name = device_name.clone();
    let mut name_input = use_signal(|| initial_name);
    let mut name_msg = use_signal(String::new);
    let mut name_err = use_signal(bool::default);
    let mut code_input = use_signal(String::new);
    let mut scanning = use_signal(bool::default);
    let mut scan_error = use_signal(String::new);
    let mut action_error = use_signal(String::new);
    let confirm_remove = use_signal(|| None::<String>);

    // Cancel pairing & zeroize code input whenever Devices unmounts.
    let sync_drop = sync.clone();
    let mut code_input_drop = code_input;
    let mut sheet_drop = pair_sheet;
    use_drop(move || {
        sync_drop.cancel_pairing();
        crate::qr_scan::stop_scan();
        zeroize_string_signal(&mut code_input_drop);
        sheet_drop.set(PairSheet::None);
    });

    // Trap focus inside the pairing sheet when opened.
    use_effect(move || {
        if pair_sheet() != PairSheet::None {
            crate::focus::open_dialog("[data-testid=\"pair-sheet\"]");
        } else {
            crate::focus::close_dialog();
        }
    });

    let sync_back = sync.clone();
    let on_back_cb = Callback::new(move |_| {
        sync_back.cancel_pairing();
        crate::qr_scan::stop_scan();
        pair_sheet.set(PairSheet::None);
        on_back.call(());
    });

    let cancel_pairing_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            handle.cancel_pairing();
            crate::qr_scan::stop_scan();
            pair_sheet.set(PairSheet::None);
            zeroize_string_signal(&mut code_input);
            scan_error.set(String::new());
            scanning.set(false);
            if in_setup {
                on_back.call(());
            }
        })
    };
    let show_code_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            zeroize_string_signal(&mut code_input);
            scan_error.set(String::new());
            scanning.set(false);
            pair_sheet.set(PairSheet::Host);
            handle.start_show_code();
        })
    };
    let new_code_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            pair_sheet.set(PairSheet::Host);
            handle.start_show_code();
        })
    };
    let enter_code_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            handle.cancel_pairing();
            crate::qr_scan::stop_scan();
            pair_sheet.set(PairSheet::Guest);
            zeroize_string_signal(&mut code_input);
            scan_error.set(String::new());
            scanning.set(false);
        })
    };
    let submit_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            let raw = Zeroizing::new(code_input());
            if menstrual_sync::code_input_complete(&raw) {
                handle.submit_code(&raw);
                zeroize_string_signal(&mut code_input);
            }
        })
    };
    let scan_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            if scanning() {
                crate::qr_scan::stop_scan();
                scanning.set(false);
                return;
            }
            scan_error.set(String::new());
            scanning.set(true);
            let mut scanning_async = scanning;
            let mut scan_error_async = scan_error;
            let mut code_input_async = code_input;
            let handle_async = handle.clone();
            #[cfg(target_os = "ios")]
            spawn(async move {
                use crate::qr_scan_ios::ScanEnd;
                let end = crate::qr_scan_ios::scan(&t(&locale.peek(), "sync.pair.scan_stop")).await;
                scanning_async.set(false);
                match end {
                    ScanEnd::Found(payload) if menstrual_sync::parse_qr_payload(&payload).is_ok() => {
                        code_input_async.set(menstrual_sync::format_code_input(&payload));
                        handle_async.submit_code(&payload);
                    }
                    ScanEnd::Found(_) => scan_error_async.set("bad_qr".to_string()),
                    ScanEnd::Stopped => {}
                    ScanEnd::Denied => scan_error_async.set("camera_denied".to_string()),
                    ScanEnd::Unavailable => scan_error_async.set("camera_unavailable".to_string()),
                }
            });
            #[cfg(not(target_os = "ios"))]
            spawn(async move {
                let mut eval = dioxus::document::eval(crate::qr_scan::SCAN_JS);
                loop {
                    match eval.recv::<crate::qr_scan::ScanMsg>().await {
                        Ok(crate::qr_scan::ScanMsg::Ready) => {}
                        Ok(crate::qr_scan::ScanMsg::Frame { w, h, data }) => {
                            match crate::qr_scan::decode_frame(w, h, &data) {
                                Ok(Some(payload)) => {
                                    crate::qr_scan::stop_scan();
                                    scanning_async.set(false);
                                    if menstrual_sync::parse_qr_payload(&payload).is_ok() {
                                        code_input_async
                                            .set(menstrual_sync::format_code_input(&payload));
                                        handle_async.submit_code(&payload);
                                    } else {
                                        scan_error_async.set("bad_qr".to_string());
                                    }
                                    break;
                                }
                                Ok(None) | Err(_) => {}
                            }
                        }
                        Ok(crate::qr_scan::ScanMsg::Error { key }) => {
                            scanning_async.set(false);
                            let mapped = if key == "denied" {
                                "camera_denied"
                            } else {
                                "camera_unavailable"
                            };
                            scan_error_async.set(mapped.to_string());
                            break;
                        }
                        Ok(crate::qr_scan::ScanMsg::Stopped) | Err(_) => {
                            scanning_async.set(false);
                            break;
                        }
                    }
                }
            });
        })
    };
    let save_name_cb = {
        let store_save = store;
        let mut pv = peers_version;
        let locale_name = loc.clone();
        Callback::new(move |_| {
            let raw = name_input();
            let res = match store_save().lock() {
                Ok(mut g) => g.set_device_name(&raw),
                Err(_) => Err(crate::store::StoreError::Locked),
            };
            match res {
                Ok(saved) => {
                    name_input.set(saved);
                    name_msg.set(t(&locale_name, "sync.device_name.saved"));
                    name_err.set(false);
                    let mut w = pv.write();
                    *w = w.wrapping_add(1);
                }
                Err(_) => {
                    tracing::warn!(error_key = "device_name", "device name save failed");
                    name_msg.set(t(&locale_name, "save.settings_failed"));
                    name_err.set(true);
                }
            }
        })
    };
    let toggle_sync_cb = {
        let mut se = sync_enabled;
        let handle = sync.clone();
        let store_toggle = store;
        let loc_toggle = loc.clone();
        Callback::new(move |_| {
            let current = se();
            let dir = store_toggle()
                .lock()
                .ok()
                .map(|g| g.data_dir().to_path_buf());
            let result = match dir {
                Some(d) => apply_sync_toggle(&d, current),
                None => Err("save.settings_failed"),
            };
            match result {
                Ok(next) => {
                    se.set(next);
                    handle.set_sync_enabled(next);
                    action_error.set(String::new());
                }
                Err(key) => {
                    tracing::warn!(error_key = "prefs", "could not save sync preference");
                    se.set(current);
                    action_error.set(t(&loc_toggle, key));
                }
            }
        })
    };
    let sync_now_cb = {
        let handle = sync.clone();
        Callback::new(move |_| {
            handle.sync_now();
        })
    };

    let mut host_code = Zeroizing::new(String::new());
    let mut countdown = String::new();
    let mut success_name = String::new();
    let mut pair_error = String::new();
    let mut is_preparing = false;
    let mut is_show_code = false;
    let mut is_connecting = false;
    let mut is_success = false;
    let mut is_expired = false;
    match &pair_now {
        PairingUiState::PreparingCode => is_preparing = true,
        PairingUiState::ShowCode {
            code,
            remaining_secs,
            ..
        } => {
            is_show_code = true;
            host_code = code.clone();
            countdown = format!("{:02}:{:02}", remaining_secs / 60, remaining_secs % 60);
        }
        PairingUiState::Connecting => is_connecting = true,
        PairingUiState::Success { name } => {
            is_success = true;
            success_name = name.clone();
        }
        PairingUiState::Expired => is_expired = true,
        PairingUiState::Failed { key } => {
            pair_error = t(&loc, &format!("sync.pair.error.{key}"));
        }
        PairingUiState::Idle => {}
    }

    let success_text = with_device_name(&t(&loc, "sync.pair.success"), &success_name);
    let expires_text = t(&loc, "sync.pair.expires_in").replace("{time}", &countdown);
    let (qr_module, qr_field) = theme().qr_colors();
    let qr_svg = if is_show_code {
        let payload = Zeroizing::new(menstrual_sync::qr_payload(&host_code));
        render_qr_svg_with(&payload, &qr_module, &qr_field)
    } else {
        String::new()
    };

    let status_text = sync_status_text(&loc, &status_now);
    let hero_heading = if is_syncing {
        status_text.clone()
    } else if !sync_on {
        t(&loc, "sync.status.off")
    } else {
        t(&loc, "set.dev.sync_on")
    };
    let hero_sub = if is_syncing {
        t(&loc, "set.dev.encrypted_between")
    } else if !status_text.is_empty() && sync_on {
        status_text
    } else {
        // How sync works is explained once, in the "Connect a device" card.
        String::new()
    };

    let sheet_now = pair_sheet();
    let code_input_val = code_input();
    let code_complete = menstrual_sync::code_input_complete(&code_input_val);
    let scanning_now = scanning();
    let scan_error_key = scan_error();
    let scan_error_text = if scan_error_key.is_empty() {
        String::new()
    } else {
        t(&loc, &format!("sync.pair.error.{scan_error_key}"))
    };
    let scan_available = crate::qr_scan::scan_available();
    let scan_label = if scanning_now {
        t(&loc, "sync.pair.scan_stop")
    } else {
        t(&loc, "sync.pair.scan_qr")
    };
    let name_msg_text = name_msg();
    let name_is_err = name_err();
    let action_error_text = action_error();
    let confirm_key = confirm_remove().unwrap_or_default();
    let paired_empty = paired_devices.is_empty();
    let loc_list = loc.clone();

    rsx! {
        div { class: "an", "data-testid": "devices-screen",
            SubScreenHeader {
                title: t(&loc, "sync.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back_cb,
            }

            // Prototype v3 animated device-link hero card + Sync now
            div { class: "card",
                div { class: if is_syncing { "link go" } else { "link" }, aria_hidden: "true",
                    div { class: "dev", LeafMark {} }
                    div { class: "beam", i {} i {} i {} }
                    div { class: "dev t", LeafMark {} }
                }
                div { style: "text-align:center;",
                    div { class: "h", role: "status", "{hero_heading}" }
                    if !hero_sub.is_empty() {
                        div { class: "mu", style: "margin-top:4px;", "{hero_sub}" }
                    }
                }
                if demo_now {
                    p { class: "mu sm", style: "text-align:center;margin:10px 0 0;",
                        "{t(&loc, \"sync.demo_blocked\")}"
                    }
                }
                button {
                    class: "btn-proto",
                    "data-testid": "sync-now",
                    style: "margin-top:14px;",
                    disabled: demo_now || paired_empty || !sync_on,
                    onclick: move |_| sync_now_cb.call(()),
                    "{t(&loc, \"sync.sync_now\")}"
                }
                button {
                    class: "row",
                    style: "margin-top:8px;",
                    role: "switch",
                    "data-testid": "sync-toggle",
                    aria_checked: sync_on,
                    onclick: move |_| toggle_sync_cb.call(()),
                    div {
                        b { "{t(&loc, \"sync.sync_auto\")}" }
                    }
                    span { class: "sw", aria_hidden: "true" }
                }
                if !action_error_text.is_empty() {
                    p { class: "err-text", role: "alert", "{action_error_text}" }
                }
            }

            // Connect a device: Show code / Enter code (opens compact sheet)
            if !demo_now {
                div { class: "card",
                    div { class: "h", "{t(&loc, \"sync.pair.connect\")}" }
                    p { class: "mu sm", style: "margin:4px 0 12px;", "{t(&loc, \"sync.hint\")}" }
                    div { class: "two",
                        button {
                            class: "btn-proto",
                            "data-testid": "pair-show",
                            onclick: move |_| show_code_cb.call(()),
                            "{t(&loc, \"sync.pair.show_code\")}"
                        }
                        button {
                            class: "btn-proto g",
                            "data-testid": "pair-enter",
                            onclick: move |_| enter_code_cb.call(()),
                            "{t(&loc, \"sync.pair.enter_code\")}"
                        }
                    }
                }
            }

            // Paired devices list
            div { class: "card",
                div { class: "h", "{t(&loc, \"sync.paired\")}" }
                if paired_empty {
                    p { class: "mu", style: "margin:8px 0 0;", "{t(&loc, \"sync.paired.empty\")}" }
                }
                for (i, p) in paired_devices.iter().enumerate() {
                    {
                        let id_key = p.id.to_string();
                        let name = p.name.clone();
                        let loc_item = loc_list.clone();
                        let last_text = match &p.last_sync {
                            Some(ts) => t(&loc_item, "sync.last_synced").replace(
                                "{when}",
                                &format_timestamp(&loc_item, ts, local_today()),
                            ),
                            None => t(&loc_item, "sync.never_synced"),
                        };
                        let confirming = confirm_key == id_key;
                        let confirm_text =
                            with_device_name(&t(&loc_item, "sync.remove.confirm"), &name);
                        let confirming_cb = {
                            let mut cr = confirm_remove;
                            let id_confirm = id_key.clone();
                            Callback::new(move |_| cr.set(Some(id_confirm.clone())))
                        };
                        let cancel_confirm_cb = {
                            let mut cr = confirm_remove;
                            Callback::new(move |_| cr.set(None))
                        };
                        let remove_cb = {
                            let handle = sync.clone();
                            let store_rm = store;
                            let mut cr = confirm_remove;
                            let mut err_sig = action_error;
                            let mut pv = peers_version;
                            let loc_rm = loc_item.clone();
                            let id_remove = id_key.clone();
                            Callback::new(move |_| {
                                if let Ok(id) = id_remove.parse::<menstrual_sync::EndpointId>() {
                                    match apply_remove_device(&store_rm(), id) {
                                        Ok(()) => {
                                            err_sig.set(String::new());
                                            handle.notify_device_removed(id);
                                            let mut w = pv.write();
                                            *w = w.wrapping_add(1);
                                        }
                                        Err(key) => {
                                            tracing::warn!(
                                                error_key = "remove_device",
                                                "could not remove paired device"
                                            );
                                            err_sig.set(t(&loc_rm, key));
                                        }
                                    }
                                }
                                cr.set(None);
                            })
                        };
                        rsx! {
                            div { key: "{i}-{id_key}", class: "dev-peer-row",
                                div { class: "row",
                                    div {
                                        b { dir: "auto", "{name}" }
                                        div { class: "mu sm", "{last_text}" }
                                    }
                                    if !confirming {
                                        button {
                                            class: "btn-proto g sm-btn",
                                            "data-testid": "pair-remove",
                                            disabled: demo_now,
                                            onclick: move |_| confirming_cb.call(()),
                                            "{t(&loc_item, \"sync.remove\")}"
                                        }
                                    }
                                }
                                if confirming {
                                    div { class: "dev-remove-confirm",
                                        p { class: "mu sm", style: "margin:0 0 8px;color:var(--fg);", "{confirm_text}" }
                                        div { class: "two",
                                            button {
                                                class: "btn-proto g sm-btn",
                                                "data-testid": "pair-remove-cancel",
                                                onclick: move |_| cancel_confirm_cb.call(()),
                                                "{t(&loc_item, \"sync.remove.cancel\")}"
                                            }
                                            button {
                                                class: "btn-proto r sm-btn",
                                                "data-testid": "pair-remove-confirm",
                                                onclick: move |_| remove_cb.call(()),
                                                "{t(&loc_item, \"sync.remove\")}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                p { class: "mu sm", style: "margin:10px 0 0;", "{t(&loc, \"sync.relay_note\")}" }
            }

            // This device's name
            div { class: "card",
                label { class: "h", r#for: "suvea-dev-name", "{t(&loc, \"sync.device_name\")}" }
                div { class: "dev-name-row",
                    TextField {
                        id: "suvea-dev-name",
                        class: "inp",
                        "data-testid": "device-name-input",
                        aria_label: "{t(&loc, \"sync.device_name\")}",
                        text: name_input,
                        disabled: demo_now,
                        on_type: move |typed| name_input.set(typed),
                    }
                    button {
                        class: "btn-proto sm-btn",
                        "data-testid": "device-name-save",
                        disabled: demo_now,
                        onclick: move |_| save_name_cb.call(()),
                        "{t(&loc, \"sync.device_name.save\")}"
                    }
                }
                if !name_msg_text.is_empty() {
                    p {
                        class: if name_is_err { "err-text" } else { "mu sm" },
                        style: "margin:8px 0 0;",
                        "{name_msg_text}"
                    }
                }
            }

            // Slide-up Pairing Sheet: QR + 12-character code visible above the
            // fold without scrolling on both 390×844 phones and compact desktop windows.
            if sheet_now != PairSheet::None {
                div {
                    class: "scrim",
                    onclick: move |_| cancel_pairing_cb.call(()),
                }
                div {
                    class: "sheet-wrap",
                    onkeydown: move |ev: KeyboardEvent| {
                        if ev.key() == Key::Escape {
                            ev.stop_propagation();
                            cancel_pairing_cb.call(());
                        }
                    },
                    div {
                        class: "sheet pair-sheet",
                        "data-testid": "pair-sheet",
                        role: "dialog",
                        aria_modal: true,
                        aria_label: "{t(&loc, \"sync.pair.connect\")}",
                        tabindex: "-1",

                        div { class: "grab", aria_hidden: "true" }
                        div { class: "top", style: "margin-bottom:8px;",
                            div { class: "top-text",
                                div { class: "hi", style: "font-size:1.2rem;",
                                    if sheet_now == PairSheet::Host {
                                        "{t(&loc, \"sync.pair.show_code\")}"
                                    } else {
                                        "{t(&loc, \"sync.pair.enter_code\")}"
                                    }
                                }
                            }
                            button {
                                class: "rb",
                                "data-testid": "sheet-close",
                                aria_label: "{t(&loc, \"a11y.close\")}",
                                onclick: move |_| cancel_pairing_cb.call(()),
                                ProtoIconSvg { icon: ProtoIcon::X }
                            }
                        }

                        if is_success {
                            div { style: "text-align:center;padding:8px 0;",
                                p { class: "h", style: "margin:0 0 12px;", "{success_text}" }
                                button {
                                    class: "btn-proto",
                                    "data-testid": "pair-done",
                                    onclick: move |_| cancel_pairing_cb.call(()),
                                    "{t(&loc, \"sync.pair.done\")}"
                                }
                            }
                        } else if sheet_now == PairSheet::Host {
                            if is_preparing {
                                p { class: "mu", style: "text-align:center;margin:16px 0;",
                                    "{t(&loc, \"sync.pair.preparing\")}"
                                }
                            } else if is_show_code {
                                div { class: "pair-host-grid",
                                    div {
                                        class: "qr-box",
                                        "data-testid": "pair-qr",
                                        style: "background:{qr_field};",
                                        div { dangerous_inner_html: qr_svg.as_str() }
                                    }
                                    div { class: "pair-host-meta",
                                        div {
                                            class: "pair-code-display",
                                            "data-testid": "pair-host-code",
                                            "{host_code.as_str()}"
                                        }
                                        p { class: "mu sm", style: "margin:6px 0 0;", "{expires_text}" }
                                        p { class: "mu sm", style: "margin:4px 0 0;", "{t(&loc, \"sync.pair.waiting\")}" }
                                    }
                                }
                                p { class: "mu sm", style: "margin:10px 0 12px;",
                                    "{t(&loc, \"sync.pair.code_hint\")}"
                                }
                            } else if is_expired {
                                p { class: "mu", style: "margin:0 0 12px;", "{t(&loc, \"sync.pair.expired\")}" }
                                button {
                                    class: "btn-proto",
                                    "data-testid": "pair-new-code",
                                    style: "margin-bottom:8px;",
                                    onclick: move |_| new_code_cb.call(()),
                                    "{t(&loc, \"sync.pair.new_code\")}"
                                }
                            } else if !pair_error.is_empty() {
                                p { class: "err-text", role: "alert", "{pair_error}" }
                                button {
                                    class: "btn-proto",
                                    "data-testid": "pair-new-code",
                                    style: "margin:10px 0 8px;",
                                    onclick: move |_| new_code_cb.call(()),
                                    "{t(&loc, \"sync.pair.new_code\")}"
                                }
                            } else if is_connecting {
                                p { class: "mu", style: "text-align:center;margin:16px 0;",
                                    "{t(&loc, \"sync.pair.connecting\")}"
                                }
                            }
                            button {
                                class: "btn-proto g",
                                "data-testid": "pair-cancel",
                                onclick: move |_| cancel_pairing_cb.call(()),
                                "{t(&loc, \"sync.pair.cancel\")}"
                            }
                        } else {
                            // Guest: enter 12-character code (or scan QR on phones)
                            label { class: "mu sm", r#for: "suvea-pair-code", style: "display:block;margin-bottom:6px;",
                                "{t(&loc, \"sync.pair.code_label\")}"
                            }
                            TextField {
                                id: "suvea-pair-code",
                                class: "inp pair-code-input",
                                "data-testid": "pair-code",
                                inputmode: "text",
                                autocomplete: "off",
                                autocapitalize: "characters",
                                "spellcheck": "false",
                                aria_label: "{t(&loc, \"sync.pair.code_label\")}",
                                placeholder: "{t(&loc, \"sync.pair.code_placeholder\")}",
                                text: code_input,
                                disabled: is_connecting || scanning_now,
                                tidy: move |typed: String| menstrual_sync::format_code_input(&typed),
                                on_type: move |code| {
                                    code_input.set(code);
                                },
                            }
                            if !code_complete && !code_input_val.is_empty() {
                                p { class: "mu sm", style: "margin:6px 0 0;",
                                    "{t(&loc, \"sync.pair.code_incomplete\")}"
                                }
                            }
                            if is_connecting {
                                p { class: "mu sm", style: "margin:8px 0 0;",
                                    "{t(&loc, \"sync.pair.connecting\")}"
                                }
                            }
                            if !pair_error.is_empty() {
                                p { class: "err-text", role: "alert", "{pair_error}" }
                            }
                            if !scan_error_text.is_empty() {
                                p { class: "err-text", role: "alert", "{scan_error_text}" }
                            }
                            if scan_available {
                                button {
                                    class: "btn-proto g",
                                    "data-testid": "pair-scan",
                                    style: "margin-top:10px;",
                                    disabled: is_connecting,
                                    onclick: move |_| scan_cb.call(()),
                                    "{scan_label}"
                                }
                                // iOS shows the camera in a view of its own.
                                if scanning_now && !cfg!(target_os = "ios") {
                                    div {
                                        id: crate::qr_scan::PREVIEW_CONTAINER_ID,
                                        class: "qr-scan-box",
                                        div { class: "qr-scan-frame", div {} }
                                    }
                                }
                            } else {
                                p { class: "mu sm", style: "margin:8px 0 0;",
                                    "{t(&loc, \"sync.pair.scan_note\")}"
                                }
                            }
                            div { class: "two", style: "margin-top:14px;",
                                button {
                                    class: "btn-proto g",
                                    "data-testid": "pair-cancel",
                                    onclick: move |_| cancel_pairing_cb.call(()),
                                    "{t(&loc, \"sync.pair.cancel\")}"
                                }
                                button {
                                    class: "btn-proto",
                                    "data-testid": "pair-submit",
                                    disabled: !code_complete || is_connecting || scanning_now,
                                    onclick: move |_| submit_cb.call(()),
                                    "{t(&loc, \"sync.pair.submit\")}"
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

    #[test]
    fn sync_toggle_reverts_and_reports_error_when_prefs_save_fails() {
        let dir = std::env::temp_dir().join(format!(
            "suvea-toggle-fail-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir(dir.join(crate::prefs::PREFS_FILE)).unwrap();

        let err = apply_sync_toggle(&dir, true).unwrap_err();
        assert_eq!(err, "save.settings_failed");

        std::fs::remove_dir(dir.join(crate::prefs::PREFS_FILE)).unwrap();
        assert_eq!(apply_sync_toggle(&dir, true), Ok(false));
        assert!(!crate::prefs::Prefs::load(&dir).sync_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_device_reports_error_and_keeps_device_when_store_fails() {
        let dir = std::env::temp_dir().join(format!(
            "suvea-remove-fail-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Mutex::new(Store::open(&dir).unwrap()));
        let peer_id = menstrual_sync::endpoint_id_from_secret(&[55u8; 32]);
        {
            let mut g = store.lock().unwrap();
            g.add_pending_pairing(menstrual_sync::PairedDeviceRecord {
                id: peer_id,
                name: "Tablet".into(),
                k_pair: [4u8; 32],
                confirmed: false,
            })
            .unwrap();
            g.set_pairing_confirmed(peer_id, true).unwrap();
            g.commit_pairing(peer_id);
        }

        let blocker = dir.join("svea.tmp");
        std::fs::create_dir(&blocker).unwrap();
        let err = apply_remove_device(&store, peer_id).unwrap_err();
        assert_eq!(err, "sync.remove.failed");
        {
            let g = store.lock().unwrap();
            assert_eq!(g.paired_device_infos().unwrap().len(), 1);
        }
        std::fs::remove_dir(&blocker).unwrap();
        assert_eq!(apply_remove_device(&store, peer_id), Ok(()));
        assert!(store.lock().unwrap().paired_device_infos().unwrap().is_empty());
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
