//! The entries as they are saved and synced: [`EntryDoc`], the app's
//! **source of truth**, and the mapping to and from [`DayLog`].
//!
//! - It holds only the *current* value of every field, each with a [`Stamp`].
//!   There is no edit history: an overwritten or deleted text is gone from the
//!   document at once, and so from the file and from what other devices get.
//! - Two documents merge field by field and the newer stamp wins. Edits to
//!   different days, or to different fields of one day, all survive. Merging
//!   gives the same result in any order and any number of times.
//! - Deleting a day drops its fields and leaves a mark with the date, so that
//!   another device does not bring the day back. The mark goes too, as soon as
//!   nobody needs it ([`EntryDoc::forget_deleted`],
//!   [`EntryDoc::forget_deleted_known_to`]).
//!
//! No I/O and no networking here: [`snapshot`] gives the bytes that the store
//! encrypts and that the Iroh transport carries between paired devices.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::contact::Contact;
use crate::model::{DayLog, Flow};
use crate::symptom::Symptom;
use crate::predictions::Typical;
use crate::pregnancy::Pause;
use crate::purpose::{Aim, Purpose};

/// Format of [`snapshot`]. Bytes with another number are refused.
const VERSION: u32 = 1;
/// No real document gets near this; it keeps damaged bytes from using up the
/// counter.
const MAX_CLOCK: u64 = 1 << 53;

/// The bytes are not a readable document.
#[derive(Debug)]
pub struct SyncError(String);

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "entries document: {}", self.0)
    }
}

impl std::error::Error for SyncError {}

impl From<serde_json::Error> for SyncError {
    fn from(e: serde_json::Error) -> Self {
        // Category and position only: the full message can quote an entry.
        SyncError(format!("{:?} at {}:{}", e.classify(), e.line(), e.column()))
    }
}

/// When a value was written: a counter that is always higher than everything
/// the writing device had seen, then the device's number to order two values
/// written at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Stamp(u64, u32);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Field(Stamp, Value);

impl Field {
    /// Newer wins. The text comparison only matters if two devices ever share
    /// a number; it keeps the result the same on both.
    fn merge(&mut self, other: Field) {
        if other.0 > self.0 || (other.0 == self.0 && other.1.to_string() > self.1.to_string()) {
            *self = other;
        }
    }
}

type Fields = BTreeMap<String, Field>;

fn merge_fields(mine: &mut Fields, theirs: Fields) {
    for (key, field) in theirs {
        match mine.get_mut(&key) {
            Some(current) => current.merge(field),
            None => {
                mine.insert(key, field);
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Day {
    /// Everything up to this stamp was deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deleted: Option<Stamp>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    fields: Fields,
}

impl Day {
    fn merge(&mut self, other: Day) {
        self.deleted = self.deleted.max(other.deleted);
        merge_fields(&mut self.fields, other.fields);
        if let Some(deleted) = self.deleted {
            self.fields.retain(|_, field| field.0 > deleted);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    version: u32,
    clock: u64,
    days: BTreeMap<NaiveDate, Day>,
    /// Settings that are as private as the entries: usual lengths, purpose,
    /// medical contacts.
    about: Fields,
}

/// All entries of one person, on one device. See the module description.
#[derive(Debug, Clone)]
pub struct EntryDoc {
    state: State,
    /// Tells this device's writes from others with the same counter. New for
    /// every opened document and never saved on its own; copies made with
    /// `clone` keep it.
    device: u32,
}

impl Default for EntryDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl EntryDoc {
    pub fn new() -> Self {
        Self {
            state: State {
                version: VERSION,
                clock: 0,
                days: BTreeMap::new(),
                about: Fields::new(),
            },
            device: rand::random(),
        }
    }

    fn stamp(&mut self) -> Stamp {
        self.state.clock += 1;
        Stamp(self.state.clock, self.device)
    }

    /// Whether both hold the same entries, deletions and stamps.
    pub fn same_content(&self, other: &EntryDoc) -> bool {
        self.state.days == other.state.days && self.state.about == other.state.about
    }

    /// Forget which days were deleted. For a device without paired devices:
    /// nobody could bring those days back.
    pub fn forget_deleted(&mut self) {
        self.forget_deleted_if(|_, _| true);
    }

    /// Forget the deleted days that `peer` has dropped too. Only right while
    /// `peer` is the only paired device.
    pub fn forget_deleted_known_to(&mut self, peer: &EntryDoc) {
        self.forget_deleted_if(|date, deleted| {
            peer.state
                .days
                .get(date)
                .map_or(true, |day| day.fields.values().all(|field| field.0 > deleted))
        });
    }

    fn forget_deleted_if(&mut self, known: impl Fn(&NaiveDate, Stamp) -> bool) {
        self.state.days.retain(|date, day| {
            if day.deleted.is_some_and(|deleted| known(date, deleted)) {
                day.deleted = None;
            }
            day.deleted.is_some() || !day.fields.is_empty()
        });
    }
}

// ---------------------------------------------------------------------------
// Write
// ---------------------------------------------------------------------------

/// Insert or replace a day's log. Only fields that change get a new stamp, so
/// an edit on another device to a different field of the same day survives.
pub fn upsert_log(doc: &mut EntryDoc, log: &DayLog) {
    let at = log.updated_at.and_utc();
    let stamp = doc.stamp();
    let day = doc.state.days.entry(log.date).or_default();
    // A field that was never set reads as its empty value and needs no entry.
    for (key, value, empty) in [
        ("bleeding", json!(log.bleeding), json!(false)),
        ("flow", json!(log.flow as i64), json!(0)),
        ("mood", json!(log.mood), json!("")),
        ("notes", json!(log.notes), json!("")),
        ("predicted", json!(log.predicted), json!(false)),
        ("symptoms", json!(log.symptoms), json!([])),
        ("extra", json!(log.extra), json!({})),
        // Seconds and nanoseconds, so that the time comes back exactly.
        ("updated_at", json!([at.timestamp(), at.timestamp_subsec_nanos()]), Value::Null),
    ] {
        if day.fields.get(key).map_or(&empty, |field| &field.1) != &value {
            day.fields.insert(key.to_string(), Field(stamp, value));
        }
    }
}

/// Remove a day with everything in it. Does nothing for a day without a log.
pub fn delete_log(doc: &mut EntryDoc, date: NaiveDate) {
    if doc.state.days.get(&date).is_some_and(|day| !day.fields.is_empty()) {
        let deleted = Some(doc.stamp());
        doc.state.days.insert(date, Day { deleted, fields: Fields::new() });
    }
}

/// Key of a [`Pause`], followed by its first day.
const PAUSE: &str = "pause:";
/// Key of a [`Contact`], followed by its id.
const CONTACT: &str = "contact:";

/// Store the lengths the user named; `None` removes one.
pub fn set_typical(doc: &mut EntryDoc, typical: &Typical) {
    set_about(doc, [("cycle", json!(typical.cycle_days)), ("period", json!(typical.period_days))]);
}

/// Store the purpose. It is one value with its date, so that two devices never
/// mix them.
pub fn set_aim(doc: &mut EntryDoc, aim: &Aim) {
    let value = if *aim == Aim::default() { Value::Null } else { json!(aim) };
    set_about(doc, [("aim", value)]);
}

/// Store times without cycles, each on its own, so that two devices that add
/// one keep both.
pub fn add_pauses(doc: &mut EntryDoc, pauses: &[Pause]) {
    for pause in pauses {
        set_about(doc, [(&format!("{PAUSE}{}", pause.from), json!(pause.until))]);
    }
}

/// Store a medical contact, in place of the one with the same id.
pub fn set_contact(doc: &mut EntryDoc, contact: &Contact) {
    set_about(doc, [(&format!("{CONTACT}{}", contact.id), json!(contact))]);
}

/// Remove a medical contact. Only its random id stays, so that another device
/// does not bring it back.
pub fn delete_contact(doc: &mut EntryDoc, id: &str) {
    set_about(doc, [(&format!("{CONTACT}{id}"), Value::Null)]);
}

fn set_about<const N: usize>(doc: &mut EntryDoc, values: [(&str, Value); N]) {
    let stamp = doc.stamp();
    for (key, value) in values {
        if doc.state.about.get(key).map_or(&Value::Null, |field| &field.1) != &value {
            doc.state.about.insert(key.to_string(), Field(stamp, value));
        }
    }
}

// ---------------------------------------------------------------------------
// Read
// ---------------------------------------------------------------------------

/// The lengths the user named.
pub fn typical_from_doc(doc: &EntryDoc) -> Typical {
    let days = |key: &str| {
        let value = &doc.state.about.get(key)?.1;
        value.as_u64().and_then(|days| u32::try_from(days).ok())
    };
    Typical { cycle_days: days("cycle"), period_days: days("period") }.checked()
}

/// The purpose; following the cycle if none was chosen, or one that this
/// version does not know.
pub fn aim_from_doc(doc: &EntryDoc) -> Aim {
    let aim = doc.state.about.get("aim").and_then(|field| Aim::deserialize(&field.1).ok());
    aim.filter(|aim| aim.purpose != Purpose::Pregnant || aim.pregnant().is_some()).unwrap_or_default()
}

/// Times without cycles, oldest first.
pub fn pauses_from_doc(doc: &EntryDoc) -> Vec<Pause> {
    doc.state
        .about
        .iter()
        .filter_map(|(key, field)| {
            let from = key.strip_prefix(PAUSE)?.parse().ok()?;
            let until = NaiveDate::deserialize(&field.1).ok()?;
            (until > from).then_some(Pause { from, until })
        })
        .collect()
}

/// Medical contacts by name.
pub fn contacts_from_doc(doc: &EntryDoc) -> Vec<Contact> {
    let mut contacts: Vec<Contact> = doc
        .state
        .about
        .iter()
        .filter(|(key, _)| key.starts_with(CONTACT))
        .filter_map(|(key, field)| {
            let contact = Contact::deserialize(&field.1).ok()?;
            (key.strip_prefix(CONTACT) == Some(&contact.id)).then_some(contact)
        })
        .collect();
    contacts.sort_by_cached_key(|contact| contact.name.to_lowercase());
    contacts
}

/// All logged days, oldest first.
pub fn logs_from_doc(doc: &EntryDoc) -> Vec<DayLog> {
    doc.state
        .days
        .iter()
        .filter(|(_, day)| !day.fields.is_empty())
        .map(|(&date, day)| {
            let value = |key: &str| day.fields.get(key).map_or(&Value::Null, |field| &field.1);
            let text = |key: &str| value(key).as_str().unwrap_or_default().to_string();
            let time = |index: usize| value("updated_at").get(index).and_then(Value::as_i64);
            DayLog {
                date,
                bleeding: value("bleeding").as_bool().unwrap_or_default(),
                flow: Flow::from_i64(value("flow").as_i64().unwrap_or_default()),
                mood: text("mood"),
                notes: text("notes"),
                predicted: value("predicted").as_bool().unwrap_or_default(),
                symptoms: value("symptoms")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|id| Symptom::from_id(id.as_str()?))
                    .collect(),
                extra: value("extra")
                    .as_object()
                    .map(|map| map.clone().into_iter().collect())
                    .unwrap_or_default(),
                updated_at: time(0)
                    .zip(time(1))
                    .and_then(|(s, n)| DateTime::from_timestamp(s, u32::try_from(n).ok()?))
                    .map_or(NaiveDateTime::MIN, |at| at.naive_utc()),
                run: Some(0),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Bytes
// ---------------------------------------------------------------------------

/// The whole document as bytes, for the file and for paired devices.
pub fn snapshot(doc: &EntryDoc) -> Result<Vec<u8>, SyncError> {
    Ok(serde_json::to_vec(&doc.state)?)
}

/// Read a document written by [`snapshot`].
pub fn load_snapshot(bytes: &[u8]) -> Result<EntryDoc, SyncError> {
    let mut state: State = serde_json::from_slice(bytes)?;
    if state.version != VERSION {
        return Err(SyncError(format!("unknown version {}", state.version)));
    }
    // The next stamp must be higher than every stamp in the document.
    let days = state.days.values();
    let highest = days
        .flat_map(|day| day.deleted.into_iter().chain(day.fields.values().map(|field| field.0)))
        .chain(state.about.values().map(|field| field.0))
        .map(|stamp| stamp.0)
        .fold(state.clock, u64::max);
    if highest > MAX_CLOCK {
        return Err(SyncError("counter out of range".into()));
    }
    state.clock = highest;
    Ok(EntryDoc { state, ..EntryDoc::new() })
}

/// Take over everything newer from `peer`.
pub fn merge(doc: &mut EntryDoc, peer: EntryDoc) {
    doc.state.clock = doc.state.clock.max(peer.state.clock);
    for (date, day) in peer.state.days {
        doc.state.days.entry(date).or_default().merge(day);
    }
    merge_fields(&mut doc.state.about, peer.state.about);
}

/// Current time in UTC, for stamping new logs.
pub fn now() -> NaiveDateTime {
    Utc::now().naive_utc()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::purpose::Method;
    use proptest::prelude::*;

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn day(date: NaiveDate, mood: &str, flow: Flow, bleeding: bool) -> DayLog {
        let mut log = DayLog::new(date, now());
        log.mood = mood.to_string();
        log.flow = flow;
        log.bleeding = bleeding;
        log
    }

    fn doc_with(logs: &[DayLog]) -> EntryDoc {
        let mut doc = EntryDoc::new();
        for log in logs {
            upsert_log(&mut doc, log);
        }
        doc
    }

    /// Send all of `from` to `to`, as a sync does.
    fn send(from: &EntryDoc, to: &mut EntryDoc) {
        merge(to, load_snapshot(&snapshot(from).unwrap()).unwrap());
    }

    fn contains(doc: &EntryDoc, text: &str) -> bool {
        String::from_utf8(snapshot(doc).unwrap()).unwrap().contains(text)
    }

    #[test]
    fn upsert_then_read_roundtrips() {
        let mut log = day(ymd(2025, 1, 10), "great", Flow::Moderate, true);
        log.symptoms = vec![Symptom::Cramps, Symptom::Fatigue];
        log.set_attr("bbt", json!(36.6));
        log.notes = "Größe \"quoted\" 🌙\n".into();
        let doc = doc_with(&[log.clone()]);
        assert_eq!(logs_from_doc(&doc), [log.clone()]);
        let loaded = load_snapshot(&snapshot(&doc).unwrap()).unwrap();
        assert_eq!(logs_from_doc(&loaded), [log]);
        assert!(loaded.same_content(&doc));
    }

    #[test]
    fn contacts_sync_one_by_one_and_leave_nothing_behind() {
        let contact = |name: &str| Contact { name: name.into(), phone: "030 1234".into(), ..Contact::new() };
        let (mut a, mut b) = (EntryDoc::new(), EntryDoc::new());
        let (midwife, clinic) = (contact("midwife"), contact("Clinic"));
        set_contact(&mut a, &midwife);
        set_contact(&mut b, &clinic);
        send(&a, &mut b);
        assert_eq!(contacts_from_doc(&b), [clinic.clone(), midwife.clone()]);
        delete_contact(&mut b, &midwife.id);
        send(&a, &mut b);
        send(&b, &mut a);
        assert_eq!(contacts_from_doc(&a), [clinic]);
        assert!(!contains(&a, "midwife"));
    }

    #[test]
    fn a_blank_day_is_still_a_logged_day() {
        let log = DayLog::new(ymd(2025, 1, 10), now());
        assert_eq!(logs_from_doc(&doc_with(&[log.clone()])), [log]);
    }

    #[test]
    fn overwritten_and_deleted_texts_are_gone_from_the_bytes() {
        let d = ymd(2025, 1, 10);
        let mut log = day(d, "", Flow::None, false);
        log.notes = "FIRST_NOTE".into();
        let mut a = doc_with(&[log.clone()]);
        let mut b = EntryDoc::new();
        send(&a, &mut b);

        log.notes = "SECOND_NOTE".into();
        upsert_log(&mut a, &log);
        assert!(!contains(&a, "FIRST_NOTE"));
        delete_log(&mut a, d);
        assert!(!contains(&a, "SECOND_NOTE") && logs_from_doc(&a).is_empty());

        // The other device drops its copy, and does not bring it back.
        assert!(contains(&b, "FIRST_NOTE"));
        send(&b, &mut a);
        assert!(logs_from_doc(&a).is_empty() && !contains(&a, "FIRST_NOTE"));
        send(&a, &mut b);
        assert!(logs_from_doc(&b).is_empty() && !contains(&b, "FIRST_NOTE"));
    }

    #[test]
    fn a_day_logged_again_after_deleting_reaches_the_other_device() {
        let d = ymd(2025, 1, 10);
        let mut a = doc_with(&[day(d, "old", Flow::Heavy, true)]);
        let mut b = EntryDoc::new();
        send(&a, &mut b);
        delete_log(&mut a, d);
        upsert_log(&mut a, &day(d, "new", Flow::None, false));
        send(&a, &mut b);
        let log = &logs_from_doc(&b)[0];
        // Nothing of the deleted entry shows through.
        assert_eq!((log.mood.as_str(), log.flow, log.bleeding), ("new", Flow::None, false));
    }

    #[test]
    fn deletion_marks_go_when_the_only_paired_device_dropped_the_day_too() {
        let d = ymd(2025, 1, 10);
        let mut a = doc_with(&[day(d, "x", Flow::Light, true)]);
        let mut b = EntryDoc::new();
        send(&a, &mut b);
        delete_log(&mut a, d);

        // B still has the day: the mark has to stay.
        a.forget_deleted_known_to(&b);
        assert!(contains(&a, "2025-01-10"));
        send(&a, &mut b);
        a.forget_deleted_known_to(&b);
        assert!(!contains(&a, "2025-01-10"));
        b.forget_deleted_known_to(&a);
        assert!(!contains(&b, "2025-01-10"));

        // A new entry on that day still wins over a mark kept elsewhere.
        let mut c = doc_with(&[]);
        let mut old = doc_with(&[day(d, "x", Flow::Light, true)]);
        delete_log(&mut old, d);
        send(&old, &mut c);
        send(&c, &mut a);
        a.forget_deleted();
        upsert_log(&mut a, &day(d, "again", Flow::Light, true));
        send(&c, &mut a);
        assert_eq!(logs_from_doc(&a)[0].mood, "again");
        send(&a, &mut c);
        assert_eq!(logs_from_doc(&c)[0].mood, "again");
    }

    #[test]
    fn named_lengths_travel_with_the_entries_and_can_be_removed() {
        let mut a = EntryDoc::new();
        assert_eq!(typical_from_doc(&a), Typical::default());
        let named = Typical { cycle_days: Some(31), period_days: Some(6) };
        set_typical(&mut a, &named);
        let mut b = EntryDoc::new();
        send(&a, &mut b);
        assert_eq!(typical_from_doc(&b), named);
        assert!(logs_from_doc(&b).is_empty());
        let shorter = Typical { cycle_days: None, period_days: Some(6) };
        set_typical(&mut b, &shorter);
        assert_eq!(typical_from_doc(&b), shorter);
        send(&b, &mut a);
        assert_eq!(typical_from_doc(&a), shorter);
    }

    #[test]
    fn the_purpose_travels_with_the_entries() {
        let aim = Aim::default().switched(Purpose::Conceive, ymd(2026, 3, 1), None);
        let mut a = EntryDoc::new();
        assert_eq!(aim_from_doc(&a), Aim::default());
        let mut pill = Aim::default().switched(Purpose::Prevent, ymd(2026, 3, 1), None);
        pill.prevention = pill.prevention.with_method(Method::Pill, ymd(2025, 1, 1));
        pill.prevention.remind = false;
        set_aim(&mut a, &pill);
        assert_eq!(aim_from_doc(&a), pill);
        set_aim(&mut a, &aim);
        let mut b = EntryDoc::new();
        send(&a, &mut b);
        assert_eq!(aim_from_doc(&b), aim);
        set_aim(&mut b, &Aim::default());
        send(&b, &mut a);
        assert_eq!(aim_from_doc(&a), Aim::default());
        // After a pregnancy the time without a period stays, whatever the purpose.
        let ended = Aim::default().switched(Purpose::Pregnant, ymd(2026, 3, 1), None).ended(ymd(2026, 4, 1));
        set_aim(&mut a, &ended);
        assert_eq!(aim_from_doc(&a), ended);
        // From a newer version.
        a.state.about.insert("aim".into(), Field(Stamp(9, 9), json!({"purpose": "other"})));
        assert_eq!(aim_from_doc(&a), Aim::default());
    }

    #[test]
    fn times_without_cycles_from_two_devices_are_both_kept() {
        let pause = |y, m| Pause { from: ymd(y, m, 1), until: ymd(y, m + 6, 1) };
        let (mut a, mut b) = (EntryDoc::new(), EntryDoc::new());
        add_pauses(&mut a, &[pause(2025, 1)]);
        add_pauses(&mut b, &[pause(2023, 1)]);
        send(&a, &mut b);
        assert_eq!(pauses_from_doc(&b), [pause(2023, 1), pause(2025, 1)]);
        assert_eq!(typical_from_doc(&b), Typical::default());
        b.state.about.insert("pause:2024-01-01".into(), Field(Stamp(9, 9), json!("2023-01-01")));
        b.state.about.insert("pause:x".into(), Field(Stamp(9, 9), json!(3)));
        assert_eq!(pauses_from_doc(&b).len(), 2, "damaged ones are left out");
    }

    #[test]
    fn read_is_sorted_by_date() {
        let (a, b, c) = (ymd(2025, 3, 1), ymd(2025, 1, 1), ymd(2025, 2, 1));
        let doc = doc_with(&[a, b, c].map(|d| day(d, "", Flow::Light, false)));
        let dates: Vec<_> = logs_from_doc(&doc).iter().map(|l| l.date).collect();
        assert_eq!(dates, [b, c, a]);
    }

    #[test]
    fn edits_to_different_days_and_fields_all_survive() {
        let (jan, feb) = (ymd(2025, 1, 10), ymd(2025, 2, 10));
        let base = day(jan, "", Flow::None, false);
        let mut a = doc_with(&[base.clone()]);
        let mut b = EntryDoc::new();
        send(&a, &mut b);
        // Both devices offline: one changes the mood, the other the flow.
        upsert_log(&mut a, &DayLog { mood: "from-a".into(), ..base.clone() });
        upsert_log(&mut b, &DayLog { flow: Flow::Heavy, ..base });
        upsert_log(&mut b, &day(feb, "from-b", Flow::Light, true));
        send(&a, &mut b);
        send(&b, &mut a);
        for doc in [&a, &b] {
            let logs = logs_from_doc(doc);
            assert_eq!(logs.len(), 2);
            assert_eq!((logs[0].mood.as_str(), logs[0].flow), ("from-a", Flow::Heavy));
            assert_eq!(logs[1].mood, "from-b");
        }
        assert!(a.same_content(&b));
    }

    #[test]
    fn unreadable_bytes_are_refused_without_quoting_them() {
        assert!(load_snapshot(b"").is_err());
        assert!(load_snapshot(b"not a document").is_err());
        let doc = doc_with(&[day(ymd(2025, 1, 10), "SECRET", Flow::Light, true)]);
        let text = String::from_utf8(snapshot(&doc).unwrap()).unwrap();
        assert!(load_snapshot(text.replace("\"version\":1", "\"version\":2").as_bytes()).is_err());
        assert!(load_snapshot(text.replace("\"clock\":1", "\"clock\":99999999999999999").as_bytes()).is_err());
        let broken = text.replace("\"clock\":1", "\"clock\":\"SECRET\"");
        assert!(!load_snapshot(broken.as_bytes()).unwrap_err().to_string().contains("SECRET"));
    }

    proptest! {
        /// Three devices make random edits and sync at random. Afterwards all
        /// agree, whatever the order.
        #[test]
        fn devices_always_end_up_with_the_same_entries(
            steps in prop::collection::vec((0usize..3, 0usize..3, 0u32..4, 0u8..6), 1..60)
        ) {
            let mut docs = [EntryDoc::new(), EntryDoc::new(), EntryDoc::new()];
            for (i, (who, other, date, action)) in steps.into_iter().enumerate() {
                let date = ymd(2025, 1, 1 + date);
                match action {
                    0 => delete_log(&mut docs[who], date),
                    1 | 2 => {
                        let from = docs[other].clone();
                        send(&from, &mut docs[who]);
                    }
                    _ => {
                        let mut log = logs_from_doc(&docs[who])
                            .into_iter()
                            .find(|l| l.date == date)
                            .unwrap_or_else(|| DayLog::new(date, now()));
                        if action == 3 { log.mood = format!("m{i}") } else { log.notes = format!("n{i}") }
                        upsert_log(&mut docs[who], &log);
                    }
                }
            }
            let orders = [[0, 1, 2], [2, 1, 0], [1, 2, 0]].map(|order| {
                let mut all = EntryDoc::new();
                for i in order {
                    send(&docs[i], &mut all);
                    send(&docs[i], &mut all);
                }
                all
            });
            prop_assert!(orders[0].same_content(&orders[1]) && orders[1].same_content(&orders[2]));
        }
    }
}
