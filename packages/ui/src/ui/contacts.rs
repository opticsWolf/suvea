//! Medical contacts: the screen in Settings, and the button to call one of them
//! on notes that tell the user to get in touch.

use std::sync::{Arc, Mutex};

use dioxus::prelude::*;

use menstrual_core::contact::{Contact, ContactError, ContactKind};

use crate::i18n::t;
use crate::store::Store;
use crate::ui::art::{Art, Illustration};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::settings::SubScreenHeader;
use crate::ui::text_field::TextField;

/// The saved contacts for every part of the app that offers them.
#[derive(Clone, Copy)]
pub struct Contacts {
    pub list: Memo<Vec<Contact>>,
    /// Counted up after a change in Settings. Those from another device come
    /// with the entries.
    pub version: Signal<u32>,
}

/// The saved contacts; none where the app has not loaded them yet.
pub fn use_contacts() -> ReadSignal<Vec<Contact>> {
    let none = use_signal(Vec::new);
    try_consume_context::<Contacts>().map_or(none.into(), |contacts| contacts.list.into())
}

fn kind_key(kind: ContactKind) -> &'static str {
    match kind {
        ContactKind::Practice => "contact.kind.practice",
        ContactKind::Midwife => "contact.kind.midwife",
        ContactKind::Clinic => "contact.kind.clinic",
    }
}

fn kind_art(kind: ContactKind) -> Art {
    match kind {
        ContactKind::Practice => Art::ContactPractice,
        ContactKind::Midwife => Art::ContactMidwife,
        ContactKind::Clinic => Art::ContactClinic,
    }
}

fn error_key(error: ContactError) -> &'static str {
    match error {
        ContactError::Name => "contact.need_name",
        ContactError::Email => "contact.bad_email",
        ContactError::Phone => "contact.bad_phone",
    }
}

/// Buttons that open the phone with the number typed in. The number stands next
/// to it for computers, which cannot call.
#[component]
pub fn CallButtons(locale: String) -> Element {
    let contacts = use_contacts();
    let with_phone: Vec<(Contact, String)> = contacts
        .read()
        .iter()
        .filter_map(|contact| Some((contact.clone(), contact.dial()?)))
        .collect();
    rsx! {
        for (contact, number) in with_phone {
            button {
                key: "{contact.id}",
                class: "btn-proto g",
                r#type: "button",
                "data-testid": "contact-call",
                style: "margin-top:10px;",
                onclick: move |_| {
                    if let Err(e) = crate::send::call(&number) {
                        tracing::warn!(error = ?e, "could not open the phone");
                    }
                },
                {t(&locale, "contact.call").replace("{name}", &contact.name)}
            }
            if cfg!(not(any(target_os = "android", target_os = "ios"))) {
                p { class: "mu sm", style: "user-select:text;-webkit-user-select:text;", "{contact.phone}" }
            }
        }
    }
}

/// The names of the contacts, or what they are for while there are none.
pub fn contacts_summary(locale: &str, contacts: &[Contact]) -> String {
    if contacts.is_empty() {
        return t(locale, "contact.sub");
    }
    contacts.iter().map(|contact| contact.name.as_str()).collect::<Vec<_>>().join(", ")
}

#[component]
pub fn ContactsScreen(
    locale: Signal<String>,
    store: Signal<Arc<Mutex<Store>>>,
    /// The contact in the open sheet; lives in the app, so that "back" closes it.
    editing: Signal<Option<Contact>>,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    let mut editing = editing;
    let loc = locale();
    let contacts = use_contacts();
    use_effect(move || {
        if editing.read().is_some() {
            crate::focus::open_dialog("[data-testid=\"contact-sheet\"]");
        } else {
            crate::focus::close_dialog();
        }
    });
    let sheet = editing();
    rsx! {
        div { class: "an", "data-testid": "contacts-screen",
            SubScreenHeader {
                title: t(&loc, "contact.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }
            p { class: "mu", style: "margin:0 0 12px;", "{t(&loc, \"contact.note\")}" }
            if !contacts.read().is_empty() {
                div { class: "card",
                    for contact in contacts() {
                        button {
                            key: "{contact.id}",
                            class: "row",
                            "data-testid": "contact-row",
                            aria_haspopup: "dialog",
                            onclick: {
                                let contact = contact.clone();
                                move |_| editing.set(Some(contact.clone()))
                            },
                            Illustration { art: kind_art(contact.kind), class: "tile-art" }
                            div {
                                b { "{contact.name}" }
                                div { class: "mu sm", "{t(&loc, kind_key(contact.kind))}" }
                                for line in [&contact.phone, &contact.email] {
                                    if !line.is_empty() {
                                        div { class: "mu sm", style: "overflow-wrap:anywhere;", "{line}" }
                                    }
                                }
                            }
                            ProtoIconSvg { icon: ProtoIcon::Next }
                        }
                    }
                }
            }
            button {
                class: if contacts.read().is_empty() { "btn-proto" } else { "btn-proto g" },
                "data-testid": "contact-add",
                aria_haspopup: "dialog",
                onclick: move |_| editing.set(Some(Contact::new())),
                "{t(&loc, \"contact.add\")}"
            }
            if let Some(contact) = sheet {
                ContactSheet {
                    key: "{contact.id}",
                    locale: loc.clone(),
                    contact: contact,
                    store: store,
                    on_close: move |_| editing.set(None),
                }
            }
        }
    }
}

#[component]
fn ContactSheet(
    locale: String,
    contact: Contact,
    store: Signal<Arc<Mutex<Store>>>,
    on_close: Callback<()>,
) -> Element {
    let known = use_contacts().read().iter().any(|saved| saved.id == contact.id);
    let id = contact.id.clone();
    let mut kind = use_signal(|| contact.kind);
    let mut name = use_signal(|| contact.name.clone());
    let mut phone = use_signal(|| contact.phone.clone());
    let mut email = use_signal(|| contact.email.clone());
    let mut error = use_signal(String::new);
    let version = use_hook(|| try_consume_context::<Contacts>().map(|contacts| contacts.version));

    let loc = locale.clone();
    let finish = Callback::new(move |done: Result<(), crate::store::StoreError>| match done {
        Ok(()) => {
            if let Some(mut version) = version {
                version += 1;
            }
            on_close.call(());
        }
        Err(e) => {
            tracing::error!(error = %e, "contact not saved");
            error.set(t(&loc, "save.failed"));
        }
    });

    let loc = locale.clone();
    let id_save = id.clone();
    let save = move |_| {
        let contact = Contact {
            id: id_save.clone(),
            kind: kind(),
            name: name(),
            email: email(),
            phone: phone(),
        };
        match contact.checked() {
            Ok(contact) => {
                let done = store().lock().unwrap().set_contacts(&[contact]);
                finish.call(done);
            }
            Err(e) => error.set(t(&loc, error_key(e))),
        }
    };
    let delete = move |_| {
        let done = store().lock().unwrap().delete_contact(&id);
        finish.call(done);
    };
    let label = |key: &str| format!("{}, {}", t(&locale, key), t(&locale, "contact.optional"));
    let title = t(&locale, if known { "contact.edit" } else { "contact.add" });

    rsx! {
        div { class: "scrim", onclick: move |_| on_close.call(()) }
        div {
            class: "sheet-wrap",
            onkeydown: move |ev: KeyboardEvent| {
                if ev.key() == Key::Escape {
                    ev.stop_propagation();
                    on_close.call(());
                }
            },
            div {
                class: "sheet",
                "data-testid": "contact-sheet",
                role: "dialog",
                aria_modal: true,
                aria_label: "{title}",
                tabindex: "-1",
                div { class: "grab", aria_hidden: "true" }
                div { class: "top", style: "margin-bottom:8px;",
                    div { class: "top-text",
                        div { class: "hi", style: "font-size:1.2rem;", "{title}" }
                    }
                    button {
                        class: "rb",
                        "data-testid": "sheet-close",
                        aria_label: "{t(&locale, \"a11y.close\")}",
                        onclick: move |_| on_close.call(()),
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }
                div { class: "lab", "{t(&locale, \"contact.kind\")}" }
                div { class: "chips", role: "group", aria_label: t(&locale, "contact.kind"),
                    for option in ContactKind::ALL {
                        button {
                            key: "{kind_key(option)}",
                            "data-testid": "{kind_key(option).replace('.', \"-\")}",
                            aria_pressed: kind() == option,
                            onclick: move |_| kind.set(option),
                            Illustration { art: kind_art(option), class: "sym-art" }
                            "{t(&locale, kind_key(option))}"
                        }
                    }
                }
                div { class: "lab", "{t(&locale, \"contact.name\")}" }
                TextField {
                    class: "inp",
                    "data-testid": "contact-name",
                    autocomplete: "off",
                    maxlength: "80",
                    aria_label: t(&locale, "contact.name"),
                    text: name,
                    on_type: move |typed| {
                        name.set(typed);
                        error.set(String::new());
                    },
                }
                div { class: "lab", "{label(\"contact.phone\")}" }
                TextField {
                    class: "inp",
                    "data-testid": "contact-phone",
                    r#type: "tel",
                    autocomplete: "off",
                    maxlength: "40",
                    aria_label: label("contact.phone"),
                    text: phone,
                    on_type: move |typed| {
                        phone.set(typed);
                        error.set(String::new());
                    },
                }
                div { class: "lab", "{label(\"contact.email\")}" }
                TextField {
                    class: "inp",
                    "data-testid": "contact-email",
                    r#type: "email",
                    autocomplete: "off",
                    autocapitalize: "none",
                    "spellcheck": "false",
                    maxlength: "120",
                    aria_label: label("contact.email"),
                    text: email,
                    on_type: move |typed| {
                        email.set(typed);
                        error.set(String::new());
                    },
                }
                if !error().is_empty() {
                    p { class: "err-text", role: "alert", style: "margin:10px 0 0;", "{error()}" }
                }
                div { class: if known { "two" } else { "" }, style: "margin-top:16px;",
                    if known {
                        button {
                            class: "btn-proto r",
                            "data-testid": "contact-delete",
                            onclick: delete,
                            "{t(&locale, \"contact.delete\")}"
                        }
                    }
                    button {
                        class: "btn-proto",
                        "data-testid": "contact-save",
                        onclick: save,
                        "{t(&locale, \"contact.save\")}"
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
    fn the_summary_names_the_contacts() {
        assert_eq!(contacts_summary("en", &[]), t("en", "contact.sub"));
        let contact = |name: &str| Contact { name: name.into(), ..Contact::new() };
        assert_eq!(contacts_summary("en", &[contact("A"), contact("B")]), "A, B");
    }
}
