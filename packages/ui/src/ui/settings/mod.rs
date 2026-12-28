//! Prototype v3 Settings screen and its sub-screens:
//! - [`devices::DevicesScreen`] (real Batch 5 P2P pairing & sync)
//! - [`reminders::RemindersScreen`] (notification switches, lead days & preview)
//! - [`lock_settings::LockSettingsScreen`] (passphrase lock, change & key renew)
//! - [`data::DataScreen`] (Export, Import with preview, Demo & Delete-all sheet)
//! - [`crate::ui::contacts::ContactsScreen`] (practice, midwife or clinic)
//! - [`licenses::LicensesScreen`] (license of Süvea, its fonts and libraries)

pub mod data;
pub mod devices;
pub mod licenses;
pub mod lock_settings;
pub mod reminders;
pub mod text_size;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dioxus::prelude::*;

use menstrual_core::purpose::Aim;

use crate::i18n::{t, t_plural_count, t_plural_small, LocaleInfo, PLANNED_LOCALES, SUPPORTED_LOCALES};
use crate::store::Store;
use crate::theme::{Appearance, Theme};
use crate::ui::art::{Art, Illustration};
use crate::ui::contacts::{contacts_summary, use_contacts};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::purpose::purpose_name;
use text_size::TextSizeCard;

/// Active Settings route (`None` = main tabs visible).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsRoute {
    Home,
    Purpose,
    Devices,
    Reminders,
    Lock,
    Data,
    Contacts,
    Licenses,
}

/// Shared sub-screen header with an optional prototype `<` back button (`data-testid="back"`).
#[component]
pub fn SubScreenHeader(
    title: String,
    #[props(default = String::new())] subtitle: String,
    back_label: String,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    rsx! {
        header { class: "top",
            if show_back {
                button {
                    class: "rb",
                    "data-testid": "back",
                    aria_label: "{back_label}",
                    title: "{back_label}",
                    onclick: move |_| on_back.call(()),
                    ProtoIconSvg { icon: ProtoIcon::Back }
                }
            }
            div { class: "top-text",
                h1 { class: "hi", style: "margin:0;", "{title}" }
                if !subtitle.is_empty() {
                    div { class: "mu", "{subtitle}" }
                }
            }
        }
    }
}

/// Longest time between the two taps of a double tap.
const DOUBLE_TAP: Duration = Duration::from_millis(500);

/// Persist theme + locale + reminder choices next to the data files.
pub(crate) fn save_prefs(
    locale: &Signal<String>,
    appearance: &Signal<Appearance>,
    rem_period: bool,
    rem_fertile: bool,
    rem_lead_days: u32,
    rem_details: bool,
    store: &Signal<Arc<Mutex<Store>>>,
    mut msg: Signal<String>,
) {
    let arc = store();
    let dir = match arc.lock() {
        Ok(g) => g.data_dir().to_path_buf(),
        Err(_) => {
            msg.set(t(&locale(), "save.settings_failed"));
            return;
        }
    };
    let app = appearance();
    let existing = crate::prefs::Prefs::load(&dir);
    let prefs = crate::prefs::Prefs {
        theme: app.selected.id().to_string(),
        locale: locale(),
        rem_period,
        rem_fertile,
        rem_lead_days,
        rem_details,
        rem_asked: existing.rem_asked,
        use_system_dark: app.use_system_dark,
        sync_enabled: existing.sync_enabled,
        text_size: existing.text_size,
    };
    match prefs.save(&dir) {
        Ok(()) => {
            msg.set(String::new());
            if let Ok(guard) = arc.lock() {
                crate::notify::reschedule(&guard);
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not save UI prefs");
            msg.set(t(&locale(), "save.settings_failed"));
        }
    }
}

/// Read current reminder prefs from disk.
pub(crate) fn rem_prefs(store: &Signal<Arc<Mutex<Store>>>) -> (bool, bool, u32, bool) {
    let p = crate::prefs::Prefs::load(
        &store()
            .lock()
            .map(|g| g.data_dir().to_path_buf())
            .unwrap_or_default(),
    );
    (p.rem_period, p.rem_fertile, p.rem_lead_days, p.rem_details)
}

/// Languages shown at once; the others wait behind the "More" field.
const FIRST_LANGUAGES: usize = 7;

/// One language by its own name, with its decorative flower picture.
#[component]
pub fn LanguageButton(info: LocaleInfo, active: bool, testid: String, on_pick: Callback<String>) -> Element {
    let code = info.code;
    rsx! {
        button {
            class: if active { "btn-proto lang-btn" } else { "btn-proto g lang-btn" },
            "data-testid": "{testid}",
            aria_pressed: active,
            onclick: move |_| on_pick.call(code.to_string()),
            Illustration { art: Art::for_locale(code), class: "lang-pic" }
            span { lang: "{code}", "{info.native_name}" }
        }
    }
}

/// "More" among the languages: unfolds the others.
#[component]
pub fn LanguageMore(locale: String, testid: &'static str, open: Signal<bool>) -> Element {
    let mut open = open;
    rsx! {
        button {
            class: "btn-proto g lang-btn lang-more",
            "data-testid": testid,
            aria_expanded: open(),
            onclick: move |_| open.toggle(),
            Illustration { art: Art::LangMore, class: "lang-pic" }
            span { {t(&locale, "menu.language_more")} }
            ProtoIconSvg { icon: ProtoIcon::Next }
        }
    }
}

/// Shared language picker: seven languages and, as the eighth field, "More"
/// with all others. Those without texts yet are listed but cannot be chosen.
#[component]
pub fn LanguageGrid(
    current: String,
    group_label: String,
    on_pick: Callback<String>,
) -> Element {
    let (first, others) = SUPPORTED_LOCALES.split_at(FIRST_LANGUAGES.min(SUPPORTED_LOCALES.len()));
    // Starts open if the language in use is one of the others.
    let start_open = others.iter().any(|info| info.code == current);
    let open = use_signal(|| start_open);
    rsx! {
        div { class: "lang-grid", role: "group", aria_label: "{group_label}",
            for info in first {
                LanguageButton { key: "{info.code}", info: *info, active: current == info.code, testid: "lang-{info.code}", on_pick: on_pick }
            }
            LanguageMore { locale: current.clone(), testid: "lang-more", open: open }
            if open() {
                for info in others {
                    LanguageButton { key: "{info.code}", info: *info, active: current == info.code, testid: "lang-{info.code}", on_pick: on_pick }
                }
            }
        }
        if open() {
            div { class: "lang-planned", "data-testid": "lang-planned",
                div { class: "mu sm", {t(&current, "menu.language_planned")} }
                ul { class: "lang-grid",
                    for (code, name) in PLANNED_LOCALES {
                        li { key: "{code}", class: "lang-btn",
                            Illustration { art: Art::for_locale(code), class: "lang-pic" }
                            span { lang: "{code}", "{name}" }
                        }
                    }
                }
            }
        }
    }
}

/// Prototype v3 Settings main screen: privacy badge, Style swatches + dark
/// mode switch, Language switcher, and 2×2 tile grid to sub-screens.
#[component]
pub fn SettingsHomeScreen(
    locale: Signal<String>,
    theme: Signal<Theme>,
    appearance: Signal<Appearance>,
    store: Signal<Arc<Mutex<Store>>>,
    peers_version: Signal<u64, SyncStorage>,
    sync_enabled: Signal<bool>,
    aim: Aim,
    #[props(default = true)] show_back: bool,
    #[props(default = None)] active_pane: Option<SettingsRoute>,
    on_back: Callback<()>,
    on_open: Callback<SettingsRoute>,
) -> Element {
    let mut locale = locale;
    let mut theme = theme;
    let mut appearance = appearance;
    let prefs_msg = use_signal(String::new);
    // Counted here because phones do not report double clicks reliably.
    let mut last_tap = use_signal(|| None::<(Theme, Instant)>);
    let contacts = use_contacts();

    let loc = locale();
    let _pv = peers_version();
    let app_now = appearance();
    let midnight_selected = app_now.midnight_selected();
    let use_system_dark = app_now.use_system_dark;
    let prefs_err = prefs_msg();

    let (has_lock, device_count) = {
        let arc = store();
        let res = match arc.lock() {
            Ok(g) => {
                let hl = g.has_lock();
                let count = g
                    .paired_device_infos()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.confirmed)
                    .count();
                (hl, count)
            }
            Err(_) => (false, 0),
        };
        res
    };

    let (rp, rf, rl, _rd) = rem_prefs(&store);
    let rf = rf && aim.shows_fertile() && !aim.paused();
    let rp = rp && !aim.paused();
    let rem_summary = if rp || rf {
        let (one, few, many) = if rp && rf {
            ("set.tile.rem_both_one", "set.tile.rem_both_few", "set.tile.rem_both")
        } else if rp {
            ("set.tile.rem_period_one", "set.tile.rem_period_few", "set.tile.rem_period")
        } else {
            ("set.tile.rem_fertile_one", "set.tile.rem_fertile_few", "set.tile.rem_fertile")
        };
        t_plural_small(&loc, one, few, many, rl as u64)
    } else {
        t(&loc, "set.tile.off")
    };

    let dev_summary = if !sync_enabled() {
        t(&loc, "sync.status.off")
    } else if device_count == 0 {
        t(&loc, "set.tile.devices_none")
    } else {
        t_plural_count(
            &loc,
            "set.tile.devices_one",
            "set.tile.devices_one_n",
            "set.tile.devices_few",
            "set.tile.devices_many",
            device_count as u64,
        )
    };

    let lock_summary = if has_lock {
        t(&loc, "set.tile.on")
    } else {
        t(&loc, "set.tile.off")
    };

    let style_tiles: [(Theme, &'static str); 3] = [
        (Theme::Aurora, "style-aurora"),
        (Theme::Bloom, "style-bloom"),
        (Theme::Midnight, "style-midnight"),
    ];

    rsx! {
        div { class: "an", "data-testid": "settings-screen",
            SubScreenHeader {
                title: t(&loc, "menu.settings"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }

            if !prefs_err.is_empty() {
                p { class: "err-text", role: "alert", "{prefs_err}" }
            }

            // Privacy statement card
            div { class: "card set-privacy-card",
                span { class: "ico ico-lg", style: "--c:var(--ac);",
                    ProtoIconSvg { icon: ProtoIcon::Lock }
                }
                div {
                    div { class: "h", "{t(&loc, \"set.privacy.title\")}" }
                    div { class: "mu", "{t(&loc, \"set.privacy.body\")}" }
                }
            }

            // What the app is used for: changes more than any other choice here.
            div { class: "tile set-purpose",
                button {
                    class: "tile-wide",
                    "data-testid": "set-purpose",
                    aria_current: (active_pane == Some(SettingsRoute::Purpose)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Purpose),
                    span { class: "ico ico-lg", style: "--c:var(--ac);",
                        ProtoIconSvg { icon: ProtoIcon::Sprout }
                    }
                    span { class: "row-body",
                        span { class: "mu sm", "{t(&loc, \"purpose.title\")}" }
                        b { class: "set-purpose-now", "{purpose_name(&loc, aim.purpose)}" }
                        span { class: "mu sm", "{t(&loc, \"purpose.card_sub\")}" }
                    }
                    ProtoIconSvg { icon: ProtoIcon::Next }
                }
            }

            // Style picker (Aurora / Bloom / Midnight) + dark mode switch
            div { class: "card",
                div { class: "h", "{t(&loc, \"menu.theme\")}" }
                div { class: "sty", role: "group", aria_label: "{t(&loc, \"menu.theme\")}",
                    for (th, tid) in style_tiles {
                        {
                            let active = app_now.selected == th;
                            let grad = th.tile_gradient();
                            let name = t(&loc, &format!("theme.{}", th.id()));
                            rsx! {
                                button {
                                    key: "{tid}",
                                    "data-testid": "{tid}",
                                    aria_pressed: active,
                                    style: "background:linear-gradient(140deg,{grad});color:#ffffff;",
                                    onclick: move |_| {
                                        let now = Instant::now();
                                        let twice = last_tap()
                                            .is_some_and(|(t, at)| t == th && now - at <= DOUBLE_TAP);
                                        last_tap.set(Some((th, now)));
                                        let mut app = appearance();
                                        app.select(th, twice);
                                        appearance.set(app);
                                        theme.set(app.effective());
                                        let (p, f, l, d) = rem_prefs(&store);
                                        save_prefs(&locale, &appearance, p, f, l, d, &store, prefs_msg);
                                    },
                                    "{name}"
                                }
                            }
                        }
                    }
                }
                if use_system_dark && !midnight_selected {
                    p { class: "mu sm sty-hint", "{t(&loc, \"appearance.double_tap\")}" }
                }
                button {
                    class: "row set-dark-row",
                    role: "switch",
                    "data-testid": "system-dark",
                    aria_checked: use_system_dark,
                    disabled: midnight_selected,
                    onclick: move |_| {
                        if midnight_selected {
                            return;
                        }
                        let mut app = appearance();
                        if app.midnight_selected() {
                            return;
                        }
                        app.use_system_dark = !app.use_system_dark;
                        appearance.set(app);
                        theme.set(app.effective());
                        let (p, f, l, d) = rem_prefs(&store);
                        save_prefs(&locale, &appearance, p, f, l, d, &store, prefs_msg);
                    },
                    div {
                        b { "{t(&loc, \"appearance.use_midnight_dark\")}" }
                    }
                    span { class: "sw", aria_hidden: "true" }
                }
            }

            TextSizeCard { locale: loc.clone(), store: store }

            // Language picker (all supported languages with native names + flower art)
            div { class: "card",
                div { class: "h", "{t(&loc, \"menu.language\")}" }
                LanguageGrid {
                    current: loc.clone(),
                    group_label: t(&loc, "menu.language"),
                    on_pick: move |code: String| {
                        locale.set(code);
                        let (p, f, l, d) = rem_prefs(&store);
                        save_prefs(&locale, &appearance, p, f, l, d, &store, prefs_msg);
                    },
                }
            }

            // 2×2 tile grid to sub-screens
            div { class: "tile",
                button {
                    "data-testid": "set-devices",
                    aria_current: (active_pane == Some(SettingsRoute::Devices)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Devices),
                    span { class: "ico", style: "--c:var(--o-text);",
                        ProtoIconSvg { icon: ProtoIcon::Dev }
                    }
                    span {
                        b { "{t(&loc, \"sync.title\")}" }
                        span { class: "mu sm", "{dev_summary}" }
                    }
                }
                button {
                    "data-testid": "set-reminders",
                    aria_current: (active_pane == Some(SettingsRoute::Reminders)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Reminders),
                    span { class: "ico", style: "--c:var(--f-text);",
                        ProtoIconSvg { icon: ProtoIcon::Bell }
                    }
                    span {
                        b { "{t(&loc, \"rem.title\")}" }
                        span { class: "mu sm", "{rem_summary}" }
                    }
                }
                button {
                    "data-testid": "set-lock",
                    aria_current: (active_pane == Some(SettingsRoute::Lock)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Lock),
                    span { class: "ico", style: "--c:var(--l-text);",
                        ProtoIconSvg { icon: ProtoIcon::Lock }
                    }
                    span {
                        b { "{t(&loc, \"set.lock.title\")}" }
                        span { class: "mu sm", "{lock_summary}" }
                    }
                }
                button {
                    "data-testid": "set-data",
                    aria_current: (active_pane == Some(SettingsRoute::Data)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Data),
                    span { class: "ico", style: "--c:var(--p-text);",
                        ProtoIconSvg { icon: ProtoIcon::Data }
                    }
                    span {
                        b { "{t(&loc, \"set.data.title\")}" }
                        span { class: "mu sm", "{t(&loc, \"set.data.sub\")}" }
                    }
                }
            }

            div { class: "tile set-licenses",
                button {
                    class: "tile-wide",
                    "data-testid": "set-contacts",
                    aria_current: (active_pane == Some(SettingsRoute::Contacts)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Contacts),
                    span { class: "ico", style: "--c:var(--f-text);",
                        ProtoIconSvg { icon: ProtoIcon::Contacts }
                    }
                    span { class: "row-body",
                        b { "{t(&loc, \"contact.title\")}" }
                        span { class: "mu sm", "{contacts_summary(&loc, &contacts.read())}" }
                    }
                    ProtoIconSvg { icon: ProtoIcon::Next }
                }
                button {
                    class: "tile-wide",
                    "data-testid": "set-licenses",
                    aria_current: (active_pane == Some(SettingsRoute::Licenses)).then_some("page"),
                    onclick: move |_| on_open.call(SettingsRoute::Licenses),
                    span { class: "ico", style: "--c:var(--l-text);",
                        ProtoIconSvg { icon: ProtoIcon::Licenses }
                    }
                    span { class: "row-body",
                        b { "{t(&loc, \"set.licenses.title\")}" }
                        span { class: "mu sm", "{t(&loc, \"set.licenses.sub\")}" }
                    }
                    ProtoIconSvg { icon: ProtoIcon::Next }
                }
            }
        }
    }
}
