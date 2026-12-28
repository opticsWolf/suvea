//! Read-only SQLite cache, rebuilt from the CRDT source of truth.
//!
//! The entries document is authoritative but awkward to query: no SQL, no indexes
//! by date range. A calendar screen needs "what did I log last month" and
//! "the last 3 period starts" fast, so we keep a `rusqlite` (`bundled`) cache
//! purely for *reads*.
//!
//! The cache is NEVER written directly by the app. It is rebuilt wholesale from
//! the CRDT via [`Cache::rebuild`], which keeps a single source of truth and
//! sidesteps the hard part of conflict resolution entirely.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use rusqlite::{params, Connection};

use crate::model::{DayLog, Flow};
use crate::symptom::Symptom;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS day_log (
    date             TEXT PRIMARY KEY,
    bleeding         INTEGER NOT NULL,
    flow             INTEGER NOT NULL,
    symptoms         TEXT NOT NULL,
    mood             TEXT NOT NULL,
    notes            TEXT NOT NULL,
    extra            TEXT NOT NULL,
    predicted        INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    updated_at_nanos INTEGER NOT NULL
);
"#;

/// Errors returned by the cache layer.
#[derive(Debug)]
pub enum CacheError {
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CacheError::Sqlite(e) => write!(f, "cache database error: {e}"),
            CacheError::Json(e) => write!(f, "cache serialization error: {e}"),
        }
    }
}

impl std::error::Error for CacheError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CacheError::Sqlite(e) => Some(e),
            CacheError::Json(e) => Some(e),
        }
    }
}

impl From<rusqlite::Error> for CacheError {
    fn from(e: rusqlite::Error) -> Self {
        CacheError::Sqlite(e)
    }
}

impl From<serde_json::Error> for CacheError {
    fn from(e: serde_json::Error) -> Self {
        CacheError::Json(e)
    }
}

/// A read-only SQLite cache of [`DayLog`] rows, rebuilt from the CRDT.
pub struct Cache {
    conn: Connection,
}

impl Cache {
    /// Open (create if needed) a cache at `path` and ensure the schema exists.
    /// Pass `":memory:"` for an ephemeral cache (used in tests).
    pub fn open<P: AsRef<std::path::Path>>(path: P) -> Result<Self, CacheError> {
        let conn = Connection::open(path)?;
        // Overwrite deleted rows, so that they do not stay readable in the file.
        // Keep temporary data in memory instead of in files beside the cache.
        conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA temp_store = MEMORY;")?;
        conn.execute(SCHEMA, params![])?;
        Ok(Cache { conn })
    }

    /// Replace every cached row with `logs`. Runs inside one transaction so a
    /// crash mid-rebuild never leaves a half-populated calendar.
    pub fn rebuild(&mut self, logs: &[DayLog]) -> Result<(), CacheError> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM day_log", params![])?;
        for l in logs {
            tx.execute(
                "INSERT INTO day_log \
                 (date, bleeding, flow, symptoms, mood, notes, extra, predicted, updated_at, updated_at_nanos) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    l.date.format("%Y-%m-%d").to_string(),
                    l.bleeding as i64,
                    l.flow as i64,
                    serde_json::to_string(&l.symptoms)?,
                    l.mood.clone(),
                    l.notes.clone(),
                    serde_json::to_string(&l.extra)?,
                    l.predicted as i64,
                    l.updated_at.and_utc().timestamp(),
                    l.updated_at.and_utc().timestamp_subsec_nanos() as i64,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// All cached logs, oldest first.
    pub fn all_days(&self) -> Result<Vec<DayLog>, CacheError> {
        let mut stmt = self.conn.prepare(
            "SELECT date, bleeding, flow, symptoms, mood, notes, extra, predicted, \
             updated_at, updated_at_nanos \
             FROM day_log ORDER BY date ASC",
        )?;
        let rows = stmt.query_map([], row_to_log)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Cached logs whose `date` is within `[start, end]` inclusive, oldest first.
    pub fn days_in_range(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<DayLog>, CacheError> {
        let mut stmt = self.conn.prepare(
            "SELECT date, bleeding, flow, symptoms, mood, notes, extra, predicted, \
             updated_at, updated_at_nanos \
             FROM day_log WHERE date >= ?1 AND date <= ?2 ORDER BY date ASC",
        )?;
        let rows = stmt.query_map(
            params![start.format("%Y-%m-%d").to_string(), end.format("%Y-%m-%d").to_string()],
            row_to_log,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}


fn row_to_log(row: &rusqlite::Row) -> rusqlite::Result<DayLog> {
    let date_str: String = row.get(0)?;
    let date = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d")
        .unwrap_or(NaiveDate::MIN);
    let bleeding = row.get::<_, i64>(1)?.ne(&0);
    let flow = Flow::from_i64(row.get::<_, i64>(2)?);
    let symptoms_json: String = row.get(3)?;
    let symptoms = parse_symptoms(&symptoms_json);
    let mood: String = row.get(4)?;
    let notes: String = row.get(5)?;
    let extra_json: String = row.get(6)?;
    let extra = parse_extra(&extra_json);
    let predicted = row.get::<_, i64>(7)?.ne(&0);
    let updated_at = from_timestamps(row.get::<_, i64>(8)?, row.get::<_, i64>(9)?);
    Ok(DayLog {
        date,
        bleeding,
        flow,
        symptoms,
        mood,
        notes,
        extra,
        predicted,
        updated_at,
        run: Some(0),
    })
}

fn parse_symptoms(s: &str) -> Vec<Symptom> {
    let ids: Vec<String> = serde_json::from_str(s).unwrap_or_default();
    ids.iter().filter_map(|id| Symptom::from_id(id)).collect()
}

fn parse_extra(s: &str) -> BTreeMap<String, serde_json::Value> {
    serde_json::from_str(s).unwrap_or_default()
}

/// Best-effort seconds/nanos -> NaiveDateTime. `MIN` if either is bogus.
fn from_timestamps(secs: i64, nanos: i64) -> NaiveDateTime {
    match DateTime::from_timestamp(secs, nanos as u32) {
        Some(dt) => dt.naive_utc(),
        None => NaiveDateTime::MIN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DayLog;

    fn updated_at() -> NaiveDateTime {
        // A time with sub-second precision, to prove the cache keeps it exact.
        DateTime::from_timestamp(1_700_000_000, 123_456_789).unwrap().naive_utc()
    }

    fn sample() -> Vec<DayLog> {
        let mut a = DayLog::new(NaiveDate::from_ymd_opt(2024, 1, 5).unwrap(), updated_at());
        a.bleeding = true;
        a.flow = Flow::Moderate;
        a.symptoms = vec![Symptom::Cramps, Symptom::Fatigue];
        a.mood = "anxious".into();
        a.notes = "cramps all day".into();
        a.set_attr("bbt", serde_json::json!(36.7));
        a.predicted = false;

        let mut b = DayLog::new(NaiveDate::from_ymd_opt(2024, 1, 10).unwrap(), updated_at());
        b.predicted = true; // a calendar-filled day, no user input

        vec![a, b]
    }

    #[test]
    fn empty_cache_reads_back_empty() {
        let cache = Cache::open(":memory:").unwrap();
        assert!(cache.all_days().unwrap().is_empty());
    }

    #[test]
    fn temporary_data_stays_in_memory() {
        let cache = Cache::open(":memory:").unwrap();
        let pragma = |name: &str| -> i64 {
            cache.conn.pragma_query_value(None, name, |row| row.get(0)).unwrap()
        };
        // 2 is SQLite's number for MEMORY.
        assert_eq!(pragma("temp_store"), 2);
        assert_eq!(pragma("secure_delete"), 1);
    }

    #[test]
    fn rebuild_roundtrips_every_field() {
        let mut cache = Cache::open(":memory:").unwrap();
        cache.rebuild(&sample()).unwrap();
        let got = cache.all_days().unwrap();
        assert_eq!(got, sample());
    }

    #[test]
    fn rebuild_replaces_previous_rows() {
        let mut cache = Cache::open(":memory:").unwrap();
        cache.rebuild(&sample()).unwrap();
        cache.rebuild(&sample()[..1]).unwrap();
        let got = cache.all_days().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].date, NaiveDate::from_ymd_opt(2024, 1, 5).unwrap());
    }

    #[test]
    fn days_in_range_filters_and_orders() {
        let mut cache = Cache::open(":memory:").unwrap();
        cache.rebuild(&sample()).unwrap();
        let got = cache
            .days_in_range(
                NaiveDate::from_ymd_opt(2024, 1, 6).unwrap(),
                NaiveDate::from_ymd_opt(2024, 1, 11).unwrap(),
            )
            .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].date, NaiveDate::from_ymd_opt(2024, 1, 10).unwrap());
    }

    #[test]
    fn keeps_nanosecond_precision() {
        let mut cache = Cache::open(":memory:").unwrap();
        cache.rebuild(&sample()).unwrap();
        let got = cache.all_days().unwrap();
        assert_eq!(got[0].updated_at, updated_at());
    }
}
