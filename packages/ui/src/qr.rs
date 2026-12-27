//! QR code rendering for the one-time pairing payload.
//!
//! Renders `suvea-pair:1:<code>` as a QR code so another Süvea device can
//! scan the pairing code instead of typing it. Pure Rust via the `qrcode`
//! crate — no system image backend to bundle. Returns a self-contained SVG
//! document, which the view injects into the page (`dangerous_inner_html`).
//! The module/field colours come from the active theme (see
//! [`crate::theme::Theme::qr_colors`]).

/// Render `text` as a QR code with `module` (dark modules) on `field`
/// (light background), returned as a self-contained SVG document.
///
/// A compact module size keeps the symbol small enough to sit beside the id,
/// while the default quiet zone is left intact (required for reliable
/// scanning).
///
/// The pairing payload is short valid input, so the encoder can't realistically
/// fail; a defensive empty string keeps the UI from panicking if it ever does.
pub fn render_qr_svg_with(text: &str, module: &str, field: &str) -> String {
    use qrcode::QrCode;
    use qrcode::render::svg;

    let code = match QrCode::new(text.as_bytes()) {
        Ok(code) => code,
        Err(_) => return String::new(),
    };
    code.render::<svg::Color>()
        .dark_color(svg::Color(module))
        .light_color(svg::Color(field))
        .quiet_zone(true)
        .module_dimensions(4, 4)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The encoded symbol must be a well-formed SVG document carrying the
    /// chosen colours, so a renderer has something to draw. The id itself is
    /// stored as module geometry (the `d` path data), not as text.
    #[test]
    fn renders_the_id_into_a_svg_document() {
        let id = "4a30cd18e71bff330c6c58409d3af84972e60450c196e723117accc324c45a41";
        let svg = render_qr_svg_with(id, "#4c1d95", "#ffffff");
        assert!(svg.contains("<svg"), "expected an SVG document");
        assert!(svg.contains("</svg>"));
        // Both colours are emitted and there is real module geometry.
        assert!(svg.contains("#4c1d95"), "module colour present");
        assert!(svg.contains("#ffffff"), "field colour present");
        assert!(svg.contains('M'), "path data present");
        assert!(svg.len() > 500, "a 64-char id produces a large symbol");
    }

    /// The module colour is honoured in the rendered output.
    #[test]
    fn honours_the_module_and_field_colours() {
        let svg = render_qr_svg_with("abc", "#123456", "#fefce8");
        assert!(svg.contains("#123456"), "module colour present");
        assert!(svg.contains("#fefce8"), "field colour present");
    }

    /// An empty id still yields a valid (if tiny) SVG rather than panicking.
    #[test]
    fn renders_empty_id_without_panicking() {
        let svg = render_qr_svg_with("", "#000000", "#ffffff");
        assert!(svg.contains("<svg"));
    }
}
