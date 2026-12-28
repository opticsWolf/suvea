//! Prototype v3 Your Data sub-screen: Export sheet, Import sheet (with live
//! merge preview), a demo for each purpose, logged-days counter, and Delete-all sheet
//! (offering real export first, reporting failures without deleting, warning
//! that other paired devices keep their entries, and requiring explicit
//! confirmation).

use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::html::Key;
use dioxus::prelude::*;

use menstrual_core::export::ExportBundle;
use menstrual_core::model::DayLog;
use menstrual_core::purpose::Purpose;

use crate::ui::art::{Art, Illustration};
use crate::i18n::{day_unit, plural_form, t, PluralForm};
use crate::share::ExportFormat;
use crate::store::Store;
use crate::ui::actions::{
    delete_all_action, enter_demo_action, exit_demo_action, import_action,
    preview_import, DeleteAllError, FileSharerWrapper, ImportError, SyncHandleWrapper,
};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::purpose::PurposeChoice;
use crate::ui::settings::SubScreenHeader;
use crate::ui::shell::ToastState;

/// Active sub-sheet inside Your Data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataSheet {
    None,
    Export,
    Import,
    Demo,
    DeleteAll,
}

/// `Imported 1 day (0 new)` / `2 Tage importiert (1 neu)` with singular/plural
/// agreement for both counts (including Russian's three forms).
fn import_days_and_new(locale: &str, total: usize, fresh: usize) -> (String, String) {
    let days = t(
        locale,
        match plural_form(locale, total as u64) {
            PluralForm::One => "import.days_one",
            PluralForm::Few => "import.days_few",
            PluralForm::Many => "import.days_many",
        },
    );
    let new_txt = match plural_form(locale, fresh as u64) {
        PluralForm::One if fresh == 1 => t(locale, "import.new_one"),
        PluralForm::One => t(locale, "import.new_one_n").replace("{m}", &fresh.to_string()),
        PluralForm::Few => t(locale, "import.new_few").replace("{m}", &fresh.to_string()),
        PluralForm::Many => t(locale, "import.new_many").replace("{m}", &fresh.to_string()),
    };
    (days, new_txt)
}

pub(crate) fn import_done_text(locale: &str, total: usize, fresh: usize) -> String {
    let (days, new_txt) = import_days_and_new(locale, total, fresh);
    t(locale, "import.done")
        .replace("{n}", &total.to_string())
        .replace("{days}", &days)
        .replace("{new}", &new_txt)
}

/// The file chosen for the import; `bundle` is `None` when it is no export.
#[derive(Clone)]
struct ChosenFile {
    name: String,
    bundle: Option<ExportBundle>,
}

/// Preview string before confirming import.
pub(crate) fn import_preview_text(locale: &str, total: usize, fresh: usize) -> String {
    let (days, new_txt) = import_days_and_new(locale, total, fresh);
    t(locale, "import.preview_ready")
        .replace("{n}", &total.to_string())
        .replace("{days}", &days)
        .replace("{new}", &new_txt)
}

/// The file for an export, or a localized error message.
fn export_bytes(
    locale: &str,
    store: &Arc<Mutex<Store>>,
    logs: &[DayLog],
    format: ExportFormat,
) -> Result<Vec<u8>, String> {
    let (demo_now, typical, aim, pauses, contacts) =
        store.lock().map(|g| (g.is_demo(), g.typical(), g.aim(), g.pauses(), g.contacts())).unwrap_or_default();
    if demo_now {
        return Err(t(locale, "demo.blocked"));
    }
    let bundle = ExportBundle::new(logs.to_vec(), typical, aim, pauses, contacts);
    match format {
        ExportFormat::Json => bundle.to_json().map(String::into_bytes),
        ExportFormat::Excel => bundle.to_excel_bytes(),
    }
    .map_err(|_| t(locale, "export.failed"))
}

/// Run a real file export using a [`FileSharer`], returning the saved
/// path string on success or a localized error message on failure.
#[cfg(not(target_os = "ios"))]
fn run_real_export_to(
    locale: &str,
    store: &Arc<Mutex<Store>>,
    logs: &[DayLog],
    format: ExportFormat,
    sharer: &crate::share::FileSharer,
) -> Result<String, String> {
    let bytes = export_bytes(locale, store, logs, format)?;
    match sharer.share_to_file(&bytes, format.mime()) {
        Ok(path) => Ok(t(locale, "export.saved").replace("{path}", &path.display().to_string())),
        Err(e) => Err(crate::share::export_error_text(locale, &e)),
    }
}

/// Export and say how it went. `None` when the user closed the share window of
/// iOS without choosing anything.
async fn run_real_export(
    locale: &str,
    store: Arc<Mutex<Store>>,
    logs: Vec<DayLog>,
    format: ExportFormat,
    sharer: FileSharerWrapper,
) -> Result<Option<String>, String> {
    #[cfg(target_os = "ios")]
    {
        let _ = sharer;
        let bytes = export_bytes(locale, &store, &logs, format)?;
        let filename = crate::share::export_filename_now(format.mime());
        match crate::share_ios::share(&filename, &bytes).await {
            Ok(true) => Ok(Some(t(locale, "export.shared"))),
            Ok(false) => Ok(None),
            Err(e) => Err(crate::share::export_error_text(locale, &e)),
        }
    }
    #[cfg(not(target_os = "ios"))]
    run_real_export_to(locale, &store, &logs, format, &sharer.0).map(Some)
}

/// Your Data sub-screen component.
#[component]
pub fn DataScreen(
    locale: Signal<String>,
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    selected: Signal<Option<NaiveDate>>,
    draft: Signal<Option<DayLog>>,
    demo_mode: Signal<bool>,
    toast: Signal<Option<ToastState>>,
    sharer: FileSharerWrapper,
    export_format: Signal<ExportFormat>,
    peers_version: Signal<u64, SyncStorage>,
    first_start_dismissed: Signal<bool>,
    sync: SyncHandleWrapper,
    data_sheet: Signal<DataSheet>,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
    on_deleted_all: Callback<()>,
    on_report: Callback<()>,
) -> Element {
    let mut data_sheet = data_sheet;
    let mut export_format = export_format;
    let loc = locale();
    let demo_now = demo_mode();
    let logs_now = logs();
    let days_count = logs_now.len();
    let has_lock = store().lock().map(|g| g.has_lock()).unwrap_or(false);

    let mut page_msg = use_signal(String::new);
    let mut page_err = use_signal(bool::default);

    // Export sheet state
    let mut export_status = use_signal(String::new);
    let mut export_err = use_signal(bool::default);
    let mut export_confirm = use_signal(bool::default);

    // Import sheet state
    let mut chosen = use_signal(|| None::<ChosenFile>);
    let mut import_status = use_signal(String::new);
    let mut import_err = use_signal(bool::default);

    // Delete-all sheet state (export-first status)
    let mut del_export_status = use_signal(String::new);
    let mut del_export_err = use_signal(bool::default);
    let mut del_error = use_signal(String::new);

    // Trap focus when any data sheet opens.
    use_effect(move || {
        if data_sheet() != DataSheet::None {
            crate::focus::open_dialog("[data-testid=\"data-sheet\"]");
        } else {
            crate::focus::close_dialog();
        }
    });

    let close_sheet = Callback::new(move |_| {
        data_sheet.set(DataSheet::None);
        export_confirm.set(false);
        del_error.set(String::new());
        chosen.set(None);
    });

    // One demo for each purpose, or back to the own entries with `None`.
    let loc_demo = loc.clone();
    let sync_demo = sync.clone();
    let mut logs_demo = logs;
    let mut sel_demo = selected;
    let mut draft_demo = draft;
    let mut demo_flag = demo_mode;
    let mut toast_demo = toast;
    let demo_cb = Callback::new(move |purpose: Option<Purpose>| {
        let done = match purpose {
            Some(purpose) => enter_demo_action(
                &store,
                &mut logs_demo,
                &mut sel_demo,
                &mut draft_demo,
                &mut demo_flag,
                &mut toast_demo,
                &sync_demo.0,
                purpose,
            )
            .map(|count| format!("{} ({count})", t(&loc_demo, "demo.loaded"))),
            None => exit_demo_action(
                &store,
                &mut logs_demo,
                &mut sel_demo,
                &mut draft_demo,
                &mut demo_flag,
                &mut toast_demo,
                &sync_demo.0,
            )
            .map(|()| String::new()),
        };
        page_err.set(done.is_err());
        page_msg.set(done.unwrap_or_else(|e| {
            tracing::error!(error = %e, "demo failed");
            t(&loc_demo, if purpose.is_some() { "save.demo_failed" } else { "demo.failed" })
        }));
        data_sheet.set(DataSheet::None);
    });
    let pregnant = store().lock().is_ok_and(|g| g.aim().pregnant().is_some());
    let demo_purpose = demo_now
        .then(|| store().lock().map(|g| g.aim().purpose).unwrap_or_default());

    let import_file = chosen();
    let import_preview = import_file.as_ref().map(|file| {
        file.bundle.clone().map(|bundle| preview_import(bundle, &logs_now))
    });
    let import_ready = import_preview.as_ref().is_some_and(|preview| preview.is_some());

    let sheet_now = data_sheet();
    let fmt_now = export_format();
    let days_label = format!("{} {}", days_count, day_unit(&loc, days_count as f64));
    let del_body = if has_lock { "set.del.body_locked" } else { "set.del.body" };
    let del_summary = t(&loc, del_body).replace("{n}", &days_count.to_string());

    let sharer_exp = sharer.clone();
    let loc_exp = loc.clone();
    let run_export_cb = Callback::new(move |_| {
        if demo_mode() {
            export_err.set(true);
            export_status.set(t(&loc_exp, "demo.blocked"));
            return;
        }
        if has_lock && !export_confirm() {
            export_confirm.set(true);
            export_err.set(false);
            export_status.set(t(&loc_exp, "export.confirm"));
            return;
        }
        export_confirm.set(false);
        let (locale, sharer) = (loc_exp.clone(), sharer_exp.clone());
        spawn(async move {
            let done = run_real_export(&locale, store(), logs(), export_format(), sharer).await;
            export_err.set(done.is_err());
            export_status.set(done.map_or_else(|msg| msg, Option::unwrap_or_default));
        });
    });

    let loc_imp = loc.clone();
    let mut logs_imp = logs;
    let mut sel_imp = selected;
    let mut draft_imp = draft;
    let mut toast_imp = toast;
    let run_import_cb = Callback::new(move |_| {
        let Some(bundle) = chosen().and_then(|file| file.bundle) else {
            return;
        };
        match import_action(
            bundle,
            &store,
            &mut logs_imp,
            &mut sel_imp,
            &mut draft_imp,
            &mut toast_imp,
        ) {
            Ok((total, fresh)) => {
                chosen.set(None);
                import_err.set(false);
                import_status.set(import_done_text(&loc_imp, total, fresh));
            }
            Err(ImportError::DemoBlocked) => {
                import_err.set(true);
                import_status.set(t(&loc_imp, "demo.blocked"));
            }
            Err(ImportError::SaveFailed) => {
                import_err.set(true);
                import_status.set(t(&loc_imp, "save.import_failed"));
            }
        }
    });

    let choose_file_cb = Callback::new(move |_| {
        import_status.set(String::new());
        spawn(async move {
            if let Some(picked) = crate::file_pick::pick_export().await {
                chosen.set(Some(ChosenFile {
                    name: picked.name,
                    bundle: picked.bytes.and_then(|bytes| ExportBundle::from_file(&bytes).ok()),
                }));
            }
        });
    });

    let sharer_del = sharer.clone();
    let loc_del_exp = loc.clone();
    let del_export_cb = Callback::new(move |_| {
        // Wait for the real export result. If it fails or is cancelled,
        // report the failure clearly and NEVER delete anything.
        let (locale, sharer) = (loc_del_exp.clone(), sharer_del.clone());
        spawn(async move {
            let done = run_real_export(&locale, store(), logs(), ExportFormat::Json, sharer).await;
            del_export_err.set(done.is_err());
            del_export_status.set(match done {
                Ok(msg) => msg.unwrap_or_default(),
                Err(msg) => t(&locale, "set.del.export_failed").replace("{reason}", &msg),
            });
        });
    });

    let loc_del = loc.clone();
    let sync_del = sync.clone();
    let mut logs_del = logs;
    let mut sel_del = selected;
    let mut draft_del = draft;
    let mut toast_del = toast;
    let mut pv_del = peers_version;
    let mut fs_del = first_start_dismissed;
    let del_confirm_cb = Callback::new(move |_| {
        match delete_all_action(
            &store,
            &mut logs_del,
            &mut sel_del,
            &mut draft_del,
            &mut toast_del,
            &mut pv_del,
            &mut fs_del,
            &sync_del.0,
        ) {
            Ok(()) => {
                del_error.set(String::new());
                data_sheet.set(DataSheet::None);
                on_deleted_all.call(());
            }
            Err(DeleteAllError::DemoBlocked) => {
                del_error.set(t(&loc_del, "demo.blocked"));
            }
            Err(DeleteAllError::Failed) => {
                del_error.set(t(&loc_del, "save.delete_failed"));
            }
        }
    });

    let page_msg_now = page_msg();
    let page_err_now = page_err();

    rsx! {
        div { class: "an", "data-testid": "data-screen",
            SubScreenHeader {
                title: t(&loc, "set.data.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }

            if !page_msg_now.is_empty() {
                p {
                    class: if page_err_now { "err-text" } else { "mu sm" },
                    role: "status",
                    style: "margin:0 0 12px;",
                    "{page_msg_now}"
                }
            }

            // Prototype v3 2×2 tile grid
            div { class: "tile", style: "margin-bottom:14px;",
                button {
                    "data-testid": "export",
                    onclick: move |_| {
                        export_status.set(String::new());
                        export_confirm.set(false);
                        data_sheet.set(DataSheet::Export);
                    },
                    Illustration { art: Art::TileExport, class: "tile-art" }
                    span {
                        b { "{t(&loc, \"menu.export\")}" }
                        span { class: "mu sm", "{t(&loc, \"set.data.not_encrypted\")}" }
                    }
                }
                button {
                    "data-testid": "import",
                    onclick: move |_| {
                        import_status.set(String::new());
                        data_sheet.set(DataSheet::Import);
                    },
                    Illustration { art: Art::TileImport, class: "tile-art" }
                    span {
                        b { "{t(&loc, \"menu.import\")}" }
                        span { class: "mu sm", "{t(&loc, \"set.data.preview_first\")}" }
                    }
                }
                button {
                    "data-testid": "data-demo",
                    aria_haspopup: "dialog",
                    onclick: move |_| data_sheet.set(DataSheet::Demo),
                    Illustration { art: Art::TileDemo, class: "tile-art" }
                    span {
                        b { "{t(&loc, \"demo.badge\")}" }
                        span { class: "mu sm", "{t(&loc, \"set.data.demo_sub\")}" }
                    }
                }
                div { class: "tile-stat", "data-testid": "data-days-count",
                    Illustration { art: Art::TileDays, class: "tile-art" }
                    span {
                        b { "{days_label}" }
                        span { class: "mu sm", "{t(&loc, \"set.data.logged_so_far\")}" }
                    }
                }
                button {
                    class: "tile-wide",
                    "data-testid": "report-open",
                    aria_haspopup: "dialog",
                    onclick: move |_| on_report.call(()),
                    Illustration { art: Art::TileReport, class: "tile-art" }
                    span {
                        b { "{t(&loc, crate::ui::report::title_key(pregnant))}" }
                        span { class: "mu sm", "{t(&loc, \"report.tile_sub\")}" }
                    }
                }
            }

            button {
                class: "btn-proto r",
                "data-testid": "delete-all",
                disabled: demo_now,
                onclick: move |_| {
                    del_export_status.set(String::new());
                    del_export_err.set(false);
                    del_error.set(String::new());
                    data_sheet.set(DataSheet::DeleteAll);
                },
                "{t(&loc, \"demo.clear\")}"
            }
            if demo_now {
                p { class: "mu sm", style: "margin:8px 4px 0;", "{t(&loc, \"demo.blocked\")}" }
            }

            // Active sub-sheet (Export / Import / Demo / DeleteAll)
            if sheet_now != DataSheet::None {
                div {
                    class: "scrim",
                    onclick: move |_| close_sheet.call(()),
                }
                div {
                    class: "sheet-wrap",
                    onkeydown: move |ev: KeyboardEvent| {
                        if ev.key() == Key::Escape {
                            ev.stop_propagation();
                            close_sheet.call(());
                        }
                    },
                    div {
                        class: "sheet",
                        "data-testid": "data-sheet",
                        role: "dialog",
                        aria_modal: true,
                        tabindex: "-1",

                        div { class: "grab", aria_hidden: "true" }

                        if sheet_now == DataSheet::Demo {
                            div { class: "top", style: "margin-bottom:8px;",
                                div { class: "top-text",
                                    div { class: "hi", style: "font-size:1.2rem;", "{t(&loc, \"demo.load\")}" }
                                }
                                button {
                                    class: "rb",
                                    "data-testid": "sheet-close",
                                    aria_label: "{t(&loc, \"a11y.close\")}",
                                    onclick: move |_| close_sheet.call(()),
                                    ProtoIconSvg { icon: ProtoIcon::X }
                                }
                            }
                            p { class: "mu", style: "margin:0 0 12px;", "{t(&loc, \"set.data.demo_sub\")}" }
                            PurposeChoice {
                                locale: loc.clone(),
                                value: demo_purpose,
                                on_pick: move |purpose| demo_cb.call(Some(purpose)),
                            }
                            if demo_now {
                                button {
                                    class: "btn-proto g",
                                    "data-testid": "demo-leave",
                                    style: "margin-top:12px;",
                                    onclick: move |_| demo_cb.call(None),
                                    "{t(&loc, \"demo.exit\")}"
                                }
                            }
                        } else if sheet_now == DataSheet::Export {
                            div { class: "top", style: "margin-bottom:8px;",
                                div { class: "top-text",
                                    div { class: "hi", style: "font-size:1.2rem;", "{t(&loc, \"menu.export\")}" }
                                }
                                button {
                                    class: "rb",
                                    "data-testid": "sheet-close",
                                    aria_label: "{t(&loc, \"a11y.close\")}",
                                    onclick: move |_| close_sheet.call(()),
                                    ProtoIconSvg { icon: ProtoIcon::X }
                                }
                            }
                            p { class: "mu", style: "margin:0 0 12px;", "{t(&loc, \"export.unencrypted\")}" }
                            div { class: "two", style: "margin-bottom:12px;", role: "group", aria_label: "{t(&loc, \"export.format\")}",
                                button {
                                    class: if fmt_now == ExportFormat::Json { "btn-proto" } else { "btn-proto g" },
                                    "data-testid": "export-json",
                                    aria_pressed: fmt_now == ExportFormat::Json,
                                    onclick: move |_| export_format.set(ExportFormat::Json),
                                    "JSON"
                                }
                                button {
                                    class: if fmt_now == ExportFormat::Excel { "btn-proto" } else { "btn-proto g" },
                                    "data-testid": "export-xlsx",
                                    aria_pressed: fmt_now == ExportFormat::Excel,
                                    onclick: move |_| export_format.set(ExportFormat::Excel),
                                    "XLSX"
                                }
                            }
                            button {
                                class: "btn-proto",
                                "data-testid": "export-run",
                                onclick: move |_| run_export_cb.call(()),
                                "{t(&loc, \"export\")}"
                            }
                            if !export_status().is_empty() {
                                p {
                                    class: if export_err() { "err-text" } else { "mu sm" },
                                    role: "status",
                                    style: "margin:10px 0 0;word-break:break-word;",
                                    "{export_status()}"
                                }
                            }
                        } else if sheet_now == DataSheet::Import {
                            div { class: "top", style: "margin-bottom:8px;",
                                div { class: "top-text",
                                    div { class: "hi", style: "font-size:1.2rem;", "{t(&loc, \"menu.import\")}" }
                                }
                                button {
                                    class: "rb",
                                    "data-testid": "sheet-close",
                                    aria_label: "{t(&loc, \"a11y.close\")}",
                                    onclick: move |_| close_sheet.call(()),
                                    ProtoIconSvg { icon: ProtoIcon::X }
                                }
                            }
                            p { class: "mu", style: "margin:0 0 10px;", "{t(&loc, \"import.hint\")}" }
                            button {
                                class: "btn-proto g",
                                "data-testid": "import-choose",
                                onclick: move |_| choose_file_cb.call(()),
                                "{t(&loc, \"import.choose_file\")}"
                            }
                            if let Some(file) = &import_file {
                                p {
                                    class: "mu sm",
                                    "data-testid": "import-file",
                                    style: "margin:8px 0 0;overflow-wrap:anywhere;",
                                    "{file.name}"
                                }
                            }
                            div { role: "status",
                                match import_preview {
                                    Some(Some(p)) => rsx! {
                                        p {
                                            class: "mu sm",
                                            "data-testid": "import-preview",
                                            style: "margin:4px 0 0;color:var(--fg);",
                                            "{import_preview_text(&loc, p.total, p.fresh)}"
                                        }
                                    },
                                    Some(None) => rsx! {
                                        p {
                                            class: "err-text",
                                            "data-testid": "import-unreadable",
                                            style: "margin:4px 0 0;",
                                            "{t(&loc, \"import.failed\")}"
                                        }
                                    },
                                    None => rsx! {},
                                }
                            }
                            button {
                                class: "btn-proto",
                                "data-testid": "import-apply",
                                style: "margin-top:12px;",
                                disabled: !import_ready || demo_now,
                                onclick: move |_| run_import_cb.call(()),
                                "{t(&loc, \"import.button\")}"
                            }
                            if !import_status().is_empty() {
                                p {
                                    class: if import_err() { "err-text" } else { "mu sm" },
                                    role: "status",
                                    style: "margin:10px 0 0;",
                                    "{import_status()}"
                                }
                            }
                        } else {
                            // Delete-all sheet: offers real export first, warns
                            // paired devices keep their entries, requires explicit confirmation.
                            div { style: "text-align:center;",
                                div { class: "hi", style: "font-size:1.35rem;", "{t(&loc, \"set.del.title\")}" }
                                p { class: "mu", style: "margin:8px 0 6px;", "{del_summary}" }
                                p { class: "mu sm", style: "margin:0 0 14px;", "{t(&loc, \"set.del.paired_note\")}" }

                                button {
                                    class: "btn-proto g",
                                    "data-testid": "delete-export-first",
                                    onclick: move |_| del_export_cb.call(()),
                                    "{t(&loc, \"set.del.export_first\")}"
                                }
                                if !del_export_status().is_empty() {
                                    p {
                                        class: if del_export_err() { "err-text" } else { "mu sm" },
                                        role: "status",
                                        style: "margin:8px 0 0;word-break:break-word;text-align:left;",
                                        "{del_export_status()}"
                                    }
                                }
                                if !del_error().is_empty() {
                                    p { class: "err-text", role: "alert", "{del_error()}" }
                                }
                                div { class: "two", style: "margin-top:12px;",
                                    button {
                                        class: "btn-proto g",
                                        "data-testid": "sheet-close",
                                        onclick: move |_| close_sheet.call(()),
                                        "{t(&loc, \"sync.pair.cancel\")}"
                                    }
                                    button {
                                        class: "btn-proto r",
                                        "data-testid": "delete-confirm",
                                        onclick: move |_| del_confirm_cb.call(()),
                                        "{t(&loc, \"demo.clear\")}"
                                    }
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
    fn import_done_uses_singular_day_and_new_forms() {
        assert_eq!(import_done_text("en", 1, 0), "Imported 1 day (0 new)");
        assert_eq!(import_done_text("en", 1, 1), "Imported 1 day (1 new)");
        assert_eq!(import_done_text("en", 2, 1), "Imported 2 days (1 new)");
        assert_eq!(import_done_text("en", 2, 3), "Imported 2 days (3 new)");
        assert_eq!(import_done_text("de", 1, 0), "1 Tag importiert (0 neu)");
        assert_eq!(import_done_text("de", 1, 1), "1 Tag importiert (1 neu)");
        assert_eq!(import_done_text("de", 2, 1), "2 Tage importiert (1 neu)");
        assert_eq!(import_done_text("de", 2, 3), "2 Tage importiert (3 neu)");
    }

    #[test]
    fn failed_export_before_delete_reports_error_and_leaves_store_untouched() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-del-export-fail-{nanos}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Mutex::new(Store::open(&dir).unwrap()));
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut log = DayLog::new(d, chrono::Utc::now().naive_utc());
        log.notes = "keep me".into();
        store.lock().unwrap().upsert(log.clone()).unwrap();

        // Point FileSharer at a regular file so exporting fails cleanly.
        let blocked = dir.join("not-a-dir");
        std::fs::write(&blocked, b"x").unwrap();
        let sharer = crate::share::FileSharer::new(blocked);

        let err = run_real_export_to("en", &store, &[log], ExportFormat::Json, &sharer)
            .unwrap_err();
        assert!(!err.is_empty());
        // Store must still hold the original entry unchanged.
        let days = store.lock().unwrap().all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "keep me");

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
