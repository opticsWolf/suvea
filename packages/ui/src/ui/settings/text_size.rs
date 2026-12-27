//! The size of all text in the app, on top of the size set on the device.
//! Every size in the styles is relative, so the root element carries it all.

use std::sync::{Arc, Mutex};

use dioxus::prelude::*;

use crate::i18n::t;
use crate::prefs::{Prefs, TEXT_SIZES};
use crate::store::Store;

/// The size in per cent, shared by the whole app.
#[derive(Clone, Copy, PartialEq)]
pub struct TextSize(pub Signal<u32>);

/// Follow the chosen size. The card with the slider stays where it is on the
/// screen, although the text above it grows or shrinks.
pub fn use_text_size() -> TextSize {
    let size = use_context_provider(|| TextSize(Signal::new(100)));
    use_effect(move || {
        let percent = (size.0)();
        dioxus::document::eval(&format!(
            r#"(function(){{
  var card = document.querySelector('[data-testid="text-size"]');
  var top = card && card.getBoundingClientRect().top;
  document.documentElement.style.fontSize = '{percent}%';
  for (var el = card && card.parentElement; el; el = el.parentElement) {{
    var by = card.getBoundingClientRect().top - top;
    if (Math.abs(by) < 1) break;
    el.scrollTop += by;
  }}
}})()"#
        ));
    });
    size
}

/// The card in Settings.
#[component]
pub fn TextSizeCard(locale: String, store: Signal<Arc<Mutex<Store>>>) -> Element {
    let TextSize(mut size) = use_context::<TextSize>();
    let mut failed = use_signal(bool::default);
    let mut save = move |percent: u32| {
        size.set(percent);
        let store = store();
        let dir = store.lock().map(|g| g.data_dir().to_path_buf());
        let saved = dir.is_ok_and(|dir| {
            Prefs { text_size: percent, ..Prefs::load(&dir) }.save(&dir).is_ok()
        });
        failed.set(!saved);
    };
    let now = size();
    let title = t(&locale, "text_size.title");
    let typed = |ev: &FormEvent| ev.value().parse::<u32>().ok();

    rsx! {
        div { class: "card", "data-testid": "text-size",
            div { class: "text-size-head",
                div { class: "h", "{title}" }
                span { class: "row-val", "data-testid": "text-size-now", "{now} %" }
            }
            div { class: "text-size-row",
                span { class: "text-size-a", aria_hidden: "true", "A" }
                input {
                    r#type: "range",
                    class: "slider",
                    "data-testid": "text-size-slider",
                    style: "--at:{(now - TEXT_SIZES.0) * 100 / (TEXT_SIZES.1 - TEXT_SIZES.0)}%;",
                    min: "{TEXT_SIZES.0}",
                    max: "{TEXT_SIZES.1}",
                    step: "10",
                    value: "{now}",
                    aria_label: "{title}",
                    aria_valuetext: "{now} %",
                    oninput: move |ev: FormEvent| {
                        if let Some(percent) = typed(&ev) {
                            size.set(percent);
                        }
                    },
                    onchange: move |ev: FormEvent| {
                        if let Some(percent) = typed(&ev) {
                            save(percent);
                        }
                    },
                }
                span { class: "text-size-a big", aria_hidden: "true", "A" }
            }
            p { class: "mu sm text-size-note", "{t(&locale, \"text_size.note\")}" }
            if now != 100 {
                button {
                    r#type: "button",
                    class: "ins-article",
                    "data-testid": "text-size-reset",
                    onclick: move |_| save(100),
                    "{t(&locale, \"text_size.reset\")}"
                }
            }
            if failed() {
                p { class: "err-text", role: "alert", "{t(&locale, \"save.settings_failed\")}" }
            }
        }
    }
}
