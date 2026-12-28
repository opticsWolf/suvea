//! Localization shim (file-based).
//!
//! Translations live in `../i18n/<lang>.json` (see `docs/03-ui-ux.md`). All
//! supported languages are listed once in [`SUPPORTED_LOCALES`]. The resolver
//! keeps stable keys, per-locale dictionaries, falls back to English, then to
//! the key itself.
use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate, NaiveDateTime, Weekday};

/// Metadata for one supported language (single source of truth).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocaleInfo {
    /// BCP 47 short code (`en`, `de`, `it`, `es`, `fr`, `tr`, `ru`).
    pub code: &'static str,
    /// Name of the language in the language itself.
    pub native_name: &'static str,
    /// Whether decimal numbers use a comma instead of a period.
    pub decimal_comma: bool,
    /// Whether day-of-month numbers carry a trailing period (`30. Dez.`).
    pub day_dot: bool,
}

/// Every shipped language, in display order.
pub const SUPPORTED_LOCALES: &[LocaleInfo] = &[
    LocaleInfo { code: "en", native_name: "English", decimal_comma: false, day_dot: false },
    LocaleInfo { code: "de", native_name: "Deutsch", decimal_comma: true, day_dot: true },
    LocaleInfo { code: "it", native_name: "Italiano", decimal_comma: true, day_dot: false },
    LocaleInfo { code: "es", native_name: "Español", decimal_comma: true, day_dot: false },
    LocaleInfo { code: "fr", native_name: "Français", decimal_comma: true, day_dot: false },
    LocaleInfo { code: "tr", native_name: "Türkçe", decimal_comma: true, day_dot: false },
    LocaleInfo { code: "ru", native_name: "Русский", decimal_comma: true, day_dot: false },
];

/// Languages planned next, as code and own name. They are only announced: one
/// moves to [`SUPPORTED_LOCALES`] once its texts exist.
pub const PLANNED_LOCALES: &[(&str, &str)] = &[
    ("pt", "Português"),
    ("el", "Ελληνικά"),
    ("pl", "Polski"),
    ("hu", "Magyar"),
    ("da", "Dansk"),
    ("nb", "Norsk"),
    ("fi", "Suomi"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh", "中文"),
];

/// Supported locale codes.
#[allow(dead_code)]
pub const LOCALES: &[&str] = &["en", "de", "it", "es", "fr", "tr", "ru"];

/// Metadata for `code`, if it is a supported locale.
pub fn locale_info(code: &str) -> Option<&'static LocaleInfo> {
    SUPPORTED_LOCALES.iter().find(|info| info.code == code)
}

/// True when `code` is one of [`SUPPORTED_LOCALES`].
#[allow(dead_code)]
pub fn is_supported_locale(code: &str) -> bool {
    locale_info(code).is_some()
}

/// Normalize a locale code to a supported static code, falling back to `"en"`.
pub fn normalize_locale(code: &str) -> &'static str {
    locale_info(code).map(|info| info.code).unwrap_or("en")
}

/// Plural category used for count-dependent strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluralForm {
    One,
    Few,
    Many,
}

/// CLDR plural category for an integer count `n` in `locale`.
///
/// Russian uses three forms:
/// - `One`:  1, 21, 31, … (`n % 10 == 1 && n % 100 != 11`)
/// - `Few`:  2–4, 22–24, … (`2..=4` mod 10, excluding `12..=14` mod 100)
/// - `Many`: 0, 5–20, 25–30, …
///
/// All other supported languages use `One` for `1` and `Many` otherwise
/// (Turkish keeps the noun singular for every number in its JSON).
pub fn plural_form(locale: &str, n: u64) -> PluralForm {
    if locale == "ru" {
        let mod10 = n % 10;
        let mod100 = n % 100;
        if mod10 == 1 && mod100 != 11 {
            PluralForm::One
        } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
            PluralForm::Few
        } else {
            PluralForm::Many
        }
    } else if n == 1 {
        PluralForm::One
    } else {
        PluralForm::Many
    }
}

/// Pick the localized string for `n` when `one_exact` has no `{n}` placeholder
/// (used for `n == 1`) and `one_n` carries `{n}` (used for Russian `21, 31, …`).
pub fn t_plural_count(
    locale: &str,
    one_exact: &str,
    one_n: &str,
    few: &str,
    many: &str,
    n: u64,
) -> String {
    match plural_form(locale, n) {
        PluralForm::One if n == 1 => t(locale, one_exact).replace("{n}", &n.to_string()),
        PluralForm::One => t(locale, one_n).replace("{n}", &n.to_string()),
        PluralForm::Few => t(locale, few).replace("{n}", &n.to_string()),
        PluralForm::Many => t(locale, many).replace("{n}", &n.to_string()),
    }
}

/// Pick the localized string for `n` when `one_key` is only valid for `n == 1`
/// (e.g. "tomorrow" for 1 day ahead) or when `n` is bounded below 21.
pub fn t_plural_small(
    locale: &str,
    one_key: &str,
    few_key: &str,
    many_key: &str,
    n: u64,
) -> String {
    match plural_form(locale, n) {
        PluralForm::One if n == 1 => t(locale, one_key),
        PluralForm::Few => t(locale, few_key).replace("{n}", &n.to_string()),
        _ => t(locale, many_key).replace("{n}", &n.to_string()),
    }
}

/// All translation dictionaries, keyed by locale. Built once, then immutable.
fn dictionaries() -> &'static HashMap<String, HashMap<String, String>> {
    static DICTS: OnceLock<HashMap<String, HashMap<String, String>>> = OnceLock::new();
    DICTS.get_or_init(|| {
        let mut map = HashMap::new();
        for (locale, json) in [
            ("en", include_str!("../i18n/en.json")),
            ("de", include_str!("../i18n/de.json")),
            ("it", include_str!("../i18n/it.json")),
            ("es", include_str!("../i18n/es.json")),
            ("fr", include_str!("../i18n/fr.json")),
            ("tr", include_str!("../i18n/tr.json")),
            ("ru", include_str!("../i18n/ru.json")),
        ] {
            if json.is_empty() {
                continue;
            }
            if let Ok(parsed) = serde_json::from_str::<HashMap<String, String>>(json) {
                map.insert(locale.to_string(), parsed);
            }
        }
        map
    })
}

/// All translated UI string values for `locale` (used by coverage tests).
#[cfg(test)]
pub(crate) fn all_values_for(locale: &str) -> impl Iterator<Item = &'static str> {
    dictionaries()
        .get(locale)
        .into_iter()
        .flat_map(|d| d.values().map(String::as_str))
}

/// Translate `key` in `locale`, falling back to English, then to the key.
///
/// Stable across locales so the calendar, menu, and every other view can call
/// `t(locale, key)` without caring how translations are stored.
pub fn t(locale: &str, key: &str) -> String {
    let dicts = dictionaries();
    if let Some(v) = dicts.get(locale).and_then(|d| d.get(key)) {
        return v.clone();
    }
    if let Some(v) = dicts.get("en").and_then(|d| d.get(key)) {
        return v.clone();
    }
    key.to_string()
}

/// i18n key for a short weekday name (e.g. `Wed` / `Mi.`).
fn short_weekday_key(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => "date.wd.mon",
        Weekday::Tue => "date.wd.tue",
        Weekday::Wed => "date.wd.wed",
        Weekday::Thu => "date.wd.thu",
        Weekday::Fri => "date.wd.fri",
        Weekday::Sat => "date.wd.sat",
        Weekday::Sun => "date.wd.sun",
    }
}

/// i18n key for a short month name (e.g. `Dec` / `Dez.`).
pub(crate) fn short_month_key(m: u32) -> &'static str {
    match m {
        1 => "date.mon.jan",
        2 => "date.mon.feb",
        3 => "date.mon.mar",
        4 => "date.mon.apr",
        5 => "date.mon.may",
        6 => "date.mon.jun",
        7 => "date.mon.jul",
        8 => "date.mon.aug",
        9 => "date.mon.sep",
        10 => "date.mon.oct",
        11 => "date.mon.nov",
        12 => "date.mon.dec",
        _ => "date.mon.jan",
    }
}

/// Short, locale-aware date for visible UI: `Wed 30 Dec` / `Mi. 30. Dez.` /
/// `30 Ara Çar` / `Ср, 30 дек`, with the year appended only when it is not the
/// current year. Storage filenames, data and exports stay ISO (`YYYY-MM-DD`).
pub fn format_date(locale: &str, date: NaiveDate, today: NaiveDate) -> String {
    let info = locale_info(locale).unwrap_or(&SUPPORTED_LOCALES[0]);
    let wd = t(info.code, short_weekday_key(date.weekday()));
    let month = t(info.code, short_month_key(date.month()));
    let day_suffix = if info.day_dot { "." } else { "" };
    let year = if date.year() == today.year() {
        String::new()
    } else {
        format!(" {}", date.year())
    };
    match info.code {
        "tr" => format!("{}{day_suffix} {month}{year} {wd}", date.day()),
        "ru" => format!("{wd}, {}{day_suffix} {month}{year}", date.day()),
        _ => format!("{wd} {}{day_suffix} {month}{year}", date.day()),
    }
}

/// Date with its year and without the weekday, for paper: `30 Dec 2026` /
/// `30. Dez. 2026`.
pub fn format_day(locale: &str, date: NaiveDate) -> String {
    let info = locale_info(locale).unwrap_or(&SUPPORTED_LOCALES[0]);
    let dot = if info.day_dot { "." } else { "" };
    format!("{}{dot} {} {}", date.day(), t(info.code, short_month_key(date.month())), date.year())
}

/// Localized decimal number (comma in de/it/es/fr/tr/ru): `28.5` / `28,5`.
pub fn format_decimal(locale: &str, value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let info = locale_info(locale).unwrap_or(&SUPPORTED_LOCALES[0]);
    if info.decimal_comma {
        text.replace('.', ",")
    } else {
        text
    }
}

/// Short date range without weekdays: `9. bis 14. Jan. 2027`. Month and year
/// are only repeated where they differ, and this year is not named.
pub fn format_range(locale: &str, start: NaiveDate, end: NaiveDate, today: NaiveDate) -> String {
    let info = locale_info(locale).unwrap_or(&SUPPORTED_LOCALES[0]);
    let dot = if info.day_dot { "." } else { "" };
    let same_year = start.year() == end.year();
    let same_month = same_year && start.month() == end.month();
    let part = |d: NaiveDate, month: bool, year: bool| {
        let mut text = format!("{}{dot}", d.day());
        if month {
            text = format!("{text} {}", t(info.code, short_month_key(d.month())));
        }
        if year && d.year() != today.year() {
            text = format!("{text} {}", d.year());
        }
        text
    };
    let first = part(start, !same_month, !same_year);
    let last = part(end, true, true);
    match info.code {
        // "9 ila 14" and "9 до 14" read like a sentence cut short.
        "tr" | "ru" if same_month => format!("{first}–{last}"),
        "tr" | "ru" => format!("{first} – {last}"),
        _ => format!("{first} {} {last}", t(info.code, "range.to")),
    }
}

/// Singular/plural day unit for a numeric count (`1 day` / `2 days` /
/// `1 Tag` / `2 Tage` / `1 день` / `2 дня` / `5 дней`).
///
/// In Russian, fractional values (e.g. `28,5`) take the genitive singular (`дня`).
pub fn day_unit(locale: &str, count: f64) -> String {
    if count >= 0.0 && (count - count.round()).abs() < 1e-9 {
        let n = count.round() as u64;
        match plural_form(locale, n) {
            PluralForm::One => t(locale, "forecast.day_one"),
            PluralForm::Few => t(locale, "forecast.day_few"),
            PluralForm::Many => t(locale, "forecast.days"),
        }
    } else if locale == "ru" {
        t(locale, "forecast.day_few")
    } else {
        t(locale, "forecast.days")
    }
}

/// Format a stored `YYYY-MM-DD HH:MM` sync timestamp for visible UI as a
/// short local date; unparseable values pass through unchanged.
pub fn format_timestamp(locale: &str, raw: &str, today: NaiveDate) -> String {
    match NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M") {
        Ok(dt) => format_date(locale, dt.date(), today),
        Err(_) => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_ranges_name_month_and_year_only_once() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let today = d(2026, 12, 26);
        let next_year = |loc| format_range(loc, d(2027, 1, 9), d(2027, 1, 14), today);
        assert_eq!(next_year("de"), "9. bis 14. Jan. 2027");
        assert_eq!(next_year("en"), "9 to 14 Jan 2027");
        assert_eq!(next_year("it"), "9 a 14 Gen 2027");
        assert_eq!(next_year("es"), "9 a 14 Ene 2027");
        assert_eq!(next_year("fr"), "9 au 14 Janv. 2027");
        assert_eq!(next_year("ru"), "9–14 янв 2027");
        assert_eq!(next_year("tr"), "9–14 Oca 2027");
        let de = |a, b| format_range("de", a, b, today);
        assert_eq!(de(d(2026, 12, 3), d(2026, 12, 6)), "3. bis 6. Dez.");
        assert_eq!(de(d(2026, 11, 28), d(2026, 12, 2)), "28. Nov. bis 2. Dez.");
        assert_eq!(de(d(2026, 12, 30), d(2027, 1, 4)), "30. Dez. bis 4. Jan. 2027");
        assert_eq!(de(d(2027, 1, 28), d(2027, 2, 2)), "28. Jan. bis 2. Feb. 2027");
    }

    /// A mistyped key would show up on screen as its raw name (`cal.mon_short.10`).
    /// Keys built at run time (`format!`) are not covered.
    #[test]
    fn every_literal_text_key_exists() {
        fn visit(dir: &std::path::Path, check: &mut dyn FnMut(&std::path::Path, &str)) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(&path, check);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    check(&path, &std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        let en: HashMap<String, String> =
            serde_json::from_str(include_str!("../i18n/en.json")).unwrap();
        let mut seen = 0;
        let mut missing = Vec::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        visit(&src, &mut |path, text| {
            // Inside rsx strings the quotes around the key are escaped.
            let text = text.replace("\\\"", "\"");
            for call in text.split(" t(&").chain(text.split("{t(&")).chain(text.split("(t(&")).skip(1) {
                let Some((_, rest)) = call.split_once(", ") else { continue };
                let Some(key) = rest.strip_prefix('"').and_then(|r| r.split('"').next()) else {
                    continue;
                };
                seen += 1;
                if !en.contains_key(key) {
                    missing.push(format!("{}: {key}", path.display()));
                }
            }
        });
        assert!(seen > 200, "the scan found only {seen} keys");
        assert!(missing.is_empty(), "unknown text keys: {missing:#?}");
    }

    fn placeholders(s: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(start) = rest.find('{') {
            rest = &rest[start..];
            if let Some(end) = rest.find('}') {
                let token = &rest[..=end];
                if token.len() > 2 && token[1..end].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.push(token);
                }
                rest = &rest[end + 1..];
            } else {
                break;
            }
        }
        out.sort();
        out
    }

    #[test]
    fn all_languages_have_exact_key_and_placeholder_parity() {
        let dicts = dictionaries();
        let en = dicts.get("en").expect("en dictionary missing");
        let mut en_keys: Vec<_> = en.keys().cloned().collect();
        en_keys.sort();
        assert_eq!(SUPPORTED_LOCALES.len(), 7);
        assert_eq!(LOCALES.len(), 7);
        assert!(!LOCALES.contains(&"pt"));

        for info in SUPPORTED_LOCALES {
            let loc = info.code;
            let dict = dicts.get(loc).unwrap_or_else(|| panic!("missing dictionary {loc}"));
            let mut keys: Vec<_> = dict.keys().cloned().collect();
            keys.sort();
            assert_eq!(keys, en_keys, "key set mismatch for {loc}");
            for (k, ev) in en {
                assert!(!ev.trim().is_empty(), "empty EN value for {k}");
                let lv = dict.get(k).unwrap_or_else(|| panic!("missing {loc} key {k}"));
                assert!(!lv.trim().is_empty(), "empty {loc} value for {k}");
                assert_eq!(
                    placeholders(lv),
                    placeholders(ev),
                    "placeholder mismatch for {loc}.{k}: {lv:?} vs {ev:?}"
                );
            }
        }
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn visible_dates_are_short_and_local_with_year_only_when_needed() {
        let d = date(2026, 12, 30); // Wednesday
        let same_year = date(2026, 12, 25);
        assert_eq!(format_date("en", d, same_year), "Wed 30 Dec");
        assert_eq!(format_date("de", d, same_year), "Mi. 30. Dez.");
        assert_eq!(format_date("it", d, same_year), "Mer 30 Dic");
        assert_eq!(format_date("es", d, same_year), "Mié 30 Dic");
        assert_eq!(format_date("fr", d, same_year), "Mer 30 Déc.");
        assert_eq!(format_date("tr", d, same_year), "30 Ara Çar");
        assert_eq!(format_date("ru", d, same_year), "Ср, 30 дек");
        let next_year = date(2027, 1, 1);
        assert_eq!(format_date("en", d, next_year), "Wed 30 Dec 2026");
        assert_eq!(format_date("de", d, next_year), "Mi. 30. Dez. 2026");
        assert_eq!(format_date("tr", d, next_year), "30 Ara 2026 Çar");
        assert_eq!(format_date("ru", d, next_year), "Ср, 30 дек 2026");
        assert_eq!(
            format_timestamp("en", "2025-01-01 12:00", same_year),
            "Wed 1 Jan 2025"
        );
        assert_eq!(
            format_timestamp("de", "not a timestamp", same_year),
            "not a timestamp"
        );
    }

    #[test]
    fn decimals_and_ranges_are_formatted_per_language() {
        assert_eq!(format_decimal("en", 28.5, 1), "28.5");
        for loc in ["de", "it", "es", "fr", "tr", "ru"] {
            assert_eq!(format_decimal(loc, 28.5, 1), "28,5", "{loc}");
        }
    }

    #[test]
    fn day_unit_handles_singular_plural_and_russian_three_forms() {
        assert_eq!(day_unit("en", 1.0), "day");
        assert_eq!(day_unit("en", 2.0), "days");
        assert_eq!(day_unit("de", 1.0), "Tag");
        assert_eq!(day_unit("de", 2.0), "Tage");
        assert_eq!(day_unit("tr", 1.0), "gün");
        assert_eq!(day_unit("tr", 5.0), "gün");
        for (n, expected) in [
            (1.0, "день"),
            (2.0, "дня"),
            (5.0, "дней"),
            (11.0, "дней"),
            (12.0, "дней"),
            (14.0, "дней"),
            (21.0, "день"),
            (22.0, "дня"),
            (25.0, "дней"),
            (28.5, "дня"),
        ] {
            assert_eq!(day_unit("ru", n), expected, "n={n}");
        }
    }

    #[test]
    fn russian_plural_sentences_handle_1_2_5_11_21_22_25() {
        let cases = [
            (1u64, "Задержка 1 день", "Попробуй снова через 1 секунду.", "Менструация примерно через 1 день"),
            (2, "Задержка 2 дня", "Попробуй снова через 2 секунды.", "Менструация примерно через 2 дня"),
            (5, "Задержка 5 дней", "Попробуй снова через 5 секунд.", "Менструация примерно через 5 дней"),
            (11, "Задержка 11 дней", "Попробуй снова через 11 секунд.", "Менструация примерно через 11 дней"),
            (21, "Задержка 21 день", "Попробуй снова через 21 секунду.", "Менструация примерно через 21 день"),
            (22, "Задержка 22 дня", "Попробуй снова через 22 секунды.", "Менструация примерно через 22 дня"),
            (25, "Задержка 25 дней", "Попробуй снова через 25 секунд.", "Менструация примерно через 25 дней"),
        ];
        for (n, late, retry, about) in cases {
            assert_eq!(
                t_plural_count("ru", "forecast.late_one", "forecast.late_one_n", "forecast.late_few", "forecast.late", n),
                late,
                "late n={n}"
            );
            assert_eq!(
                t_plural_count("ru", "lock.retry_after_one", "lock.retry_after_one_n", "lock.retry_after_few", "lock.retry_after", n),
                retry,
                "retry n={n}"
            );
            assert_eq!(
                t_plural_count("ru", "today.period_about_one_n", "today.period_about_one_n", "today.period_about_few", "today.period_about", n),
                about,
                "about n={n}"
            );
        }
    }

    #[test]
    fn footer_sync_and_privacy_texts_describe_pairing_and_removal() {
        assert_eq!(
            t("en", "footer.local"),
            "Your entries stay on your devices. No cloud storage."
        );
        assert_eq!(
            t("de", "footer.local"),
            "Deine Einträge bleiben auf deinen Geräten. Kein Cloud-Speicher."
        );
        let en_sync = t("en", "sync.hint");
        assert!(en_sync.contains("one-time code or QR code"));
        assert!(en_sync.contains("open and unlocked"));
        let de_sync = t("de", "sync.hint");
        assert!(de_sync.contains("Einmalcode oder QR-Code"));
        assert!(de_sync.contains("geöffnet und entsperrt"));

        let en_relay = t("en", "sync.relay_note");
        assert!(en_relay.contains("the other device is paired with"));
        let de_relay = t("de", "sync.relay_note");
        assert!(de_relay.contains("mit denen das andere Gerät gekoppelt ist"));

        let en_scan_note = t("en", "sync.pair.scan_note");
        assert!(en_scan_note.contains("Show code"));
        assert!(!en_scan_note.contains("Android"));
        let de_scan_note = t("de", "sync.pair.scan_note");
        assert!(de_scan_note.contains("Code anzeigen"));
        assert!(!de_scan_note.contains("Android"));
        assert!(!t("en", "sync.remove.failed").is_empty());
        assert!(!t("de", "sync.remove.failed").is_empty());
    }

    #[test]
    fn german_wording_uses_zuverlaessigkeit_eisprung_and_no_loggen() {
        let de: HashMap<String, String> =
            serde_json::from_str(include_str!("../i18n/de.json")).unwrap();
        for (key, value) in &de {
            for forbidden in ["Vertrauen", "Ovulation", "Logge", "geloggt", "Bluten", "Sicherheit"] {
                assert!(
                    !value.contains(forbidden),
                    "German key {key} still contains {forbidden:?}: {value}"
                );
            }
        }
        assert_eq!(t("de", "confidence"), "Zuverlässigkeit");
        assert_eq!(t("de", "confidence.high"), "Hohe Zuverlässigkeit");
        assert_eq!(t("de", "confidence.medium"), "Mittlere Zuverlässigkeit");
        assert_eq!(t("de", "confidence.low"), "Geringe Zuverlässigkeit");
        assert_eq!(t("de", "ovulation"), "Eisprung");
        assert_eq!(t("de", "add.day"), "Heute eintragen");
        assert!(t("de", "forecast.why.medium").contains("Zuverlässigkeit"));
        assert!(!t("de", "forecast.why.medium").contains("Vertrauen"));
        // Confidence reasons no longer repeat the card's heading prefix.
        for key in [
            "forecast.why.high",
            "forecast.why.medium",
            "forecast.why.medium_one",
            "forecast.why.irregular",
            "forecast.why.cold",
        ] {
            let en_reason = t("en", key);
            assert!(
                !en_reason.starts_with("High confidence")
                    && !en_reason.starts_with("Medium confidence")
                    && !en_reason.starts_with("Low confidence"),
                "English reason {key} still repeats the confidence prefix: {en_reason}"
            );
            let de_reason = t("de", key);
            assert!(
                !de_reason.starts_with("Hohe")
                    && !de_reason.starts_with("Mittlere")
                    && !de_reason.starts_with("Geringe"),
                "German reason {key} still repeats the confidence prefix: {de_reason}"
            );
        }
    }

    #[test]
    fn appearance_labels_and_dark_switch_texts_exist_in_both_locales() {
        assert_eq!(t("en", "menu.theme"), "Appearance");
        assert_eq!(t("de", "menu.theme"), "Darstellung");
        for key in ["theme.aurora", "theme.bloom", "theme.midnight"] {
            assert!(!t("en", key).is_empty());
            assert!(!t("de", key).is_empty());
        }
        assert_eq!(t("en", "theme.aurora"), "Aurora");
        assert_eq!(t("de", "theme.aurora"), "Aurora");
        assert_eq!(t("en", "theme.bloom"), "Bloom");
        assert_eq!(t("de", "theme.bloom"), "Bloom");
        assert_eq!(t("en", "theme.midnight"), "Midnight");
        assert_eq!(t("de", "theme.midnight"), "Midnight");
        assert_eq!(
            t("en", "appearance.use_midnight_dark"),
            "Use Midnight when the device is dark"
        );
        assert_eq!(
            t("de", "appearance.use_midnight_dark"),
            "Midnight verwenden, wenn das Gerät dunkel ist"
        );
    }

    #[test]
    fn fallback_to_english_then_key() {
        assert_eq!(t("en", "app.title"), "Süvea");
        assert_eq!(t("de", "app.title"), "Süvea");
        assert_eq!(t("fr", "nav.home"), "Accueil");
        assert_eq!(t("pt", "nav.home"), "Home"); // unsupported locale -> en
        assert_eq!(t("xx", "totally.missing"), "totally.missing"); // -> key
        assert_eq!(normalize_locale("pt"), "en");
        assert_eq!(normalize_locale("xx"), "en");
        for info in crate::i18n::SUPPORTED_LOCALES {
            assert_eq!(normalize_locale(info.code), info.code);
        }
    }
}
