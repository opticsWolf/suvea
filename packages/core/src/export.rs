//! Export to JSON and Excel, and reading both back in.
//!
//! Excel is written with `rust_xlsxwriter` and read with `calamine` (pure Rust,
//! **zero native dependencies**), so it builds cleanly on all three targets. The
//! bytes can then be handed to [`crate::traits::Sharer`] to share, or written to
//! disk. Both formats hold the same, so nothing is lost on the way back.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use calamine::{Data, Reader, Xlsx};
use chrono::{NaiveDate, NaiveDateTime, Utc};
use rust_xlsxwriter::{Workbook, Worksheet, XlsxError};
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde::{Deserialize, Serialize};

use crate::contact::Contact;
use crate::model::DayLog;
use crate::predictions::Typical;
use crate::pregnancy::Pause;
use crate::purpose::Aim;

/// The columns of the first Excel sheet. One more follows for each key in
/// [`DayLog::extra`], named like the key.
const COLUMNS: [&str; 8] =
    ["date", "bleeding", "flow", "mood", "notes", "symptoms", "predicted", "updated_at"];
/// Marks a key in [`DayLog::extra`] that is called like one of the [`COLUMNS`].
const EXTRA_PREFIX: &str = "extra.";
const DAYS_SHEET: &str = "Days";
const SETTINGS_SHEET: &str = "Settings";

/// Errors produced by export and import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// JSON (de)serialization failed.
    Json(String),
    /// Excel encoding or decoding failed.
    Xlsx(String),
}

/// A self-contained snapshot of logged days, ready to serialize.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportBundle {
    /// App name.
    pub app: String,
    /// App version at export time.
    pub version: String,
    /// When the export was produced (UTC).
    pub exported_at: NaiveDateTime,
    /// The logged days.
    pub days: Vec<DayLog>,
    /// Cycle and period length the user named.
    #[serde(default)]
    pub typical: Typical,
    /// What the app is used for.
    #[serde(default)]
    pub aim: Aim,
    /// Times without cycles, around earlier pregnancies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pauses: Vec<Pause>,
    /// Medical contacts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<Contact>,
}

impl ExportBundle {
    /// Build a bundle for the given days, stamping app + timestamp.
    pub fn new(
        days: Vec<DayLog>,
        typical: Typical,
        aim: Aim,
        pauses: Vec<Pause>,
        contacts: Vec<Contact>,
    ) -> Self {
        Self {
            app: env!("CARGO_PKG_NAME").to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at: Utc::now().naive_utc(),
            days,
            typical,
            aim,
            pauses,
            contacts,
        }
    }

    /// Pretty-printed JSON.
    pub fn to_json(&self) -> Result<String, ExportError> {
        serde_json::to_string_pretty(self).map_err(|e| ExportError::Json(e.to_string()))
    }

    /// Parse a bundle back from [`to_json`](Self::to_json) output (file
    /// import). Unknown trailing fields are tolerated by serde's default
    /// behaviour only insofar as the struct allows; a wrong shape errors.
    pub fn from_json(text: &str) -> Result<Self, ExportError> {
        serde_json::from_str(text).map_err(|e| ExportError::Json(e.to_string()))
    }

    /// Read an exported file: Excel is a ZIP archive, everything else is JSON.
    pub fn from_file(bytes: &[u8]) -> Result<Self, ExportError> {
        if bytes.starts_with(b"PK") {
            return Self::from_excel_bytes(bytes);
        }
        let text = std::str::from_utf8(bytes).map_err(|e| ExportError::Json(e.to_string()))?;
        Self::from_json(text.trim_start_matches('\u{feff}'))
    }

    /// Excel workbook bytes (a .xlsx ZIP archive).
    pub fn to_excel_bytes(&self) -> Result<Vec<u8>, ExportError> {
        self.write_excel().map_err(|e| ExportError::Xlsx(e.to_string()))
    }

    fn write_excel(&self) -> Result<Vec<u8>, XlsxError> {
        let mut workbook = Workbook::new();
        let sheet = workbook.add_worksheet().set_name(DAYS_SHEET)?;
        sheet.set_column_width(0, 12)?.set_column_width(4, 40)?.set_column_width(5, 30)?;
        sheet.set_freeze_panes(1, 0)?;

        let extra: Vec<&String> =
            self.days.iter().flat_map(|day| day.extra.keys()).collect::<BTreeSet<_>>().into_iter().collect();
        for (column, name) in (0..).zip(COLUMNS) {
            sheet.write_string(0, column, name)?;
        }
        let extra_columns = (COLUMNS.len() as u16..).zip(extra);
        for (column, key) in extra_columns.clone() {
            if COLUMNS.contains(&key.as_str()) || key.starts_with(EXTRA_PREFIX) {
                sheet.write_string(0, column, format!("{EXTRA_PREFIX}{key}"))?;
            } else {
                sheet.write_string(0, column, key)?;
            }
        }
        for (row, day) in (1..).zip(&self.days) {
            let symptoms: Vec<&str> = day.symptoms.iter().map(|s| s.id()).collect();
            sheet.write_string(row, 0, day.date.to_string())?;
            sheet.write_boolean(row, 1, day.bleeding)?;
            sheet.write_string(row, 2, format!("{:?}", day.flow))?;
            sheet.write_string(row, 3, &day.mood)?;
            sheet.write_string(row, 4, &day.notes)?;
            sheet.write_string(row, 5, symptoms.join(", "))?;
            sheet.write_boolean(row, 6, day.predicted)?;
            sheet.write_string(row, 7, format!("{:?}", day.updated_at))?;
            for (column, key) in extra_columns.clone() {
                if let Some(value) = day.extra.get(key) {
                    write_value(sheet, row, column, value)?;
                }
            }
        }

        let sheet = workbook.add_worksheet().set_name(SETTINGS_SHEET)?;
        let as_json = |value: serde_json::Result<String>| value.unwrap_or_default();
        for (row, (name, value)) in (0..).zip([
            ("app", self.app.clone()),
            ("version", self.version.clone()),
            ("exported_at", format!("{:?}", self.exported_at)),
            ("typical", as_json(serde_json::to_string(&self.typical))),
            ("aim", as_json(serde_json::to_string(&self.aim))),
            ("pauses", as_json(serde_json::to_string(&self.pauses))),
            ("contacts", as_json(serde_json::to_string(&self.contacts))),
        ]) {
            sheet.write_string(row, 0, name)?;
            sheet.write_string(row, 1, value)?;
        }
        workbook.save_to_buffer()
    }

    /// Parse a bundle back from [`to_excel_bytes`](Self::to_excel_bytes)
    /// output, also after it was saved again in a spreadsheet program. What
    /// cannot be understood is an error, so that nothing is left out silently.
    pub fn from_excel_bytes(bytes: &[u8]) -> Result<Self, ExportError> {
        let fail = |what: &str| ExportError::Xlsx(what.to_string());
        let mut book: Xlsx<_> =
            Xlsx::new(Cursor::new(bytes)).map_err(|e| ExportError::Xlsx(e.to_string()))?;
        let days = book.worksheet_range(DAYS_SHEET).map_err(|e| ExportError::Xlsx(e.to_string()))?;
        let mut rows = days.rows();
        let names: Vec<String> =
            rows.next().ok_or_else(|| fail("no columns"))?.iter().map(cell_text).collect();
        for name in ["date", "bleeding", "flow"] {
            if !names.iter().any(|n| n == name) {
                return Err(fail(name));
            }
        }
        let mut bundle = Self::new(Vec::new(), Typical::default(), Aim::default(), Vec::new(), Vec::new());
        for row in rows {
            if row.iter().all(|cell| cell_text(cell).is_empty()) {
                continue;
            }
            bundle.days.push(read_day(&names, row).ok_or_else(|| fail("day"))?);
        }

        let settings = book.worksheet_range(SETTINGS_SHEET).map_err(|e| ExportError::Xlsx(e.to_string()))?;
        for row in settings.rows() {
            let (Some(name), Some(value)) = (row.first(), row.get(1)) else { continue };
            let value = cell_text(value);
            match cell_text(name).as_str() {
                "app" => bundle.app = value,
                "version" => bundle.version = value,
                "exported_at" => bundle.exported_at = from_name(&value).ok_or_else(|| fail("exported_at"))?,
                "typical" => bundle.typical = from_text(&value)?,
                "aim" => bundle.aim = from_text(&value)?,
                "pauses" => bundle.pauses = from_text(&value)?,
                "contacts" => bundle.contacts = from_text(&value)?,
                _ => {}
            }
        }
        Ok(bundle)
    }
}

fn write_value(sheet: &mut Worksheet, row: u32, column: u16, value: &Value) -> Result<(), XlsxError> {
    match value {
        Value::Bool(yes) => sheet.write_boolean(row, column, *yes)?,
        Value::String(text) => sheet.write_string(row, column, text)?,
        Value::Number(number) if number.as_f64().is_some() => {
            sheet.write_number(row, column, number.as_f64().unwrap_or_default())?
        }
        other => sheet.write_string(row, column, other.to_string())?,
    };
    Ok(())
}

fn from_text<T: DeserializeOwned>(json: &str) -> Result<T, ExportError> {
    serde_json::from_str(json).map_err(|e| ExportError::Xlsx(e.to_string()))
}

/// A value that is a plain text in JSON, such as a date or a [`crate::model::Flow`].
fn from_name<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(Value::String(text.to_string())).ok()
}

fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn cell_yes(cell: &Data) -> Option<bool> {
    match cell {
        Data::Bool(yes) => Some(*yes),
        other => match cell_text(other).to_lowercase().as_str() {
            "true" => Some(true),
            "false" | "" => Some(false),
            _ => None,
        },
    }
}

/// Spreadsheet programs turn a retyped date into days since 30 December 1899.
fn cell_date(cell: &Data) -> Option<NaiveDate> {
    let days = match cell {
        Data::DateTime(date) => date.as_f64(),
        Data::DateTimeIso(text) => return text.get(..10)?.parse().ok(),
        other => return cell_text(other).trim().parse().ok(),
    };
    NaiveDate::from_ymd_opt(1899, 12, 30)?.checked_add_signed(chrono::Duration::try_days(days as i64)?)
}

fn cell_value(cell: &Data) -> Option<Value> {
    Some(match cell {
        Data::Empty => return None,
        Data::Bool(yes) => Value::Bool(*yes),
        Data::Int(number) => (*number).into(),
        Data::Float(number) if number.fract() == 0.0 && number.abs() < 1e15 => (*number as i64).into(),
        Data::Float(number) => (*number).into(),
        other => {
            let text = cell_text(other);
            match serde_json::from_str(&text) {
                Ok(value @ (Value::Array(_) | Value::Object(_))) => value,
                _ => Value::String(text),
            }
        }
    })
}

fn read_day(names: &[String], row: &[Data]) -> Option<DayLog> {
    let cells: BTreeMap<&str, &Data> = names.iter().map(String::as_str).zip(row).collect();
    let text = |name: &str| cells.get(name).map(|cell| cell_text(cell)).unwrap_or_default();
    let yes = |name: &str| cells.get(name).map_or(Some(false), |cell| cell_yes(cell));
    let updated_at = match text("updated_at") {
        empty if empty.is_empty() => Utc::now().naive_utc(),
        at => from_name(&at)?,
    };
    let mut day = DayLog::new(cell_date(cells.get("date")?)?, updated_at);
    day.bleeding = yes("bleeding")?;
    day.predicted = yes("predicted")?;
    day.mood = text("mood");
    day.notes = text("notes");
    let flow = text("flow");
    if !flow.is_empty() {
        day.flow = from_name(&flow)?;
    }
    for symptom in text("symptoms").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        day.symptoms.push(from_name(symptom)?);
    }
    for (name, cell) in cells {
        if name.is_empty() || COLUMNS.contains(&name) {
            continue;
        }
        if let Some(value) = cell_value(cell) {
            day.set_attr(name.strip_prefix(EXTRA_PREFIX).unwrap_or(name), value);
        }
    }
    Some(day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DayLog;
    use crate::purpose::Purpose;
    use chrono::{NaiveDate, Utc};

    fn sample() -> ExportBundle {
        let base = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let mut day = DayLog::new(base, Utc::now().naive_utc());
        day.bleeding = true;
        day.mood = "good".into();
        ExportBundle::new(vec![day], Typical { cycle_days: Some(30), period_days: None }, Aim::default().switched(Purpose::Conceive, base, None), vec![Pause { from: base, until: base + chrono::Duration::days(90) }], vec![Contact { name: "Praxis".into(), ..Contact::new() }])
    }

    #[test]
    fn json_round_trips() {
        let bundle = sample();
        let json = bundle.to_json().unwrap();
        let back: ExportBundle = serde_json::from_str(&json).unwrap();
        assert_eq!(back.days.len(), 1);
        assert_eq!(back.days[0].mood, "good");
        assert_eq!(back.typical.cycle_days, Some(30));
        assert_eq!(back.aim, bundle.aim);
        assert_eq!((back.pauses, back.contacts), (bundle.pauses, bundle.contacts));
        assert_eq!(back.app, env!("CARGO_PKG_NAME"));
    }

    #[test]
    fn from_json_rejects_garbage() {
        assert!(ExportBundle::from_json("{not json").is_err());
        assert!(ExportBundle::from_json("{\"days\": 42}").is_err());
    }

    #[test]
    fn excel_brings_everything_back() {
        use crate::model::Flow;
        use crate::symptom::{Group, Severity, Symptom};
        let mut bundle = sample();
        let first = bundle.days[0].date;
        let mut full = DayLog::new(first + chrono::Duration::days(1), Utc::now().naive_utc());
        full.bleeding = true;
        full.flow = Flow::VeryHeavy;
        full.symptoms = vec![Symptom::MoodSwings, Symptom::Headache, Symptom::PillOnTime];
        full.notes = "Zeile 1\n=1+1 \"Zitat\", später 🌙".into();
        full.set_severity(Group::Headache, Some(Severity::Severe));
        full.set_attr(crate::purpose::TEMPERATURE, serde_json::json!(36.65));
        full.set_attr("yes", true.into());
        full.set_attr("list", serde_json::json!([1, "a"]));
        full.set_attr("mood", "called like a column".into());
        full.set_attr("number as text", "36".into());
        bundle.days.push(full);
        bundle.days.push(DayLog::predicted(first + chrono::Duration::days(2), Utc::now().naive_utc()));

        let back = ExportBundle::from_file(&bundle.to_excel_bytes().unwrap()).unwrap();
        assert_eq!(back.days, bundle.days);
        assert_eq!((back.typical, back.aim, back.pauses), (bundle.typical, bundle.aim, bundle.pauses));
        assert_eq!(back.contacts, bundle.contacts);
        assert_eq!((back.app, back.version, back.exported_at), (bundle.app, bundle.version, bundle.exported_at));
    }

    #[test]
    fn excel_changed_by_hand_is_read_or_refused() {
        let write = |change: &dyn Fn(&mut Worksheet)| {
            let mut book = Workbook::new();
            let sheet = book.add_worksheet().set_name(DAYS_SHEET).unwrap();
            for (column, name) in (0..).zip(["date", "bleeding", "flow", "symptoms"]) {
                sheet.write_string(0, column, name).unwrap();
            }
            change(sheet);
            book.add_worksheet().set_name(SETTINGS_SHEET).unwrap();
            ExportBundle::from_file(&book.save_to_buffer().unwrap())
        };
        // A real date cell, a text instead of a yes/no cell, an empty row.
        let format = rust_xlsxwriter::Format::new().set_num_format("dd.mm.yyyy");
        let back = write(&|sheet| {
            sheet.write_number_with_format(1, 0, 46_000, &format).unwrap();
            sheet.write_string(1, 1, "TRUE").unwrap();
            sheet.write_string(3, 0, "2026-12-01").unwrap();
        })
        .unwrap();
        assert_eq!(back.days.iter().map(|d| (d.date.to_string(), d.bleeding)).collect::<Vec<_>>(),
            [("2025-12-09".to_string(), true), ("2026-12-01".to_string(), false)]);
        // Never leave out silently what is not understood.
        for (column, text) in [(0, "yesterday"), (1, "maybe"), (2, "Lots"), (3, "cramps, hunger")] {
            assert!(write(&|sheet| {
                sheet.write_string(1, 0, "2026-12-01").unwrap();
                sheet.write_string(1, column, text).unwrap();
            })
            .is_err(), "{text}");
        }
    }

    #[test]
    fn other_files_are_refused() {
        let mut other = Workbook::new();
        other.add_worksheet().write_string(0, 0, "shopping").unwrap();
        for bytes in [&b""[..], b"hello", b"PK\x03\x04broken", b"\xff\xfe\x00", &other.save_to_buffer().unwrap()] {
            assert!(ExportBundle::from_file(bytes).is_err());
        }
        let json = format!("\u{feff}{}", sample().to_json().unwrap());
        assert_eq!(ExportBundle::from_file(json.as_bytes()).unwrap().days.len(), 1);
    }

    #[test]
    fn excel_is_non_empty_and_well_formed() {
        let bundle = sample();
        let bytes = bundle.to_excel_bytes().unwrap();
        assert!(!bytes.is_empty());
        // XLSX is a ZIP: must start with the ZIP local-file header.
        assert_eq!(&bytes[0..2], b"PK");
        // Header row + 1 data row = 2 rows written.
        assert!(bytes.len() > 100);
    }
}
