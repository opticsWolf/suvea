//! Clean outline SVG icons (24×24, 1.9px stroke, round caps).
//!
//! Kept in one module so shell navigation, Today, Calendar, and the Log sheet
//! share the visual language described in `docs/design/style-guide.md`.

use dioxus::prelude::*;

/// Icon identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoIcon {
    Today,
    Cal,
    Ins,
    Learn,
    Plus,
    Set,
    Back,
    Next,
    X,
    Lock,
    Dev,
    Data,
    Bell,
    Drop,
    Sparkle,
    Sprout,
    Search,
    Contacts,
    Licenses,
}

/// Render an inline outline SVG icon matching `.app svg.i` from prototype v3.
#[component]
pub fn ProtoIconSvg(
    icon: ProtoIcon,
    #[props(default = "".to_string())] class: String,
    #[props(default = 0)] size: u32,
) -> Element {
    let cls = if class.is_empty() {
        "i".to_string()
    } else {
        format!("i {class}")
    };
    let style_attr = if size > 0 {
        Some(format!("width:{size}px;height:{size}px;"))
    } else {
        None
    };
    let w_attr = if size > 0 { Some(size.to_string()) } else { None };
    let h_attr = w_attr.clone();
    match icon {
        ProtoIcon::Today => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                circle { cx: "12", cy: "12", r: "8" }
                path { d: "M12 4a8 8 0 018 8", stroke_width: "3.5" }
            }
        },
        ProtoIcon::Cal => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                rect { x: "4", y: "5", width: "16", height: "15", rx: "4" }
                path { d: "M4 10h16M8 3v4M16 3v4" }
            }
        },
        ProtoIcon::Ins => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M3 13c3-9 5-9 8-1s5 7 10-4" }
            }
        },
        ProtoIcon::Learn => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M12 6c-2-1.5-5-2-8-1.5V18c3-.5 6 0 8 1.5 2-1.5 5-2 8-1.5V4.5c-3-.5-6 0-8 1.5zM12 6v13" }
            }
        },
        ProtoIcon::Plus => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M12 5v14M5 12h14" }
            }
        },
        ProtoIcon::Set => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M4 8h9M19 8h1M4 16h1M11 16h9" }
                circle { cx: "16", cy: "8", r: "2.5" }
                circle { cx: "8", cy: "16", r: "2.5" }
            }
        },
        ProtoIcon::Back => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M15 5l-7 7 7 7" }
            }
        },
        ProtoIcon::Next => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M9 5l7 7-7 7" }
            }
        },
        ProtoIcon::X => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M6 6l12 12M18 6L6 18" }
            }
        },
        ProtoIcon::Lock => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                rect { x: "5", y: "11", width: "14", height: "9", rx: "3" }
                path { d: "M8 11V8a4 4 0 018 0v3" }
            }
        },
        ProtoIcon::Dev => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                rect { x: "7", y: "3", width: "10", height: "18", rx: "3" }
                path { d: "M11 18h2" }
            }
        },
        ProtoIcon::Data => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M12 4v11M8 11l4 4 4-4M4 20h16" }
            }
        },
        ProtoIcon::Bell => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M6 16v-5a6 6 0 0112 0v5l2 2H4zM10 21h4" }
            }
        },
        ProtoIcon::Drop => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M12 3c4 5 6 8 6 11a6 6 0 01-12 0c0-3 2-6 6-11z" }
            }
        },
        ProtoIcon::Sparkle => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2z" }
            }
        },
        ProtoIcon::Sprout => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M12 21v-9M12 12c0-4.5 3-7 8-7 0 5-3 7.5-8 7M12 15c0-3.5-2.5-5.5-7.5-5.5 0 4 2.5 6 7.5 5.5" }
            }
        },
        ProtoIcon::Contacts => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M6.5 4H4v5a5 5 0 0010 0V4h-2.5M9 14v1.5a5 5 0 0010 0V13" }
                circle { cx: "19", cy: "10.5", r: "2.5" }
            }
        },
        ProtoIcon::Licenses => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                path { d: "M10 20.5H7a3 3 0 01-3-3V6a3 3 0 013-3h7a3 3 0 013 3v1.5M8 7.5h5M8 11.5h1.5" }
                circle { cx: "16", cy: "13.5", r: "3.5" }
                path { d: "M13.5 16.5V21l2.5-1.5 2.5 1.5v-4.5" }
            }
        },
        ProtoIcon::Search => rsx! {
            svg { class: "{cls}", style: style_attr, view_box: "0 0 24 24", width: w_attr, height: h_attr, "aria-hidden": "true",
                circle { cx: "11", cy: "11", r: "6.5" }
                path { d: "M16 16l4.5 4.5" }
            }
        },
    }
}

/// The two leaves in a bowl from the app icon, plain and without its tile.
#[component]
pub fn LeafMark() -> Element {
    rsx! {
        svg { class: "leaf-mark", view_box: "90 60 844 844", "aria-hidden": "true",
            path { d: "M196 534C196 710 336 812 512 812C688 812 828 710 828 534", class: "bowl" }
            path {
                transform: "translate(480 634) scale(-1 1) rotate(20) scale(5.2)",
                fill: "var(--il-red-l)",
                d: "M0 0C-30 -18 -34 -62 -6 -100C22 -78 28 -30 0 0Z",
            }
            path {
                transform: "translate(544 634) rotate(20) scale(5.2)",
                fill: "var(--il-c-s)",
                d: "M0 0C-30 -18 -34 -62 -6 -100C22 -78 28 -30 0 0Z",
            }
        }
    }
}
