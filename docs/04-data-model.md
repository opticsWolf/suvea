# 5. Data Model (`menstrual-core`)

← [Specification Index](README.md)

The data model has two layers: the in-memory Rust structs stored in the
entries document (`core::sync::EntryDoc`, the source of truth) and serialized
for export, and the `rusqlite` read-cache schema (`core::cache`) rebuilt from
`EntryDoc` for calendar queries.

Dates for logged days are stored as **local calendar dates** (`NaiveDate`,
`YYYY-MM-DD`), never UTC instants, so entries do not shift across midnight in
non-UTC timezones. Write timestamps (`updated_at`) use UTC.

## 5.1 Core structs (built)

Defined in `packages/core/src/model.rs`:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayLog {
    pub date: NaiveDate,
    pub bleeding: bool,
    pub flow: Flow, // None, Spotting, Light, Moderate, Heavy, VeryHeavy
    pub symptoms: Vec<Symptom>, // 10 named symptoms + Other
    pub mood: String, // "good", "okay", "neutral", "low", "sad", or ""
    pub notes: String,
    pub extra: BTreeMap<String, serde_json::Value>,
    pub predicted: bool,
    pub updated_at: NaiveDateTime, // UTC
    #[serde(skip)]
    pub run: Option<u32>, // computed on read by pregnancy::mark_runs
}
```

Additional settings that are as private as daily entries are stored, encrypted,
synced, and exported alongside `DayLog` (never in `svea_prefs.json`):

- **`Typical`** (`predictions.rs`): optional user-stated `cycle_days` (18 to
  60) and `period_days` (1 to 10), used until enough periods are logged.
- **`Aim`** (`purpose.rs`): selected `Purpose` (`Cycle`, `Prevent`, `Conceive`,
  `Pregnant`), contraception `Method` (14 options), renewal date, reminder time,
  `trying_since`, and active `Pregnancy` (`since`, `last_period`, `due`,
  `ended`, `paused_before`).
- **`Vec<Pause>`** (`pregnancy.rs`): date ranges (`from` to `until`) where
  bleeding is not counted as a period and cycle forecasts pause. Nothing is
  stored about how or why a pregnancy ended.

## 5.2 Fertility and contraception inputs

Goal-specific daily inputs live in `DayLog::extra` so calendar-only users do
not carry unused columns.

**Built today** (keys in `packages/core/src/purpose.rs`):

| Key in `extra` | Value | Used when |
|---|---|---|
| `pill` | `true` | Not getting pregnant (daily pill taken) |
| `sex` | `true` | Getting pregnant |
| `insemination` | `true` | Getting pregnant |
| `ovulation_test` | `"positive"` or `"negative"` | Getting pregnant |
| `pregnancy_test` | `"positive"` or `"negative"` | Getting pregnant |
| `mucus` | `"dry"`, `"sticky"`, `"creamy"`, or `"stretchy"` | Getting pregnant |
| `temperature` | number (°C) | Getting pregnant |

**Planned (not built yet, M2 to M5):** structured BBT validity and disturbance
flags (`bbt_valid`, `disturbance`), LH strip ratio readings (never storing
camera images), and wearable samples (`rhr`, `hrv_sdnn`, `skin_temp` from
HealthKit / Health Connect) for the symptothermal and Bayesian engines.

## 5.3 SQLite read-cache schema

**Built today** (`packages/core/src/cache.rs`):

```sql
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
```

The cache is rebuilt wholesale in a single transaction from `EntryDoc` and is
never written directly. On phones and whenever a passphrase is set, the cache
runs in memory (`:memory:`).

**Planned (not built yet, M2 to M4):** additional cache tables (`cycles`,
`daily_observations`, `lh_tests`, `wearable_samples`, `predictions`) will be
added alongside `day_log` when the symptothermal and Bayesian engines are
built.

## 5.4 Data minimization

No personally identifying columns (name, email, date of birth) exist in the
schema. Free-text `notes` is the only place a user can enter identifying text,
and logs never print user entries or notes.

---

← [4. UI / UX](03-ui-ux.md) | → [6. Predictions](05-predictions.md) | ← [Index](README.md)
