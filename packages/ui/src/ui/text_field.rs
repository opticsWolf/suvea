//! The text field used everywhere in the app.
//!
//! The page runs beside the Rust code, not inside it: every letter is reported
//! as an event and any answer arrives a little later. A field with `value:`
//! bound to its signal is therefore overwritten with an older text while the
//! person is already typing on, and letters get lost or doubled. This field
//! never writes back what was typed. It only writes when the app itself changed
//! the text, for example to clear it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use dioxus::prelude::*;
use zeroize::Zeroizing;

static NEXT_FIELD: AtomicU64 = AtomicU64::new(1);

/// Some keyboards leave half an emoji behind when it is deleted. Such a text
/// cannot be sent to the app, which would then keep an older one, so the half
/// is taken out before the app hears of the change. Installed once per page.
const DROP_HALF_EMOJI: &str = r"(function(){
  if (window.__suveaWholeText) return;
  window.__suveaWholeText = true;
  window.addEventListener('input', function (e) {
    var f = e.target;
    if (!f || typeof f.value !== 'string') return;
    var whole = f.value.replace(/\p{Surrogate}/gu, '');
    if (whole !== f.value) f.value = whole;
  }, true);
})()";

/// Script that puts `text` into the field. With `only_if`, it does so only
/// while the field still holds that text, so newer typing is never replaced.
fn write_script(field: u64, text: &str, only_if: Option<&str>) -> String {
    let js = |s: &str| serde_json::Value::from(s).to_string();
    let guard = only_if.map_or(String::new(), |old| format!(" && e.value === {}", js(old)));
    format!(
        "(function(){{var e=document.querySelector('[data-field=\"{field}\"]');\
         if(e{guard}) e.value={};}})()",
        js(text)
    )
}

/// `text` is what the app knows; `on_type` receives the text after each letter
/// and must store it there. `tidy` may reshape typed text (e.g. add dashes).
/// With `rows` the field has several lines. Other attributes go to the element.
#[component]
pub fn TextField(
    text: ReadSignal<String>,
    on_type: Callback<String>,
    #[props(default)] tidy: Option<Callback<String, String>>,
    #[props(default)] onkeydown: Option<EventHandler<KeyboardEvent>>,
    #[props(default)] rows: Option<u32>,
    #[props(extends = GlobalAttributes, extends = input)] attributes: Vec<Attribute>,
) -> Element {
    let field = use_hook(|| NEXT_FIELD.fetch_add(1, Ordering::Relaxed));
    let initial = use_hook(|| text.peek().clone());
    // What the element holds, as far as we know.
    let shown = use_hook(|| Rc::new(RefCell::new(Zeroizing::new(initial.clone()))));

    use_effect(|| {
        let _ = dioxus::document::eval(DROP_HALF_EMOJI);
    });

    let shown_app = shown.clone();
    use_effect(move || {
        let now = text.read();
        if *now != **shown_app.borrow() {
            *shown_app.borrow_mut() = Zeroizing::new(now.clone());
            let _ = dioxus::document::eval(&write_script(field, &now, None));
        }
    });

    let oninput = move |ev: FormEvent| {
        let typed = ev.value();
        let kept = match tidy {
            Some(tidy) => {
                let tidied = tidy.call(typed.clone());
                if tidied != typed {
                    let script = write_script(field, &tidied, Some(&typed));
                    let _ = dioxus::document::eval(&script);
                }
                tidied
            }
            None => typed,
        };
        *shown.borrow_mut() = Zeroizing::new(kept.clone());
        on_type.call(kept);
    };
    let onkeydown = move |ev: KeyboardEvent| {
        if let Some(handler) = onkeydown {
            handler.call(ev);
        }
    };

    match rows {
        Some(rows) => rsx! {
            textarea {
                "data-field": "{field}",
                rows: "{rows}",
                initial_value: "{initial}",
                oninput: oninput,
                onkeydown: onkeydown,
                ..attributes,
            }
        },
        None => rsx! {
            input {
                "data-field": "{field}",
                initial_value: "{initial}",
                oninput: oninput,
                onkeydown: onkeydown,
                ..attributes,
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_escapes_the_text() {
        let s = write_script(3, "a\"b\\c\nd", None);
        assert!(s.contains(r#"e.value="a\"b\\c\nd""#), "{s}");
        assert!(s.contains(r#"[data-field="3"]"#), "{s}");
        assert!(!s.contains("==="), "{s}");
    }

    #[test]
    fn tidied_text_never_replaces_newer_typing() {
        let s = write_script(1, "ABCD-", Some("abcd"));
        assert!(s.contains(r#"if(e && e.value === "abcd") e.value="ABCD-""#), "{s}");
    }

    /// Typed text must not be bound with `value:`; see the top of this file.
    /// The date field is no typed text: the browser reports it only when whole.
    #[test]
    fn no_other_text_field_in_the_app() {
        let sources = [
            ("lock.rs", include_str!("../lock.rs")),
            ("learn.rs", include_str!("learn.rs")),
            ("log_sheet.rs", include_str!("log_sheet.rs")),
            ("data.rs", include_str!("settings/data.rs")),
            ("devices.rs", include_str!("settings/devices.rs")),
            ("lock_settings.rs", include_str!("settings/lock_settings.rs")),
        ];
        for (name, src) in sources {
            assert!(!src.contains("oninput:"), "{name}: use TextField");
        }
    }
}
