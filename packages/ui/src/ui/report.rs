//! The doctor's report in the app: the sheet with the choices, and the pages
//! as they will look, with the ways to pass them on.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::contact::Contact;
use menstrual_core::model::DayLog;
use menstrual_core::purpose::Aim;
use menstrual_core::report::{Report, Span, Topic};

use crate::i18n::{locale_info, t, SUPPORTED_LOCALES};
use crate::report::{font_css, page_svg, page_text, pages, part_key, Page};
use crate::report_pdf::{self, MIN_PASSWORD_CHARS};
use crate::send::{self, Sent};
use crate::store::Store;
use crate::ui::art::{Art, Illustration};
use crate::ui::contacts::use_contacts;
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::settings::{LanguageButton, LanguageMore};
use crate::ui::text_field::TextField;

/// How far the user is with a report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReportStep {
    #[default]
    Closed,
    Choices,
    Preview,
}

impl ReportStep {
    /// Where "back" leads.
    pub fn back(self) -> Self {
        match self {
            ReportStep::Preview => ReportStep::Choices,
            _ => ReportStep::Closed,
        }
    }
}

/// The name of the report: a pregnancy has its own.
pub fn title_key(pregnancy: bool) -> &'static str {
    if pregnancy { "report.title_pregnant" } else { "report.title" }
}

/// The time spans to choose from, the first one chosen: a pregnancy as a whole,
/// else six months.
fn spans(aim: &Aim) -> Vec<Span> {
    let months = [3, 6, 12].map(Span::Months);
    aim.pregnant().map(|_| Span::Pregnancy).into_iter().chain(months).collect()
}

fn first_span(aim: &Aim) -> Span {
    if aim.pregnant().is_some() { Span::Pregnancy } else { Span::Months(6) }
}

fn span_name(locale: &str, span: Span) -> String {
    match span {
        Span::Months(n) => t(locale, "report.span_months").replace("{n}", &n.to_string()),
        Span::Pregnancy => t(locale, "report.span_pregnancy"),
    }
}

fn span_id(span: Span) -> String {
    match span {
        Span::Months(n) => n.to_string(),
        Span::Pregnancy => "pregnancy".into(),
    }
}

/// Whether the password can be used as it is.
fn password_ok(on: bool, password: &str) -> bool {
    !on || password.chars().count() >= MIN_PASSWORD_CHARS
}

/// Mounted while a report is made. What was typed is gone when it closes.
#[component]
pub fn DoctorReport(
    locale: String,
    logs: Vec<DayLog>,
    aim: Aim,
    today: NaiveDate,
    store: Signal<Arc<Mutex<Store>>>,
    step: Signal<ReportStep>,
) -> Element {
    let mut step = step;
    let span = use_signal(|| first_span(&aim));
    let topics = use_signal(|| -> BTreeSet<Topic> {
        Topic::ALL.into_iter().filter(|topic| topic.on_by_default()).collect()
    });
    let language = use_signal(|| locale.clone());
    let name = use_signal(String::new);
    let protect = use_signal(|| false);
    let password = use_signal(String::new);

    let everything = use_memo(use_reactive!(|(logs, aim, today)| {
        Report::new(&logs, &aim, span(), today)
    }));
    let printed = use_memo(move || pages(&everything().only(&topics()), &language(), &name()));

    use_effect(move || match step() {
        ReportStep::Choices => crate::focus::open_dialog("[data-testid=\"report-sheet\"]"),
        ReportStep::Preview => crate::focus::open_dialog("[data-testid=\"report-preview\"]"),
        ReportStep::Closed => {}
    });
    use_drop(crate::focus::close_dialog);

    let onkeydown = move |ev: KeyboardEvent| {
        if ev.key() == Key::Escape {
            ev.stop_propagation();
            step.set(step().back());
        }
    };

    if step() == ReportStep::Preview {
        return rsx! {
            Preview {
                locale: locale.clone(),
                language: language(),
                pages: printed(),
                pregnancy: span() == Span::Pregnancy,
                password: protect().then(|| password()),
                store: store,
                onkeydown: onkeydown,
                on_close: move |_| step.set(step().back()),
            }
        };
    }
    rsx! {
        div { class: "scrim", onclick: move |_| step.set(ReportStep::Closed) }
        div { class: "sheet-wrap", onkeydown: onkeydown,
            div {
                class: "sheet",
                "data-testid": "report-sheet",
                role: "dialog",
                aria_modal: true,
                aria_label: "{t(&locale, title_key(aim.pregnant().is_some()))}",
                tabindex: "-1",
                div { class: "grab", aria_hidden: "true" }
                div { class: "top", style: "margin-bottom:8px;",
                    div { class: "top-text",
                        div { class: "hi", style: "font-size:1.2rem;", "{t(&locale, title_key(aim.pregnant().is_some()))}" }
                    }
                    button {
                        class: "rb",
                        "data-testid": "sheet-close",
                        aria_label: "{t(&locale, \"a11y.close\")}",
                        onclick: move |_| step.set(ReportStep::Closed),
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }
                Choices {
                    locale: locale.clone(),
                    aim,
                    everything,
                    span,
                    topics,
                    language,
                    name,
                    protect,
                    password,
                    on_preview: move |_| step.set(ReportStep::Preview),
                }
            }
        }
    }
}

#[component]
fn Choices(
    locale: String,
    aim: Aim,
    everything: ReadSignal<Report>,
    span: Signal<Span>,
    topics: Signal<BTreeSet<Topic>>,
    language: Signal<String>,
    name: Signal<String>,
    protect: Signal<bool>,
    password: Signal<String>,
    on_preview: Callback<()>,
) -> Element {
    let (mut span, mut topics, mut language) = (span, topics, language);
    let (mut name, mut protect, mut password) = (name, protect, password);
    let found = everything.read();
    let offered: Vec<Topic> = Topic::ALL.into_iter().filter(|topic| found.has(*topic)).collect();
    let empty = found.days_logged == 0;
    let lengths = match span() {
        Span::Pregnancy => "report.part.pregnancy",
        Span::Months(_) => "report.part.lengths",
    };
    let notes_differ = topics.read().contains(&Topic::Notes) && offered.contains(&Topic::Notes) && language() != locale;
    let ok = password_ok(protect(), &password.read());

    rsx! {
        div { class: "lab", "{t(&locale, \"report.span\")}" }
        div { class: "chips", role: "group", aria_label: t(&locale, "report.span"),
            for option in spans(&aim) {
                button {
                    key: "{span_id(option)}",
                    "data-testid": "report-span-{span_id(option)}",
                    aria_pressed: span() == option,
                    onclick: move |_| span.set(option),
                    "{span_name(&locale, option)}"
                }
            }
        }
        if empty {
            p { class: "mu sm", role: "status", "data-testid": "report-empty", style: "margin:10px 0 0;", "{t(&locale, \"report.empty\")}" }
        } else {
            div { class: "lab", "{t(&locale, \"report.parts\")}" }
            div { class: "card",
                div { class: "row",
                    div { b { "{t(&locale, lengths)}" } }
                    span { class: "mu sm", "{t(&locale, \"report.always\")}" }
                }
                for topic in offered.iter().copied() {
                    button {
                        key: "{part_key(topic)}",
                        class: "row",
                        role: "switch",
                        "data-testid": "{part_key(topic).replace('.', \"-\")}",
                        aria_checked: topics.read().contains(&topic),
                        onclick: move |_| {
                            let mut topics = topics.write();
                            if !topics.remove(&topic) {
                                topics.insert(topic);
                            }
                        },
                        div { b { "{t(&locale, part_key(topic))}" } }
                        span { class: "sw", aria_hidden: "true" }
                    }
                }
            }
            if offered.iter().any(|topic| !topic.on_by_default()) {
                p { class: "mu sm", style: "margin:8px 4px 0;", "{t(&locale, \"report.private_hint\")}" }
            }

            div { class: "lab", "{t(&locale, \"report.language\")}" }
            LanguageChoice {
                locale: locale.clone(),
                language: language(),
                on_pick: move |code| language.set(code),
            }
            if notes_differ {
                p { class: "mu sm", style: "margin:8px 4px 0;", "{t(&locale, \"report.notes_language\")}" }
            }

            div { class: "lab", "{t(&locale, \"report.name\")}" }
            TextField {
                class: "inp",
                "data-testid": "report-name",
                autocomplete: "off",
                maxlength: "80",
                aria_label: t(&locale, "report.name"),
                text: name,
                on_type: move |typed| name.set(typed),
            }
            p { class: "mu sm", style: "margin:6px 4px 0;", "{t(&locale, \"report.name_hint\")}" }

            div { class: "card", style: "margin-top:16px;",
                button {
                    class: "row",
                    role: "switch",
                    "data-testid": "report-protect",
                    aria_checked: protect(),
                    onclick: move |_| {
                        protect.toggle();
                        password.set(String::new());
                    },
                    div { b { "{t(&locale, \"report.password\")}" } }
                    span { class: "sw", aria_hidden: "true" }
                }
                if protect() {
                    TextField {
                        class: "inp",
                        "data-testid": "report-password",
                        // To be passed on, so it has to be readable.
                        r#type: "text",
                        autocomplete: "off",
                        autocapitalize: "none",
                        "spellcheck": "false",
                        aria_label: t(&locale, "report.password_field"),
                        placeholder: t(&locale, "report.password_field"),
                        text: password,
                        on_type: move |typed| password.set(typed),
                    }
                    if !ok {
                        p { class: "mu sm", role: "status", style: "margin:6px 4px 0;", "{t(&locale, \"report.password_short\")}" }
                    }
                    p { class: "mu sm", style: "margin:6px 4px 0;", "{t(&locale, \"report.password_hint\")}" }
                } else {
                    p { class: "mu sm", style: "margin:0;", "{t(&locale, \"report.unencrypted\")}" }
                }
            }
            button {
                class: "btn-proto",
                "data-testid": "report-preview-open",
                style: "margin-top:14px;",
                disabled: !ok,
                onclick: move |_| on_preview.call(()),
                "{t(&locale, \"report.preview\")}"
            }
        }
    }
}

/// The language of the report: the one of the app first, any other behind "More".
#[component]
fn LanguageChoice(locale: String, language: String, on_pick: Callback<String>) -> Element {
    let mut open = use_signal(|| false);
    let own = locale_info(&locale).unwrap_or(&SUPPORTED_LOCALES[0]);
    // Another chosen language stays in sight when the list is folded.
    let chosen = SUPPORTED_LOCALES.iter().find(|info| info.code == language && info.code != own.code);
    let button = |info: &crate::i18n::LocaleInfo, fold: bool| {
        let info = *info;
        rsx! {
            LanguageButton {
                key: "{info.code}",
                info: info,
                active: language == info.code,
                testid: "report-lang-{info.code}",
                on_pick: move |code| {
                    if fold {
                        open.set(false);
                    }
                    on_pick.call(code);
                },
            }
        }
    };
    rsx! {
        div { class: "lang-grid", style: "margin-top:0;", role: "group", aria_label: t(&locale, "report.language"),
            for info in std::iter::once(own).chain(chosen) {
                {button(info, false)}
            }
            LanguageMore { locale: locale.clone(), testid: "report-lang-more", open: open }
            if open() {
                for info in SUPPORTED_LOCALES.iter().filter(|info| info.code != own.code && info.code != language) {
                    {button(info, true)}
                }
            }
        }
    }
}

/// What to do with the finished report.
#[derive(Clone, PartialEq)]
enum Way {
    Save,
    Share,
    Email(Contact),
}

#[component]
fn Preview(
    locale: String,
    language: String,
    pages: Vec<Page>,
    pregnancy: bool,
    password: Option<String>,
    store: Signal<Arc<Mutex<Store>>>,
    onkeydown: EventHandler<KeyboardEvent>,
    on_close: Callback<()>,
) -> Element {
    let mut large = use_signal(|| false);
    let mut status = use_signal(String::new);
    let mut failed = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let contacts = use_contacts();
    let with_email: Vec<Contact> =
        contacts.read().iter().filter(|contact| !contact.email.is_empty()).cloned().collect();

    let loc = locale.clone();
    let printed = pages.clone();
    let pass_on = Callback::new(move |way: Way| {
        if busy() {
            return;
        }
        failed.set(false);
        status.set(String::new());
        // Invented entries must not reach a clinic.
        if store().lock().map_or(true, |store| store.is_demo()) {
            failed.set(true);
            status.set(t(&loc, "demo.blocked"));
            return;
        }
        let title = t(&language, title_key(pregnancy));
        let Ok(pdf) = report_pdf::write(&printed, &title, &language, password.as_deref()) else {
            failed.set(true);
            status.set(t(&loc, "report.failed"));
            return;
        };
        busy.set(true);
        let loc = loc.clone();
        let (subject, body) = (t(&language, "report.email_subject"), t(&language, "report.email_body"));
        spawn(async move {
            let done = match &way {
                Way::Save => send::save(&pdf).await,
                Way::Share => send::share(&pdf).await,
                Way::Email(contact) => send::email(&pdf, &contact.email, &subject, &body).await,
            };
            failed.set(done.is_err());
            status.set(match done {
                Ok(Sent::Saved(name)) => t(&loc, "report.saved").replace("{name}", &name),
                Ok(Sent::AttachYourself) => t(&loc, "report.email_attach"),
                Ok(Sent::HandedOver) => String::new(),
                Err(e) => {
                    tracing::warn!(error = ?e, "report not passed on");
                    crate::share::export_error_text(&loc, &e)
                }
            });
            busy.set(false);
        });
    });

    rsx! {
        style { { font_css() } }
        div {
            class: "full article report-read",
            "data-testid": "report-preview",
            role: "dialog",
            aria_modal: true,
            aria_label: "{t(&locale, \"report.preview\")}",
            tabindex: "-1",
            onkeydown: move |ev| onkeydown.call(ev),
            div { class: "article-bar",
                div { class: "article-bar-inner",
                    span { class: "article-cat", "{t(&locale, title_key(pregnancy))}" }
                    button {
                        class: "article-close",
                        "data-testid": "report-close",
                        aria_label: "{t(&locale, \"a11y.close\")}",
                        onclick: move |_| on_close.call(()),
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }
            }
            div { class: "article-body",
                for (n, page) in pages.iter().enumerate() {
                    // A tap makes a page large enough to read on a phone.
                    div {
                        key: "{n}",
                        class: "report-page",
                        "data-testid": "report-page-{n}",
                        "data-large": large(),
                        button {
                            aria_label: t(&locale, "a11y.report_page").replace("{n}", &(n + 1).to_string()),
                            aria_expanded: large(),
                            onclick: move |_| large.toggle(),
                            div { aria_hidden: "true", dangerous_inner_html: page_svg(page) }
                        }
                        p { class: "ins-sr-only", "{page_text(page)}" }
                    }
                }
                if !status().is_empty() {
                    p {
                        class: if failed() { "err-text" } else { "mu sm" },
                        role: "status",
                        "data-testid": "report-status",
                        style: "overflow-wrap:anywhere;",
                        "{status()}"
                    }
                }
                div { class: if send::CAN_SAVE && send::CAN_SHARE { "two" } else { "" },
                    if send::CAN_SAVE {
                        button {
                            class: "btn-proto",
                            "data-testid": "report-save",
                            disabled: busy(),
                            onclick: move |_| pass_on.call(Way::Save),
                            "{t(&locale, \"report.save\")}"
                        }
                    }
                    if send::CAN_SHARE {
                        button {
                            class: if send::CAN_SAVE { "btn-proto g" } else { "btn-proto" },
                            "data-testid": "report-share",
                            disabled: busy(),
                            onclick: move |_| pass_on.call(Way::Share),
                            {t(&locale, if send::CAN_SAVE { "report.share" } else { "report.save_or_share" })}
                        }
                    }
                }
                for contact in with_email.iter().cloned() {
                    button {
                        key: "{contact.id}",
                        class: "btn-proto g",
                        "data-testid": "report-email",
                        disabled: busy(),
                        onclick: {
                            let contact = contact.clone();
                            move |_| pass_on.call(Way::Email(contact.clone()))
                        },
                        {t(&locale, "report.email_to").replace("{name}", &contact.name)}
                    }
                }
                if !with_email.is_empty() {
                    p { class: "mu sm", "{t(&locale, \"report.email_note\")}" }
                }
            }
        }
    }
}

/// The card at the end of Insights.
#[component]
pub fn ReportCard(locale: String, pregnant: bool, on_open: Callback<()>) -> Element {
    rsx! {
        div { class: "card", "data-testid": "ins-report",
            div { class: "row", style: "padding:0 0 12px;",
                Illustration { art: Art::TileReport, class: "tile-art" }
                div {
                    div { class: "h", "{t(&locale, title_key(pregnant))}" }
                    p { class: "mu", style: "margin:4px 0 0;", "{t(&locale, \"report.card_body\")}" }
                }
            }
            button {
                class: "btn-proto",
                "data-testid": "report-open",
                aria_haspopup: "dialog",
                onclick: move |_| on_open.call(()),
                "{t(&locale, \"report.create\")}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use menstrual_core::purpose::Purpose;

    #[test]
    fn a_pregnancy_is_offered_first_and_only_then() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let aim = Aim::default();
        assert_eq!((spans(&aim).len(), first_span(&aim)), (3, Span::Months(6)));
        let aim = aim.switched(Purpose::Pregnant, day, None);
        assert_eq!((spans(&aim)[0], first_span(&aim)), (Span::Pregnancy, Span::Pregnancy));
    }

    #[test]
    fn back_goes_one_step_at_a_time() {
        assert_eq!(ReportStep::Preview.back(), ReportStep::Choices);
        assert_eq!(ReportStep::Choices.back(), ReportStep::Closed);
    }

    #[test]
    fn a_password_counts_letters_not_bytes() {
        assert!(password_ok(false, ""));
        assert!(!password_ok(true, "üüüüüüü"));
        assert!(password_ok(true, "üüüüüüüü"));
    }
}
