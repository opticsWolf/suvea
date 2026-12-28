//! Clock and battery on iPhone and iPad, which lie on top of the page.
//!
//! iOS paints them dark or light to match the window, so the window follows
//! the theme. While the theme itself follows the device, the window must stay
//! free: the page would not notice a change of the device otherwise.

use objc2::MainThreadMarker;
use objc2_ui_kit::UIUserInterfaceStyle;

use crate::theme::Appearance;

pub fn apply(appearance: Appearance) {
    let style = match appearance.fixed_dark() {
        None => UIUserInterfaceStyle::Unspecified,
        Some(true) => UIUserInterfaceStyle::Dark,
        Some(false) => UIUserInterfaceStyle::Light,
    };
    let window = MainThreadMarker::new()
        .and_then(crate::qr_scan_ios::top_view_controller)
        .and_then(|top| top.view()?.window());
    match window {
        Some(window) => window.setOverrideUserInterfaceStyle(style),
        None => tracing::warn!("ios system bars: no window"),
    }
}
