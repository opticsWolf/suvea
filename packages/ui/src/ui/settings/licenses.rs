//! The licenses of Süvea and of everything in it. Many of the libraries ask for
//! their text to come with the app, so all of them are part of the program.
//!
//! The list is `THIRD-PARTY-LICENSES.md`, made by `cargo about`; its layout
//! comes from `about.hbs`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use dioxus::prelude::*;

use super::SubScreenHeader;
use crate::i18n::t;
use crate::ui::icons::LeafMark;

const OWN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSE.md"));
const OTHERS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../THIRD-PARTY-LICENSES.md"));

const FONTS: &[(&str, &str)] = &[
    ("DM Sans", include_str!("../../../assets/fonts/OFL-DMSans.txt")),
    ("Fraunces", include_str!("../../../assets/fonts/OFL-Fraunces.txt")),
    ("Lora", include_str!("../../../assets/fonts/OFL-Lora.txt")),
    ("Manrope", include_str!("../../../assets/fonts/OFL-Manrope.txt")),
    ("Nunito Sans", include_str!("../../../assets/fonts/OFL-NunitoSans.txt")),
    ("Onest", include_str!("../../../assets/fonts/OFL-Onest.txt")),
    ("Plus Jakarta Sans", include_str!("../../../assets/fonts/OFL-PlusJakartaSans.txt")),
    ("Sora", include_str!("../../../assets/fonts/OFL-Sora.txt")),
];

/// A library in one version, with every license that applies to it.
struct Library {
    /// Name and version.
    name: &'static str,
    address: &'static str,
    /// Name and text of each license.
    licenses: Vec<(&'static str, &'static str)>,
}

fn libraries() -> &'static [Library] {
    static LIST: OnceLock<Vec<Library>> = OnceLock::new();
    LIST.get_or_init(|| read_libraries(OTHERS))
}

fn read_libraries(list: &'static str) -> Vec<Library> {
    let mut found: BTreeMap<(String, &str), Library> = BTreeMap::new();
    let mut rest = list.split_once("\n## License texts\n").map_or("", |(_, rest)| rest);
    while let Some((_, section)) = rest.split_once("\n### ") {
        let Some((head, after)) = section.split_once("\n````text\n") else { break };
        let Some((text, after)) = after.split_once("\n````\n") else { break };
        rest = after;
        let license = head.lines().next().unwrap_or_default();
        for used in head.lines().filter_map(|line| line.strip_prefix("- ")) {
            let Some((name, address)) = used.split_once(": <") else { continue };
            found
                .entry((name.to_lowercase(), name))
                .or_insert_with(|| Library {
                    name,
                    address: address.trim_end_matches('>'),
                    licenses: Vec::new(),
                })
                .licenses
                .push((license, text.trim_matches('\n')));
        }
    }
    found.into_values().collect()
}

#[derive(Debug, PartialEq)]
enum Block {
    Heading(String),
    Paragraph(String),
    Item(String),
}

/// Our own license without the Markdown signs, one block per paragraph.
fn read_own(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    for part in text.split("\n\n").map(str::trim).filter(|part| !part.is_empty()) {
        if part.starts_with('#') {
            blocks.push(Block::Heading(plain(part.trim_start_matches('#'))));
        } else if part.starts_with("- ") {
            for item in part.trim_start_matches("- ").split("\n- ") {
                blocks.push(Block::Item(plain(item)));
            }
        } else {
            blocks.push(Block::Paragraph(plain(part.trim_start_matches("> "))));
        }
    }
    blocks
}

/// One line without stars, link targets and pointed brackets.
fn plain(text: &str) -> String {
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ").replace('*', "");
    while let Some(at) = line.find("](") {
        let end = line[at..].find(')').map_or(line.len(), |e| at + e + 1);
        line.replace_range(at..end, "");
        if let Some(start) = line[..at].rfind('[') {
            line.remove(start);
        }
    }
    line.replace(['<', '>'], "")
}

/// What is unfolded. One text at a time keeps the page short.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Own,
    Font(usize),
    Library(usize),
}

/// One entry that unfolds its license texts.
#[component]
fn Entry(
    open: Signal<Option<Open>>,
    this: Open,
    id: String,
    name: &'static str,
    detail: String,
    address: &'static str,
    texts: Vec<&'static str>,
) -> Element {
    let mut open = open;
    let is_open = open() == Some(this);
    rsx! {
        div { class: "lic-entry",
            button {
                class: "lic-head",
                "data-testid": "{id}",
                aria_expanded: is_open,
                onclick: move |_| open.set((!is_open).then_some(this)),
                span { class: "lic-name", "{name}" }
                span { class: "mu sm", "{detail}" }
            }
            if is_open {
                div { class: "lic-open", lang: "en", "data-testid": "lic-text",
                    if !address.is_empty() {
                        p { class: "mu sm lic-address", "{address}" }
                    }
                    for (i, text) in texts.iter().enumerate() {
                        p { key: "{i}", class: "sm lic-text", "{text}" }
                    }
                }
            }
        }
    }
}

/// "Licenses" in Settings.
#[component]
pub fn LicensesScreen(
    locale: Signal<String>,
    #[props(default = true)] show_back: bool,
    on_back: Callback<()>,
) -> Element {
    let loc = locale();
    let mut open = use_signal(|| None::<Open>);
    let own_open = open() == Some(Open::Own);

    rsx! {
        div { class: "an", "data-testid": "licenses-screen",
            SubScreenHeader {
                title: t(&loc, "set.licenses.title"),
                back_label: t(&loc, "a11y.back"),
                show_back: show_back,
                on_back: on_back,
            }
            div { class: "card",
                div { class: "h lic-brand",
                    LeafMark {}
                    "Süvea"
                }
                p { class: "mu", style: "margin:6px 0 12px;", "{t(&loc, \"licenses.suvea\")}" }
                button {
                    class: "btn-proto g",
                    "data-testid": "lic-own",
                    aria_expanded: own_open,
                    onclick: move |_| open.set((!own_open).then_some(Open::Own)),
                    "{t(&loc, \"licenses.suvea_show\")}"
                }
                if own_open {
                    div { class: "lic-open", lang: "en", "data-testid": "lic-text",
                        for (i, block) in read_own(OWN).into_iter().enumerate() {
                            match block {
                                Block::Heading(text) => rsx! {
                                    div { key: "{i}", class: "h lic-heading", role: "heading", aria_level: "3", "{text}" }
                                },
                                Block::Paragraph(text) => rsx! { p { key: "{i}", class: "sm", "{text}" } },
                                Block::Item(text) => rsx! { p { key: "{i}", class: "sm lic-item", "{text}" } },
                            }
                        }
                    }
                }
            }
            p { class: "mu", style: "margin:4px 4px 14px;", "{t(&loc, \"licenses.others\")}" }
            div { class: "card",
                div { class: "h", "{t(&loc, \"licenses.fonts\")}" }
                for (i, (name, text)) in FONTS.iter().enumerate() {
                    Entry {
                        key: "{name}",
                        open: open,
                        this: Open::Font(i),
                        id: "lic-font-{i}",
                        name: *name,
                        detail: "SIL Open Font License 1.1",
                        address: "",
                        texts: vec![*text],
                    }
                }
            }
            div { class: "card",
                div { class: "h", "{t(&loc, \"licenses.libraries\")}" }
                for (i, library) in libraries().iter().enumerate() {
                    Entry {
                        key: "{library.name}",
                        open: open,
                        this: Open::Library(i),
                        id: "lic-library-{i}",
                        name: library.name,
                        detail: library.licenses.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", "),
                        address: library.address,
                        texts: library.licenses.iter().map(|(_, text)| *text).collect::<Vec<_>>(),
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
    fn every_library_of_the_list_has_its_text() {
        let list = libraries();
        let entries = OTHERS.lines().filter(|l| l.starts_with("- ") && l.contains(": <")).count();
        assert_eq!(list.iter().map(|l| l.licenses.len()).sum::<usize>(), entries);
        for library in list {
            assert!(library.address.starts_with("http"), "{}", library.name);
            assert!(library.licenses.iter().all(|(_, text)| text.len() > 100), "{}", library.name);
        }
        for known in ["dioxus ", "iroh ", "rusqlite ", "ring "] {
            assert!(list.iter().any(|l| l.name.starts_with(known)), "{known}");
        }
    }

    #[test]
    fn the_list_names_no_outdated_versions() {
        let lock = include_str!("../../../../../Cargo.lock");
        let listed: Vec<&str> = libraries().iter().map(|l| l.name).collect();
        for name in listed {
            let (name, version) = name.split_once(' ').unwrap();
            assert!(
                lock.contains(&format!("name = \"{name}\"\nversion = \"{version}\"\n")),
                "{name} {version} is no longer used: renew THIRD-PARTY-LICENSES.md"
            );
        }
    }

    #[test]
    fn own_license_is_readable_without_markdown() {
        let blocks = read_own(OWN);
        assert_eq!(blocks[0], Block::Heading("Süvea License".into()));
        assert!(blocks.contains(&Block::Heading("4. App stores".into())));
        for block in &blocks {
            let (Block::Heading(text) | Block::Paragraph(text) | Block::Item(text)) = block;
            assert!(!text.contains(['*', '<', '[', '#']) && !text.contains("]("), "{text}");
        }
        assert_eq!(plain("see [Fair Use](#fair-use), **now**"), "see Fair Use, now");
    }

    #[test]
    fn fonts_come_with_their_license() {
        for (name, text) in FONTS {
            assert!(text.starts_with("Copyright") && text.contains("SIL OPEN FONT LICENSE"), "{name}");
        }
    }
}
