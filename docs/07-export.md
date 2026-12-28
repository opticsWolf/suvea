# 8. Export and Import

← [Specification Index](README.md)

Implemented in `packages/core/src/export.rs` (`ExportBundle`). Both JSON and
Excel exports contain the full history (`days`, `typical`, `aim`, `pauses`,
`contacts`)
plus `app`, `version`, and `exported_at`. Device keys and sync pairings are
never exported.

**Unencrypted:** JSON and Excel exports are readable plaintext files. The app
warns before saving and requires a second confirmation when a passphrase lock
is set. An encrypted export format (`SVEX`) is planned (see
[Security](09-security.md#8-export-and-import)).

## JSON (`serde_json`)

- Pretty-printed with 2-space indentation.
- Serializes `ExportBundle` directly.

## Excel (`rust_xlsxwriter` and `calamine`)

- Pure Rust with zero native dependencies, so it builds cleanly on all targets.
- Holds the same data as the JSON export so round-trip import loses nothing.
- Sheet `Days`: one row per logged day, with extra columns added for each key
  present in `DayLog::extra` (temperature, strength of symptoms).
- Sheet `Settings`: `app`, `version`, `exported_at`, `typical`, `aim`,
  `pauses`, and `contacts`.

## Import

- Uses the system file picker. JSON and Excel files are told apart by content
  (ZIP `PK` header for `.xlsx`, UTF-8 JSON otherwise).
- Excel is parsed with `calamine`, including files edited and re-saved in a
  spreadsheet program. Any cell that cannot be understood rejects the whole
  file so nothing is dropped silently.
- A preview is shown before applying. Existing days are merged loss-aversely
  (`DayLog::merge`) and never deleted.

## Validation

- Round-trip unit tests in `packages/core/src/export.rs` cover JSON, Excel,
  hand-edited spreadsheets, and invalid files.

For the separate doctor's report PDF, see
[9. Sharing](08-sharing.md#the-doctors-report).

---

← [7. Cycle Domain](06-cycle-domain.md) | → [9. Sharing](08-sharing.md) | ← [Index](README.md)
