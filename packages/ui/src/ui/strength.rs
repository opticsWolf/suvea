//! Estimate shown while a new passphrase is typed. It informs and never blocks.

use dioxus::prelude::*;

use menstrual_core::strength::{passphrase_strength, Strength};

use crate::i18n::t;

/// The estimate for a typed passphrase; `None` for an empty field. Only this
/// goes to [`StrengthMeter`], so that the passphrase itself is not copied.
pub fn strength_of(passphrase: &str) -> Option<Strength> {
    (!passphrase.is_empty()).then(|| passphrase_strength(passphrase))
}

#[component]
pub fn StrengthMeter(locale: String, strength: Option<Strength>) -> Element {
    let (class, level, key) = match strength {
        None => ("", 0, ""),
        Some(Strength::Weak) => ("s1", 1, "pass.weak"),
        Some(Strength::Fair) => ("s2", 2, "pass.fair"),
        Some(Strength::Good) => ("s3", 3, "pass.good"),
        Some(Strength::Strong) => ("s4", 4, "pass.strong"),
    };
    rsx! {
        div { class: "strength {class}", "data-testid": "pass-strength",
            div { class: "strength-bars", aria_hidden: "true",
                for i in 0..4 {
                    i { key: "{i}", class: if i < level { "on" } else { "" } }
                }
            }
            div { role: "status",
                if level > 0 {
                    b { "{t(&locale, key)}" }
                }
            }
            // Three random words reach "good"; no advice is needed from there.
            if level < 3 {
                p { class: "mu sm", "{t(&locale, \"pass.tip\")}" }
            }
        }
    }
}
