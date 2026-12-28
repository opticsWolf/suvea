# 11. Database and Sync Storage

← [Specification Index](README.md)

## Chosen architecture (built)

- **Source of truth:** Süvea's own small entries document
  (`core::sync::EntryDoc` in `packages/core/src/sync.rs`), persisted atomically
  to disk and synced peer-to-peer over Iroh (`menstrual-sync`). All writes land
  here first.
- **Why our own format instead of a CRDT library:** until December 2026 this
  was `loro` (with `iroh-loro`). A full CRDT library keeps edit history, so a
  deleted note stayed readable inside the decrypted file. Trimming history
  breaks merging for offline devices. Cycle entries are simple per-field values
  without concurrent rich-text editing, so keeping only the newest value per
  field is enough and ensures deleted notes are truly gone on the next save.
  (The on-disk snapshot file currently keeps the filename `svea.loro`.)
- **Read cache:** `rusqlite` (`bundled`, compiling SQLite from source) is a
  disposable read-only cache (`core::cache`), rebuilt wholesale from `EntryDoc`
  on open and after changes. It is never written directly.
  - On phones and whenever a passphrase lock is set, the cache stays **in
    memory only** (`:memory:`).
  - On computers without a passphrase lock, the cache is stored as plain SQLite
    with `PRAGMA secure_delete = ON;`.
  - **SQLCipher is not used** (decision D-1 in [Security](09-security.md#12-open-decisions)).
  - **libSQL is not used** because its leader/follower sync model conflicts
    with serverless peer-to-peer merging.

## Entries document (`packages/core/src/sync.rs`)

Implemented and tested (including randomized three-device sync tests in
`cargo test -p menstrual-core`):

- One record per day (`YYYY-MM-DD`) with its fields, plus private settings
  (`Typical`, `Aim`, `Pauses`, `Contacts`).
- Every field stores its current value and a Lamport-style stamp (counter plus
  device number). There is no edit history.
- `upsert_log` writes a `DayLog`; `logs_from_doc` reads them back sorted by
  date.
- `merge` keeps the newer stamp for each field. Concurrent edits to different
  fields on the same day both survive. `symptoms` and `extra` count as one
  field each.
- `delete_log` drops all fields of a day and leaves only its date as a deletion
  mark so a paired device does not re-introduce it. `delete_contact` works the
  same way, leaving only the contact's random id. The store drops the mark on
  the next save if no device is paired, or once the only paired device has
  dropped it too. With several paired devices, only the date stays.
- If a day is deleted on one device and edited on another before syncing,
  fields with a higher counter than the deletion survive.
- `snapshot` and `load_snapshot` serialize the bytes for local storage and
  paired-device exchange.

## Read cache (`packages/core/src/cache.rs`)

Implemented and unit-tested:

- `Cache::open(path)` opens or creates the SQLite DB (`:memory:` on phones,
  under lock, and in tests) and enables `PRAGMA secure_delete = ON;`.
- `rebuild(&mut self, &[DayLog])` replaces all rows in one transaction.
- `all_days()` and `days_in_range(start, end)` serve ordered calendar queries.
- A damaged cache file on disk is discarded and rebuilt (or falls back to an
  in-memory cache) so a cache error never blocks access to entries.

## Store composition (`packages/ui/src/store.rs`)

`Store` owns the live `EntryDoc`, the `rusqlite` `Cache`, and the snapshot
file. Writes flow through `Store` (`EntryDoc` -> atomic save -> cache rebuild).
Device identity and paired devices (`SVC1` container) are stored inside the
same snapshot file alongside entries so encryption and key rotation cover them,
while exports and peer sync send only the `EntryDoc` bytes.

## Peer-to-peer sync (`packages/sync/` and `packages/ui/src/sync.rs`)

Implemented and tested (`cargo test -p menstrual-sync` and
`cargo test -p menstrual-ui`):

- Built on **Iroh 1.7** (QUIC transport with hybrid post-quantum key exchange
  `X25519MLKEM768` in pure Rust via `tls-ring-ml-kem`, direct and hole-punched
  connections first, 1.0 stable public n0 relays only as an encrypted fallback;
  relays forward ciphertext and store nothing).
- **Pairing (`suvea-pair/1`):** one-time 12-character Crockford Base32 code
  (60 random bits) shown as text and QR code (`qrcode` crate, scanned via
  `rqrr` on phones). Valid once for 5 minutes and cancelled after 5 failed
  proofs. Both sides prove knowledge of the code over exported TLS keying
  material before exchanging permanent device IDs, names, and a fresh per-pair
  `K_pair`. See [Security](09-security.md#23-sync-iroh).
- **Sync exchange (`suvea-sync/1`):** verifies the peer ID and a per-connection
  `K_pair` HMAC before any entries move, then exchanges length-prefixed
  snapshots with acknowledgements and a 15-second timeout in both directions.
- **Lifecycle:** sync is on by default while unlocked. Without a paired device
  and without the pairing screen open, Süvea opens no network connection.
  Removing a paired device deletes its `K_pair` immediately (the removed device
  keeps entries it already received).

---

← [10. Security](09-security.md) | → [12. Dependencies](11-dependencies.md) | ← [Index](README.md)
