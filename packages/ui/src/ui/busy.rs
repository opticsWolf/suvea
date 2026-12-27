//! Shown while a passphrase is saved or checked. That is slow on purpose, so
//! that guessing is slow too, and nothing else can be done meanwhile.

use std::time::Duration;

use dioxus::prelude::*;

use crate::i18n::t;
use crate::ui::art::{Art, Illustration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Locking,
    Unlocking,
}

/// Waits until the page has drawn what was changed last. The work after it
/// holds up the app, but the page keeps running its animation on its own.
/// A page in the background draws nothing, hence the time limit.
pub async fn painted() {
    let drawn = dioxus::document::eval(
        "await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); return true;",
    );
    let _ = tokio::time::timeout(Duration::from_millis(400), drawn).await;
}

/// Covers the whole screen while `busy` is set.
#[component]
pub fn BusyScreen(locale: String, busy: Option<Busy>) -> Element {
    let key = match busy {
        None => return rsx! {},
        Some(Busy::Locking) => "lock.busy_locking",
        Some(Busy::Unlocking) => "lock.busy_unlocking",
    };
    rsx! {
        div { class: "busy", role: "status", "data-testid": "busy",
            Illustration { art: Art::Locking, class: "busy-art" }
            div { class: "h", "{t(&locale, key)}" }
        }
    }
}
