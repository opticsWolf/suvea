//! Prepares generated files for the UI crate:
//!
//! - `learn_content.rs`: every Learn subject in `content/learn/` as a static
//!   string. The file name without `.json` is the stable subject id.
//! - `<lang>_hyphens.txt`: break points for all long words in the articles
//!   and in `i18n/<lang>.json` for languages that benefit from soft hyphens
//!   (`de`, `it`, `es`, `fr`, `tr`, `ru`). For German, the hand-checked list
//!   `i18n/de.hyphens.txt` wins over the generated break points (see
//!   `src/hyphen.rs`).
//!
//! It also puts the app icon into `suvea.exe` and the Android project.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs};

use hypher::{hyphenate_bounded, Lang};
use serde_json::Value;

/// Shorter words are never broken.
const MIN_LETTERS: usize = 10;

/// Languages with bundled hyphenation dictionaries.
const HYPHEN_LANGS: &[(&str, Lang, Option<&str>)] = &[
    ("de", Lang::German, Some("i18n/de.hyphens.txt")),
    ("it", Lang::Italian, None),
    ("es", Lang::Spanish, None),
    ("fr", Lang::French, None),
    ("tr", Lang::Turkish, None),
    ("ru", Lang::Russian, None),
];

fn main() {
    windows_icon();
    android_icon();
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    for path in ["build.rs", "content/learn", "i18n/de.hyphens.txt"] {
        println!("cargo:rerun-if-changed={path}");
    }
    for (code, _, _) in HYPHEN_LANGS {
        println!("cargo:rerun-if-changed=i18n/{code}.json");
    }

    let subjects = learn_files(&root.join("content/learn"));
    fs::write(out.join("learn_content.rs"), learn_list(&subjects)).unwrap();

    for &(code, lang, checked_path) in HYPHEN_LANGS {
        let mut texts = vec![read_json(&root.join(format!("i18n/{code}.json")))];
        texts.extend(
            subjects
                .iter()
                .filter_map(|(_, path)| read_json(path)["locales"].get(code).cloned()),
        );
        let checked = checked_path
            .map(|p| fs::read_to_string(root.join(p)).unwrap())
            .unwrap_or_default();
        fs::write(
            out.join(format!("{code}_hyphens.txt")),
            hyphens(code, lang, &checked, &texts),
        )
        .unwrap();
    }
}

/// `dx build` adds the icon itself (Dioxus.toml `[bundle] icon`); two icon
/// resources in one program would clash, so this is only for plain cargo.
fn windows_icon() {
    println!("cargo:rerun-if-changed=icons/suvea.ico");
    println!("cargo:rerun-if-env-changed=DIOXUS_PRODUCT_NAME");
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if !windows || env::var_os("DIOXUS_PRODUCT_NAME").is_some() {
        return;
    }
    winresource::WindowsResource::new()
        .set_icon_with_id("icons/suvea.ico", "32512")
        .set("ProductName", "Süvea")
        .set("FileDescription", "Süvea")
        .compile()
        .expect("Windows icon");
}

/// dx 0.7.10 has no setting for the Android icon. It writes its Android
/// project before it starts cargo and packs it afterwards, so the icon files
/// are added in between. Their names differ from dx's own `ic_launcher`.
fn android_icon() {
    println!("cargo:rerun-if-changed=android/icon-res");
    println!("cargo:rerun-if-env-changed=WRY_ANDROID_KOTLIN_FILES_OUT_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    let Some(kotlin) = env::var_os("WRY_ANDROID_KOTLIN_FILES_OUT_DIR") else {
        return;
    };
    // .../app/src/main/kotlin/dev/dioxus/main -> .../app/src/main/res
    let kotlin = PathBuf::from(kotlin);
    let main = kotlin
        .ancestors()
        .find(|p| p.ends_with("src/main"))
        .expect("dx's Android project has a src/main folder");
    let res = main.join("res");
    copy_dir(Path::new("android/icon-res"), &res);
    // Copy again if dx's folder was deleted.
    let copied = res.join("drawable/suvea_launcher_foreground.xml");
    println!("cargo:rerun-if-changed={}", copied.display());
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create icon folder");
    for entry in fs::read_dir(from).expect("read icon folder") {
        let entry = entry.expect("icon folder entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy icon file");
        }
    }
}

/// `(id, path)` of every subject, sorted by id.
fn learn_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .map(|path| (path.file_stem().unwrap().to_str().unwrap().to_string(), path))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no Learn subjects in {}", dir.display());
    files
}

fn learn_list(files: &[(String, PathBuf)]) -> String {
    let rows: String = files
        .iter()
        .map(|(id, path)| format!("    ({id:?}, include_str!({:?})),\n", path.to_str().unwrap()))
        .collect();
    format!("static LEARN_SUBJECT_JSON: &[(&str, &str)] = &[\n{rows}];\n")
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Locale-aware lowercasing so Turkish `I` becomes `ı` and `İ` becomes `i`
/// (Rust's default `str::to_lowercase` produces `i` and `i\u{0307}`).
fn lowercase_for(code: &str, word: &str) -> String {
    if code == "tr" {
        let mut out = String::with_capacity(word.len());
        for c in word.chars() {
            match c {
                'I' => out.push('ı'),
                'İ' => out.push('i'),
                _ => out.extend(c.to_lowercase()),
            }
        }
        out
    } else {
        word.to_lowercase()
    }
}

/// One word per line, lower case, with `-` at each break point.
fn hyphens(code: &str, lang: Lang, checked: &str, texts: &[Value]) -> String {
    let mut words: BTreeMap<String, String> = BTreeMap::new();
    for text in texts {
        collect_words(code, lang, text, &mut words);
    }
    for entry in checked.lines().map(str::trim) {
        if !entry.is_empty() && !entry.starts_with('#') {
            words.insert(entry.replace('-', ""), entry.to_string());
        }
    }
    words
        .into_values()
        .filter(|entry| entry.contains('-'))
        .map(|entry| entry + "\n")
        .collect()
}

/// Merge any syllable shorter than `min` chars into a neighbor so no orphan
/// single letter is left between break points (e.g. Russian `анти-ко-а-гу-лянты`).
fn merge_short_parts(parts: Vec<&str>, min: usize) -> String {
    let mut merged: Vec<String> = Vec::with_capacity(parts.len());
    for part in parts {
        if merged.last().is_some_and(|p| p.chars().count() < min) {
            merged.last_mut().unwrap().push_str(part);
        } else if part.chars().count() < min && !merged.is_empty() {
            merged.last_mut().unwrap().push_str(part);
        } else {
            merged.push(part.to_string());
        }
    }
    merged.join("-")
}

fn collect_words(code: &str, lang: Lang, value: &Value, words: &mut BTreeMap<String, String>) {
    match value {
        Value::String(text) => {
            for word in text.split(|c: char| !c.is_alphabetic()) {
                if word.chars().count() >= MIN_LETTERS {
                    let word = lowercase_for(code, word);
                    // Skip words that don't keep pure alphabetic chars or hit non-dictionary script.
                    if code == "ru" && !word.chars().all(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
                        continue;
                    }
                    if code != "ru" && word.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
                        continue;
                    }
                    let raw: Vec<&str> = hyphenate_bounded(&word, lang, 3, 3).collect();
                    let broken = if code == "de" {
                        raw.join("-")
                    } else {
                        merge_short_parts(raw, 2)
                    };
                    words.insert(word, broken);
                }
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| collect_words(code, lang, item, words)),
        Value::Object(fields) => fields
            .values()
            .for_each(|field| collect_words(code, lang, field, words)),
        _ => {}
    }
}
