//! App data store — the composition layer that ties `menstrual_core`'s CRDT
//! sync and read cache to disk persistence, and is consumed by the Dioxus UI.
//!
//! Ownership model:
//!
//! - The entries document ([`EntryDoc`]) is the **source of truth**. It lives here (the
//!   UI crate is the application composition root) and is persisted to a
//!   snapshot file so data survives restarts and can be shared peer-to-peer.
//! - The `rusqlite` [`Cache`] is a **read-only cache**, rebuilt wholesale from
//!   the CRDT on every change. Calendar screens read from it.
//! - The Iroh P2P transport (a separate crate) would call
//!   [`Store::export_snapshot`] / [`Store::import_snapshot`] to share bytes
//!   with peers.
//!
//! This module performs real file I/O, so it is kept separate from the pure,
//! GUI-free `menstrual_core` modules.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use chrono::NaiveDate;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use menstrual_core::purpose::Aim;
use menstrual_core::cache::{Cache, CacheError};
use menstrual_core::device_key::{self, DeviceKeyStore, DEVICE_KEY_FILE};
use menstrual_core::model::{DayLog, Flow};
use menstrual_core::contact::Contact;
use menstrual_core::pregnancy::{mark_runs, Pause};
use menstrual_core::predictions::Typical;
use menstrual_core::security::{
    atomic_tmp_path, change_pin, clone_mek, mek_eq, replace_file_atomic, rotate_mek_pin,
    setup_pin, unix_now_secs, unwrap_pin, validate_new_passphrase, write_atomic, Argon2Config,
    BiometricAvailability, BiometricKeyStore, BiometricRecord, KeyMeta, Mek, SecurityError,
    SnapshotCipher, KEYMETA_COPY_FILE, KEYMETA_FILE,
};
use menstrual_core::sync::{
    add_pauses, aim_from_doc, delete_log, load_snapshot, logs_from_doc, merge, set_aim, set_typical, snapshot,
    contacts_from_doc, delete_contact, pauses_from_doc, set_contact, typical_from_doc,
    upsert_log, EntryDoc, SyncError,
};
use menstrual_sync::{DeviceIdentity, EndpointId, PairedDeviceRecord};

use crate::device::{decode_container, encode_container, DeviceState, StoredPairing};

/// Read-cache database file inside the data directory.
const CACHE_FILE: &str = "svea_cache.db";
/// SQLite sidecar files that belong to the cache database.
const CACHE_SIDECAR_SUFFIXES: [&str; 3] = ["-journal", "-wal", "-shm"];
/// Backup of `keymeta.json`, kept only while a key rotation or passphrase
/// change is in flight.
const KEYMETA_BACKUP: &str = menstrual_core::security::KEYMETA_BACKUP_FILE;
/// Identical second copy of `keymeta.json` kept in sync for damage recovery.
const KEYMETA_COPY: &str = KEYMETA_COPY_FILE;
/// Staged re-encrypted snapshot written before `keymeta.json` switches keys.
const SNAPSHOT_STAGING: &str = "svea.loro.new";
const FAIL_OP_RENAME_SNAPSHOT: u32 = 0;
const FAIL_OP_RESTORE_KEYMETA: u32 = 1;
const FAIL_OP_SAVE: u32 = 2;
const FAIL_OP_CACHE: u32 = 3;
const FAIL_OP_VERIFY_READBACK: u32 = 4;
const CRASH_STEP_AFTER_THROTTLE_SAVE: usize = 99;

/// Serializes deleting/writing `svea_notified.json` against lock setup/open
/// so the reminder thread can never write the plaintext file after the lock
/// path removed it.
pub(crate) static REMINDER_FILE_GATE: StdMutex<()> = StdMutex::new(());

/// Gate shared by store locking and background view refreshes. A refresh reads
/// days under the store lock, releases it, then checks this gate while writing
/// the view signal; `Store::lock` marks it locked, so a refresh can never
/// repopulate the view after the lock screen appears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewGate {
    locked: bool,
}

impl ViewGate {
    pub fn new(locked: bool) -> Self {
        Self { locked }
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }
}

/// A paired device as shown in the Devices UI: confirmed entries only are
/// rendered, pending ones stay hidden until the first sync completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDeviceInfo {
    pub id: EndpointId,
    pub name: String,
    pub last_sync: Option<String>,
    pub confirmed: bool,
}

/// A readable diagnosis for a data folder that holds Süvea files but could
/// not be opened. The UI shows a recovery screen instead of trying another
/// folder or silently starting empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFailure {
    pub dir: PathBuf,
    pub message: String,
    /// True when a lock exists but the entries file is missing or empty, so
    /// the recovery screen can say so instead of saying the file is present.
    pub missing_entries: bool,
    /// True when no usable data directory could be opened (and no data files
    /// were found), so the UI shows a storage error instead of falling back
    /// to a temporary folder.
    pub no_data_dir: bool,
    /// True when the phone's secure key storage could not provide the key for
    /// the entries, so the recovery screen can say so.
    pub device_key: bool,
}

impl OpenFailure {
    /// Build a recovery diagnosis from a store error while opening or
    /// unlocking `dir`.
    pub fn from_store_error(dir: PathBuf, err: &StoreError) -> Self {
        Self {
            dir,
            message: err.to_string(),
            missing_entries: matches!(err, StoreError::EntriesMissing),
            no_data_dir: false,
            device_key: matches!(err, StoreError::DeviceKey(_)),
        }
    }
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.dir.display(), self.message)
    }
}

#[cfg(test)]
thread_local! {
    static CRASH_AFTER_STEP: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    static FILE_OP_FAILURES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static SAVE_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test-only crash injection: after the given file operation, return early
/// without running any later cleanup (simulating process death). A no-op in
/// normal builds.
fn crash_point(_step: usize) -> bool {
    #[cfg(test)]
    {
        return CRASH_AFTER_STEP.with(|c| {
            if c.get() == Some(_step) {
                c.set(None);
                true
            } else {
                false
            }
        });
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Test-only file-operation failure injection (bit per op). A no-op in normal
/// builds.
fn fail_point(_op: u32) -> bool {
    #[cfg(test)]
    {
        return FILE_OP_FAILURES.with(|c| {
            let mask = c.get();
            let bit = 1u32 << _op;
            if mask & bit != 0 {
                c.set(mask & !bit);
                true
            } else {
                false
            }
        });
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Errors the store can produce: CRDT sync, read-cache, CRDT encode/import,
/// lock/key handling, and plain disk I/O.
#[derive(Debug)]
pub enum StoreError {
    Sync(SyncError),
    Cache(CacheError),
    Security(SecurityError),
    IO(std::io::Error),
    /// The snapshot is lock-protected and no key is loaded (locked store),
    /// or a write was attempted while locked.
    Locked,
    /// The store is showing an in-memory demo; disk and sync stay untouched.
    DemoMode,
    /// The passphrase was correct, but the encrypted entries could not be
    /// decrypted or read (damaged or corrupt file). The UI shows recovery.
    EntriesUnreadable,
    /// A passphrase lock exists, but the entries file is missing or empty.
    /// Nothing was written; the UI tells the user the file is missing.
    EntriesMissing,
    /// The phone's secure key storage could not provide the key for the
    /// entries. Nothing was written.
    DeviceKey(SecurityError),
    /// The versioned container payload could not be encoded or decoded.
    Container(&'static str),
    /// A pairing operation referred to a device that is not paired.
    PairingMissing,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Sync(e) => write!(f, "sync error: {e}"),
            StoreError::Cache(e) => write!(f, "cache error: {e}"),
            StoreError::Security(e) => write!(f, "lock error: {e}"),
            StoreError::IO(e) => write!(f, "io error: {e}"),
            StoreError::Locked => write!(f, "store is locked"),
            StoreError::DemoMode => write!(f, "store is in demo mode"),
            StoreError::EntriesUnreadable => write!(f, "entries could not be read"),
            StoreError::EntriesMissing => write!(f, "entries file is missing"),
            StoreError::DeviceKey(e) => write!(f, "device key error: {e}"),
            StoreError::Container(m) => write!(f, "entries container error: {m}"),
            StoreError::PairingMissing => write!(f, "pairing not found"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Sync(e) => Some(e),
            StoreError::Cache(e) => Some(e),
            StoreError::Security(e) => Some(e),
            _ => None,
        }
    }
}

impl From<SyncError> for StoreError {
    fn from(e: SyncError) -> Self {
        StoreError::Sync(e)
    }
}

impl From<CacheError> for StoreError {
    fn from(e: CacheError) -> Self {
        StoreError::Cache(e)
    }
}

impl From<SecurityError> for StoreError {
    fn from(e: SecurityError) -> Self {
        StoreError::Security(e)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::IO(e)
    }
}

/// Result of preparing a biometric unlock before prompting the user off-thread.
#[derive(Debug)]
pub enum BiometricUnlockPrepError {
    /// Biometric unlock is not configured or not enabled on this device.
    NotEnabled,
    /// An interrupted setup or key rotation left recovery files behind; only
    /// the passphrase can finish it cleanly.
    NeedsPassphrase,
    /// The store is already unlocked.
    NotLocked,
    /// The store is in demo mode.
    DemoMode,
    /// `keymeta.json` itself is damaged or out of range: route to recovery.
    Recovery(StoreError),
}

struct UnlockPlan {
    mek: Mek,
    plain: Zeroizing<Vec<u8>>,
    adopt_staging: bool,
    active_meta: KeyMeta,
}

/// The application data store: CRDT source of truth + read cache + disk.
///
/// Not `Clone` (it owns a live CRDT document and an open database), so the UI
/// holds it behind `Arc<Mutex<>>`.
pub struct Store {
    doc: EntryDoc,
    cache: Cache,
    /// File-backed cache path while this session uses `svea_cache.db`.
    /// `None` for locked stores, demo mode, and the in-memory fallback when
    /// the cache file cannot be used.
    cache_path: Option<PathBuf>,
    snapshot_path: PathBuf,
    /// Loaded master key. `None` while locked, and on computers also while no
    /// lock is set up.
    mek: Option<Mek>,
    /// The phone's secure key storage. With it, entries are always encrypted:
    /// by the device key, or by the passphrase once one is set. `None` on
    /// computers, where only a passphrase encrypts.
    device_keys: Option<Arc<dyn DeviceKeyStore>>,
    /// The phone's biometric key storage (`None` on computers).
    biometrics: Option<Arc<dyn BiometricKeyStore>>,
    /// Whether `keymeta.json` exists (a lock is set up for this directory).
    has_lock: bool,
    /// True while showing the separate in-memory demo dataset.
    in_demo: bool,
    /// Plain in-memory snapshot of the real document while demo mode is open.
    demo_backup: Option<Zeroizing<Vec<u8>>>,
    /// Serializes view refreshes against locking/clearing the view signals.
    view_gate: Arc<StdMutex<ViewGate>>,
    /// Device state stored next to entries in the snapshot container. `None`
    /// while locked (the state is encrypted with the entries).
    device: Option<DeviceState>,
    /// Rollback backup of a previous confirmed pairing replaced during an
    /// in-flight two-phase re-pair. Cleared once both sides confirm, or
    /// restored on failure/cancel/lock.
    replaced_pairing_backups: HashMap<EndpointId, StoredPairing>,
    /// Bumped after every successful local entry change; imports do not bump
    /// it so two devices exchanging snapshots do not ping-pong forever.
    change_counter: u64,
    /// Dataset generation bumped on every dataset boundary (enter/exit demo,
    /// delete-all, lock, unlock) so a stale `UndoAction` can never write into
    /// a different dataset or resurrect deleted data.
    data_generation: u64,
}

impl Store {
    /// Open (creating `dir` if needed) a store rooted at `dir`.
    ///
    /// Uses `dir/svea.loro` for the CRDT snapshot and `dir/svea_cache.db` for
    /// the read cache. Loads any previously-persisted snapshot and rebuilds the
    /// cache so the store is ready to read immediately.
    ///
    /// When the snapshot is lock-encrypted, the document stays empty until
    /// [`unlock`](Self::unlock): the store reports [`is_locked`](Self::is_locked)
    /// and every write refuses with [`StoreError::Locked`]. Nothing is ever
    /// constructed unlocked-by-accident — the key must come from the passphrase.
    ///
    /// On phones, entries without a lock are encrypted under the device key
    /// (see [`device_key`]) and open without any user action.
    pub fn open<P: AsRef<Path>>(dir: P) -> Result<Self, StoreError> {
        Self::open_with_backends(dir, platform_device_keys(), platform_biometrics())
    }

    #[cfg(test)]
    fn open_with_device_keys<P: AsRef<Path>>(
        dir: P,
        device_keys: Option<Arc<dyn DeviceKeyStore>>,
    ) -> Result<Self, StoreError> {
        Self::open_with_backends(dir, device_keys, None)
    }

    fn open_with_backends<P: AsRef<Path>>(
        dir: P,
        device_keys: Option<Arc<dyn DeviceKeyStore>>,
        biometrics: Option<Arc<dyn BiometricKeyStore>>,
    ) -> Result<Self, StoreError> {
        let dir = dir.as_ref();
        std::fs::create_dir_all(dir)?;
        // Remove any leftover unencrypted mobile export files in the app data
        // folder on startup (even before unlocking).
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            crate::share::cleanup_app_exports(dir);
            crate::share::cleanup_app_exports(&std::env::temp_dir());
        }
        #[cfg(target_os = "ios")]
        {
            crate::share::cleanup_picked_files(&std::env::temp_dir());
            crate::data_dir_ios::exclude_from_backup(dir);
        }
        let snapshot_path = dir.join("svea.loro");
        let cache_path = dir.join(CACHE_FILE);
        let has_lock = KeyMeta::load(dir)?.is_some() || dir.join(KEYMETA_BACKUP).exists();

        tracing::info!(dir = %dir.display(), "opening store");

        // Phones without a lock: get the device key, or create it on the first
        // start. Existing data without its key is an error, never a new key.
        let mek = match device_keys.as_deref().filter(|_| !has_lock) {
            Some(keys) => Some(
                device_key::load_or_create(dir, keys, || {
                    DATA_FILES
                        .iter()
                        .any(|name| is_entry_or_lock_file(name) && dir.join(name).exists())
                })
                .map_err(StoreError::DeviceKey)?,
            ),
            None => None,
        };

        let mut doc = EntryDoc::new();
        let mut loaded_device: Option<DeviceState> = None;
        let mut locked_file = false;
        if snapshot_path.exists() {
            let bytes = std::fs::read(&snapshot_path)?;
            if !bytes.is_empty() {
                if SnapshotCipher::is_encrypted(&bytes) && mek.is_none() {
                    if !has_lock {
                        // Encrypted data with no usable key metadata: fail as
                        // unreadable instead of opening an empty locked store.
                        return Err(StoreError::Security(SecurityError::Storage));
                    }
                    locked_file = true;
                    tracing::info!(path = %snapshot_path.display(), "snapshot is lock-encrypted; awaiting unlock");
                } else if has_lock {
                    // Unencrypted snapshot next to a lock: keep the doc empty
                    // while locked. `unlock` will ONLY finish from a valid
                    // encrypted staging file (`svea.loro.new`) opened by the
                    // right key; otherwise it routes to recovery without
                    // ever accepting plaintext next to a lock.
                    locked_file = true;
                    tracing::info!(path = %snapshot_path.display(), "unencrypted snapshot next to a lock; awaiting unlock");
                } else {
                    // With a device key, plain text is not ours: refuse it like
                    // a damaged file, so nobody can plant entries or devices.
                    let plain = match &mek {
                        Some(mek) => decrypt_if_encrypted(mek, &bytes)
                            .ok_or(StoreError::EntriesUnreadable)?,
                        None => Zeroizing::new(bytes),
                    };
                    let (mut state, entry_bytes) = decode_container(&plain)
                        .map_err(|_| StoreError::EntriesUnreadable)?;
                    if !entry_bytes.is_empty() {
                        doc = load_snapshot(&entry_bytes)?;
                    }
                    // Clean up any leftover unconfirmed pairing from an
                    // interrupted or cancelled pairing attempt.
                    let had_unconfirmed = state.paired.iter().any(|p| !p.confirmed);
                    if had_unconfirmed {
                        state.paired.retain(|p| p.confirmed);
                        let cleaned = encode_container(&state, &snapshot(&doc)?)
                            .map_err(StoreError::Container)?;
                        let cleaned = match &mek {
                            Some(mek) => SnapshotCipher::encrypt(mek, &cleaned)?,
                            None => cleaned.to_vec(),
                        };
                        let _ = write_atomic(&snapshot_path, &cleaned);
                    }
                    loaded_device = Some(state);
                    tracing::info!(path = %snapshot_path.display(), "loaded snapshot");
                }
            }
        }
        let device = if has_lock || locked_file {
            None
        } else {
            Some(loaded_device.unwrap_or_else(|| DeviceState::generate("")))
        };

        // No plaintext at rest once a lock exists: the read cache lives in
        // memory only, and any stale plaintext file from the pre-lock era is
        // removed (unlock rebuilds from the CRDT every launch). Without a lock
        // the file cache is only a copy: a damaged or unusable cache file is
        // discarded and rebuilt from the document, or replaced by an
        // in-memory cache for this session, never blocking access to entries.
        let (cache, active_cache_path) = if has_lock || locked_file {
            remove_cache_files(&cache_path);
            (open_memory_cache(&[]), None)
        } else if mek.is_some() {
            remove_cache_files(&cache_path);
            (open_memory_cache(&logs_from_doc(&doc)), None)
        } else {
            let logs = logs_from_doc(&doc);
            open_cache_for_store(&cache_path, &logs)
        };
        let store = Store {
            doc,
            cache,
            cache_path: active_cache_path,
            snapshot_path,
            mek,
            device_keys,
            biometrics,
            has_lock: has_lock || locked_file,
            in_demo: false,
            demo_backup: None,
            view_gate: Arc::new(StdMutex::new(ViewGate::new(false))),
            device,
            replaced_pairing_backups: HashMap::new(),
            change_counter: 0,
            data_generation: 1,
        };
        // A locked start must never expose plaintext reads from a previous
        // session's cache rows (unlock rebuilds from the CRDT).
        if store.is_locked() {
            store.set_view_locked(true);
            // Reminder state holds predicted dates in plain text: drop it as
            // soon as a locked store is opened (best-effort, never blocks).
            remove_notified_state(dir);
        } else if store.device_keys.is_some() && !store.snapshot_path.exists() {
            // First start on a phone: write the empty, encrypted file now, so
            // from here on the device key counts as needed.
            store.write_snapshot(&store.doc)?;
        }
        tracing::info!(dir = %dir.display(), "store ready");
        Ok(store)
    }

    /// Current dataset generation; changes on enter/exit demo, delete-all,
    /// lock, and unlock so an Undo action only applies to the exact dataset it
    /// came from.
    pub fn data_generation(&self) -> u64 {
        self.data_generation
    }

    /// Authoritative day entry read directly from the CRDT document.
    pub fn day_by_date(&self, date: NaiveDate) -> Result<Option<DayLog>, StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        Ok(logs_from_doc(&self.doc).into_iter().find(|l| l.date == date))
    }

    /// Whether a passphrase lock is set up for this directory.
    pub fn has_lock(&self) -> bool {
        self.has_lock
    }

    /// Whether entries are encrypted although no passphrase is set (phones).
    pub fn is_device_encrypted(&self) -> bool {
        self.device_keys.is_some() && !self.has_lock
    }

    /// Platform biometric availability (`None` on computers, where biometrics
    /// are not offered).
    pub fn biometric_availability(&self) -> Option<BiometricAvailability> {
        self.biometrics.as_ref().map(|b| b.availability())
    }

    /// Whether biometric unlock is currently turned on for this lock.
    pub fn biometrics_enabled(&self) -> bool {
        if !self.has_lock || self.biometrics.is_none() {
            return false;
        }
        KeyMeta::load(self.data_dir())
            .ok()
            .flatten()
            .is_some_and(|m| m.bio.is_some())
    }

    /// Whether an interrupted lock setup or key rotation left recovery files
    /// behind (requiring the passphrase before biometrics can be used).
    pub fn has_pending_rotation(&self) -> bool {
        let dir = self.data_dir();
        dir.join(KEYMETA_BACKUP).exists() || dir.join(SNAPSHOT_STAGING).exists()
    }

    /// Phase 1 of turning biometric unlock on: verify the store is unlocked
    /// with a passphrase lock and return the backend, a heap copy of the live
    /// `MEK`, and any prior biometric key id. The caller releases the store
    /// mutex before prompting the OS so the UI stays responsive and the mutex
    /// is never held while waiting for biometrics.
    pub fn biometric_enable_prep(
        &self,
    ) -> Result<(Arc<dyn BiometricKeyStore>, Mek, Option<String>), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if !self.has_lock || self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.has_pending_rotation() {
            return Err(StoreError::Locked);
        }
        let backend = self
            .biometrics
            .as_ref()
            .ok_or(StoreError::Security(SecurityError::BackendNotConfigured))?
            .clone();
        let mek = self.mek.as_ref().ok_or(StoreError::Locked)?;
        let meta = KeyMeta::load(self.data_dir())?.ok_or(StoreError::Locked)?;
        let old_id = meta.bio.map(|b| b.id);
        Ok((backend, clone_mek(mek), old_id))
    }

    /// Phase 2 of turning biometric unlock on: after the off-thread biometric
    /// prompt wrapped `wrapped_mek` under `id`, re-verify the store is still
    /// unlocked with the exact same `MEK`, persist `bio` atomically to both
    /// `keymeta.json` and `keymeta.json.bak`, and delete any superseded key.
    /// Deletes the newly created key if commit fails or the store locked/rotated
    /// while the prompt was open.
    pub fn biometric_enable_commit(
        &mut self,
        id: String,
        sealed: Vec<u8>,
        wrapped_mek: &Mek,
        old_id: Option<String>,
    ) -> Result<(), StoreError> {
        let valid = !self.in_demo
            && self.has_lock
            && !self.is_locked()
            && !self.has_pending_rotation()
            && self.mek.as_ref().is_some_and(|m| mek_eq(m, wrapped_mek));
        if !valid {
            self.delete_biometric_id(&id);
            return Err(StoreError::Locked);
        }
        let dir = self.data_dir().to_path_buf();
        let Ok(Some(mut meta)) = KeyMeta::load(&dir) else {
            self.delete_biometric_id(&id);
            return Err(StoreError::Locked);
        };
        meta.bio = Some(BiometricRecord {
            id: id.clone(),
            sealed,
        });
        if let Err(e) = meta.save_state(&dir) {
            self.delete_biometric_id(&id);
            return Err(e.into());
        }
        if let Some(prev) = old_id {
            if prev != id {
                self.delete_biometric_id(&prev);
            }
        }
        tracing::info!("biometric unlock enabled");
        Ok(())
    }

    /// Turn biometric unlock off: clear `bio` from `keymeta.json` (+ `.bak`)
    /// first, then delete the platform biometric key.
    pub fn disable_biometrics(&mut self) -> Result<(), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if !self.has_lock || self.is_locked() {
            return Err(StoreError::Locked);
        }
        let dir = self.data_dir().to_path_buf();
        let mut meta = KeyMeta::load(&dir)?.ok_or(StoreError::Locked)?;
        let old = meta.bio.take();
        meta.save_state(&dir)?;
        if let Some(rec) = old {
            self.delete_biometric_id(&rec.id);
        }
        tracing::info!("biometric unlock disabled");
        Ok(())
    }

    /// Best-effort cleanup of a stale biometric record (e.g. after unlocking
    /// with the passphrase because phone biometrics changed or the key went
    /// missing).
    pub fn clear_stale_biometrics(&mut self) {
        let _ = self.disable_biometrics();
    }

    /// Phase 1 of biometric unlock: verify the store is locked, no rotation is
    /// in flight, and `keymeta.json` holds a biometric record. Returns the
    /// backend and record so the caller can release the store mutex and prompt
    /// the user off-thread.
    pub fn biometric_unlock_prep(
        &self,
    ) -> Result<(Arc<dyn BiometricKeyStore>, BiometricRecord), BiometricUnlockPrepError> {
        if self.in_demo {
            return Err(BiometricUnlockPrepError::DemoMode);
        }
        if !self.is_locked() {
            return Err(BiometricUnlockPrepError::NotLocked);
        }
        let Some(backend) = self.biometrics.as_ref() else {
            return Err(BiometricUnlockPrepError::NotEnabled);
        };
        if self.has_pending_rotation() {
            return Err(BiometricUnlockPrepError::NeedsPassphrase);
        }
        let meta = match KeyMeta::load(self.data_dir()) {
            Ok(Some(m)) => m,
            Ok(None) => return Err(BiometricUnlockPrepError::NotEnabled),
            Err(e) => return Err(BiometricUnlockPrepError::Recovery(StoreError::Security(e))),
        };
        match meta.bio {
            Some(rec) => Ok((backend.clone(), rec)),
            None => Err(BiometricUnlockPrepError::NotEnabled),
        }
    }

    /// Phase 2 of biometric unlock: given the `MEK` released by the platform
    /// biometric keystore, apply the exact same snapshot, container, pairing,
    /// and recovery checks as [`unlock`](Self::unlock).
    ///
    /// Refuses if an unfinished rotation (`keymeta.json.old` / `svea.loro.new`)
    /// is present. Never accepts an unencrypted snapshot, never modifies
    /// damaged/missing entries, and only clears any persisted passphrase retry
    /// delay once unlock succeeds.
    pub fn complete_biometric_unlock(&mut self, mek: Mek) -> Result<(), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if !self.is_locked() {
            return Err(StoreError::Locked);
        }
        let dir = self.data_dir().to_path_buf();
        if self.has_pending_rotation() {
            return Err(StoreError::Locked);
        }
        let meta = KeyMeta::load(&dir)?.ok_or(StoreError::Locked)?;
        let snap_bytes = if self.snapshot_path.exists() {
            std::fs::read(&self.snapshot_path)?
        } else {
            Vec::new()
        };
        if snap_bytes.is_empty() {
            return Err(StoreError::EntriesMissing);
        }
        let Some(plain) = decrypt_if_encrypted(&mek, &snap_bytes) else {
            return Err(StoreError::EntriesUnreadable);
        };
        let mut clean_meta = meta;
        clean_meta.clear_failed_attempts();
        let plan = UnlockPlan {
            mek,
            plain,
            adopt_staging: false,
            active_meta: clean_meta,
        };
        self.finish_unlock(plan, Vec::new(), false)
    }

    fn delete_biometric_id(&self, id: &str) {
        if let Some(bio) = &self.biometrics {
            bio.delete(id);
        }
    }

    /// Encrypt a small side file like the entries, or return it as it is when
    /// entries are not encrypted either.
    pub(crate) fn seal_side_file(&self, plain: &[u8]) -> Result<Vec<u8>, StoreError> {
        match &self.mek {
            Some(mek) => Ok(SnapshotCipher::encrypt(mek, plain)?),
            None if self.device_keys.is_some() => Err(StoreError::Locked),
            None => Ok(plain.to_vec()),
        }
    }

    /// Read back a side file written by [`seal_side_file`](Self::seal_side_file).
    pub(crate) fn open_side_file(&self, bytes: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        match &self.mek {
            Some(mek) => decrypt_if_encrypted(mek, bytes),
            None => Some(Zeroizing::new(bytes.to_vec())),
        }
    }

    /// Whether the store is currently showing the in-memory demo dataset.
    pub fn is_demo(&self) -> bool {
        self.in_demo
    }

    /// Shared view gate handle (clone while holding the store lock).
    pub fn view_gate_handle(&self) -> Arc<StdMutex<ViewGate>> {
        self.view_gate.clone()
    }

    fn set_view_locked(&self, locked: bool) {
        if let Ok(mut gate) = self.view_gate.lock() {
            gate.set_locked(locked);
        }
    }

    /// Whether the store is currently locked: a lock exists but no key is
    /// loaded, so reads are empty and writes refuse with [`StoreError::Locked`].
    pub fn is_locked(&self) -> bool {
        self.has_lock && self.mek.is_none()
    }

    /// Unlock with the passphrase: unwrap the MEK from `keymeta.json` (or
    /// `keymeta.json.bak` if the main copy is damaged), decrypt the snapshot
    /// into the document, and rebuild the cache.
    ///
    /// Security invariants (docs/09-security.md §4):
    /// - Persists the failed attempt **before** running Argon2id / `unwrap_pin`
    ///   so killing the app mid-check yields no free guesses, and resets the
    ///   retry state after passphrase verification succeeds. If the attempt
    ///   cannot be persisted, refuses without checking.
    /// - **Never** accepts an unencrypted `svea.loro` next to a lock in any
    ///   branch (including `keymeta.json.bak` and `keymeta.json.old`). An
    ///   interrupted `setup_lock` or `rotate_key` finishes only from an
    ///   encrypted `svea.loro.new` opened by the right key; otherwise returns
    ///   `EntriesUnreadable` / `EntriesMissing` without modifying entries.
    pub fn unlock(&mut self, passphrase: &[u8]) -> Result<(), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        let dir = self.data_dir().to_path_buf();
        let backup_keymeta_path = dir.join(KEYMETA_BACKUP);
        let staging_path = dir.join(SNAPSHOT_STAGING);
        let all_disk_bio_ids = collect_bio_ids(&dir);

        let main_meta = KeyMeta::load(&dir)?;
        let backup_raw = std::fs::read(&backup_keymeta_path).ok();
        let snap_bytes = if self.snapshot_path.exists() {
            std::fs::read(&self.snapshot_path)?
        } else {
            Vec::new()
        };
        let staging_bytes = std::fs::read(&staging_path).ok();

        // Verify the passphrase before classifying any file problem, so a
        // wrong passphrase always reports only WrongPin (never recovery).
        let plan = match main_meta {
            Some(meta) => {
                check_retry(&meta)?;
                // Persist the failed attempt BEFORE checking; abort if we
                // cannot persist it so no free guess is possible.
                record_failed_attempt(&meta, &dir)?;
                if crash_point(CRASH_STEP_AFTER_THROTTLE_SAVE) {
                    return Err(StoreError::Locked);
                }
                let mek = unwrap_pin(&meta, passphrase)?;
                let mut clean_meta = meta.clone();
                clean_meta.clear_failed_attempts();

                // Passphrase verified. Never accept unencrypted `svea.loro`:
                // open encrypted `svea.loro`, or finish from encrypted
                // `svea.loro.new`, or roll back via `keymeta.json.old` if it
                // decrypts encrypted `svea.loro`.
                if let Some(plain) = decrypt_if_encrypted(&mek, &snap_bytes) {
                    UnlockPlan {
                        mek,
                        plain,
                        adopt_staging: false,
                        active_meta: clean_meta,
                    }
                } else if let Some(staged) = staging_bytes
                    .as_deref()
                    .and_then(|b| decrypt_if_encrypted(&mek, b))
                {
                    // Crash between saving keymeta and renaming `svea.loro.new`
                    // (interrupted `setup_lock` or `rotate_key`).
                    UnlockPlan {
                        mek,
                        plain: staged,
                        adopt_staging: true,
                        active_meta: clean_meta,
                    }
                } else if let Some(old_raw) = backup_raw {
                    let old_meta = parse_keymeta_bytes(&old_raw)
                        .map_err(|_| StoreError::EntriesUnreadable)?;
                    check_retry(&old_meta).map_err(|_| StoreError::EntriesUnreadable)?;
                    let old_mek = unwrap_pin(&old_meta, passphrase)
                        .map_err(|_| StoreError::EntriesUnreadable)?;
                    let old_plain = decrypt_if_encrypted(&old_mek, &snap_bytes)
                        .ok_or(StoreError::EntriesUnreadable)?;
                    let mut clean_old = old_meta;
                    clean_old.clear_failed_attempts();
                    UnlockPlan {
                        mek: old_mek,
                        plain: old_plain,
                        adopt_staging: false,
                        active_meta: clean_old,
                    }
                } else {
                    // Passphrase was correct, so clear the pre-recorded
                    // attempt without touching `svea.loro` or staging files.
                    let _ = clean_meta.save_state(&dir);
                    if snap_bytes.is_empty() {
                        return Err(StoreError::EntriesMissing);
                    }
                    return Err(StoreError::EntriesUnreadable);
                }
            }
            None => {
                let Some(old_raw) = backup_raw else {
                    return Err(StoreError::Locked);
                };
                let old_meta = parse_keymeta_bytes(&old_raw)?;
                check_retry(&old_meta)?;
                // Pre-save failed attempt into `keymeta.json.old` before checking.
                let mut failed = old_meta.clone();
                failed.record_failed_attempt(unix_now_secs());
                let failed_json = serde_json::to_string_pretty(&failed)
                    .map_err(|_| StoreError::Security(SecurityError::Storage))?;
                write_atomic(&backup_keymeta_path, failed_json.as_bytes())
                    .map_err(|_| StoreError::Security(SecurityError::Storage))?;
                if crash_point(CRASH_STEP_AFTER_THROTTLE_SAVE) {
                    return Err(StoreError::Locked);
                }
                let old_mek = unwrap_pin(&old_meta, passphrase)?;
                let mut clean_old = old_meta;
                clean_old.clear_failed_attempts();

                if let Some(old_plain) = decrypt_if_encrypted(&old_mek, &snap_bytes) {
                    UnlockPlan {
                        mek: old_mek,
                        plain: old_plain,
                        adopt_staging: false,
                        active_meta: clean_old,
                    }
                } else if let Some(staged) = staging_bytes
                    .as_deref()
                    .and_then(|b| decrypt_if_encrypted(&old_mek, b))
                {
                    UnlockPlan {
                        mek: old_mek,
                        plain: staged,
                        adopt_staging: true,
                        active_meta: clean_old,
                    }
                } else {
                    if let Ok(clean_json) = serde_json::to_string_pretty(&clean_old) {
                        let _ = write_atomic(&backup_keymeta_path, clean_json.as_bytes());
                    }
                    if snap_bytes.is_empty() {
                        return Err(StoreError::EntriesMissing);
                    }
                    return Err(StoreError::EntriesUnreadable);
                }
            }
        };

        let active_bio_id = plan.active_meta.bio.as_ref().map(|b| b.id.as_str());
        let superseded_bio_ids: Vec<String> = all_disk_bio_ids
            .into_iter()
            .filter(|id| active_bio_id != Some(id.as_str()))
            .collect();
        self.finish_unlock(plan, superseded_bio_ids, true)
    }

    /// Shared post-decryption validation and commit used by both passphrase
    /// [`unlock`](Self::unlock) and [`complete_biometric_unlock`](Self::complete_biometric_unlock).
    fn finish_unlock(
        &mut self,
        plan: UnlockPlan,
        superseded_bio_ids: Vec<String>,
        save_clean_meta_on_err: bool,
    ) -> Result<(), StoreError> {
        let dir = self.data_dir().to_path_buf();
        let staging_path = dir.join(SNAPSHOT_STAGING);

        let (mut device, entry_bytes) = match decode_container(&plan.plain) {
            Ok(decoded) => decoded,
            Err(err) => {
                tracing::warn!(error = %err, "entries could not be loaded after unlock");
                if save_clean_meta_on_err {
                    let _ = plan.active_meta.save_state(&dir);
                }
                return Err(StoreError::EntriesUnreadable);
            }
        };
        let mut needs_rewrite = false;
        if device.paired.iter().any(|p| !p.confirmed) {
            // Drop any leftover unconfirmed pairing from an interrupted
            // pairing attempt and rewrite the encrypted container.
            device.paired.retain(|p| p.confirmed);
            needs_rewrite = true;
        }
        let doc = match load_snapshot_doc(&entry_bytes) {
            Ok(doc) => doc,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "entries could not be loaded after unlock"
                );
                if save_clean_meta_on_err {
                    let _ = plan.active_meta.save_state(&dir);
                }
                return Err(StoreError::EntriesUnreadable);
            }
        };
        // Persist active metadata (with cleared retry state) to both
        // `keymeta.json` and `keymeta.json.bak` so both stay identical and any
        // rollback or damaged-main recovery is repaired.
        plan.active_meta.save_state(&dir)?;
        if plan.adopt_staging {
            // Finish the interrupted setup or rotation from the verified staged file.
            replace_file_atomic(&staging_path, &self.snapshot_path)?;
        }
        if needs_rewrite {
            let body = encode_container(&device, &snapshot(&doc)?)
                .map_err(StoreError::Container)?;
            let encrypted = SnapshotCipher::encrypt(&plan.mek, &body)?;
            write_atomic(&self.snapshot_path, &encrypted)?;
        }
        cleanup_recovery_files(&dir, &self.snapshot_path)?;
        // Left over when setting up the lock was interrupted.
        self.forget_device_key(&dir);
        for old_id in superseded_bio_ids {
            self.delete_biometric_id(&old_id);
        }
        self.mek = Some(plan.mek);
        self.doc = doc;
        self.device = Some(device);
        self.replaced_pairing_backups.clear();
        self.data_generation = self.data_generation.wrapping_add(1);
        self.rebuild_cache_resilient();
        self.set_view_locked(false);
        tracing::info!("store unlocked");
        Ok(())
    }

    /// Set up a fresh passphrase lock: write and verify the encrypted snapshot
    /// to `svea.loro.new`, persist and verify `keymeta.json` (+ `.bak`), then
    /// atomically rename `svea.loro.new` over `svea.loro`.
    ///
    /// A crash at any step loses nothing and never leaves an accepted
    /// plaintext file next to a lock.
    pub fn setup_lock(&mut self, passphrase: &[u8]) -> Result<(), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        validate_new_passphrase(passphrase)?;
        let dir = self.data_dir().to_path_buf();
        let previous_bio_ids = collect_bio_ids(&dir);
        let (meta, mek) = setup_pin(passphrase, &Argon2Config::default())?;
        // Encrypt the current container before changing any file on disk.
        let plain = self.container_bytes()?;
        let encrypted = SnapshotCipher::encrypt(&mek, &plain)?;
        // The locked store uses an in-memory cache from now on: build it from
        // the document before switching so the view still has every day.
        let logs = logs_from_doc(&self.doc);
        let memory_cache = open_memory_cache(&logs);
        let keymeta_path = dir.join(KEYMETA_FILE);
        let keymeta_copy_path = dir.join(KEYMETA_COPY);
        let staging_path = dir.join(SNAPSHOT_STAGING);
        let keymeta_existed = keymeta_path.exists() || keymeta_copy_path.exists();

        // Step 1: write the encrypted snapshot to `svea.loro.new` and verify
        // by reading it back and opening it with `mek` before writing keymeta.
        write_atomic(&staging_path, &encrypted)?;
        if let Err(e) = verify_encrypted_snapshot_file(&staging_path, &mek) {
            let _ = remove_if_exists(&staging_path);
            return Err(e);
        }
        if crash_point(1) {
            return Ok(());
        }

        // Step 2: write `keymeta.json` and `keymeta.json.bak` and verify
        // read-back before replacing `svea.loro`.
        if let Err(e) = meta.save(&dir) {
            let _ = remove_if_exists(&staging_path);
            return Err(e.into());
        }
        if let Err(e) = verify_keymeta_pair(&dir, passphrase, &mek) {
            if !keymeta_existed {
                let _ = remove_if_exists(&keymeta_path);
                let _ = remove_if_exists(&keymeta_copy_path);
            }
            let _ = remove_if_exists(&staging_path);
            return Err(e);
        }
        if crash_point(2) {
            return Ok(());
        }

        // Step 3: atomically rename verified `svea.loro.new` over `svea.loro`.
        if let Err(e) = replace_file_atomic(&staging_path, &self.snapshot_path) {
            if !keymeta_existed {
                let _ = remove_if_exists(&keymeta_path);
                let _ = remove_if_exists(&keymeta_copy_path);
            }
            let _ = remove_if_exists(&staging_path);
            return Err(e.into());
        }
        if crash_point(3) {
            return Ok(());
        }

        // Step 4: drop plaintext reminder state and plaintext cache files.
        remove_notified_state(&dir);
        self.mek = Some(mek);
        self.has_lock = true;
        self.cache = memory_cache;
        self.cache_path = None;
        remove_cache_files(&dir.join(CACHE_FILE));
        // From now on only the passphrase opens the entries.
        self.forget_device_key(&dir);
        for old_id in previous_bio_ids {
            self.delete_biometric_id(&old_id);
        }
        cleanup_recovery_files(&dir, &self.snapshot_path)?;
        if crash_point(4) {
            return Ok(());
        }
        tracing::info!("passphrase lock set up");
        Ok(())
    }

    fn forget_device_key(&self, dir: &Path) {
        if let Some(keys) = &self.device_keys {
            device_key::forget(dir, keys.as_ref());
        }
    }

    /// Change the passphrase while unlocked: pre-save failed attempt, verify
    /// the old passphrase, re-wrap the MEK under a fresh salt, write and
    /// read-back-verify both `keymeta.json` and `keymeta.json.bak`, and only
    /// then delete `keymeta.json.old`.
    pub fn change_passphrase(&mut self, old: &[u8], new: &[u8]) -> Result<(), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        validate_new_passphrase(new)?;
        let dir = self.data_dir().to_path_buf();
        let meta = KeyMeta::load(&dir)?.ok_or(StoreError::Locked)?;
        check_retry(&meta)?;
        // Persist failed attempt BEFORE checking so killing mid-check yields
        // no free guesses.
        record_failed_attempt(&meta, &dir)?;
        if crash_point(CRASH_STEP_AFTER_THROTTLE_SAVE) {
            return Err(StoreError::Locked);
        }
        let changed = change_pin(&meta, old, new)?;
        let expected_mek = self.mek.as_ref().ok_or(StoreError::Locked)?;

        let mut clean_old = meta;
        clean_old.clear_failed_attempts();
        let old_clean_bytes = serde_json::to_string_pretty(&clean_old)
            .map_err(|_| StoreError::Security(SecurityError::Storage))?;
        let main_path = dir.join(KEYMETA_FILE);
        let copy_path = dir.join(KEYMETA_COPY);
        let backup_path = dir.join(KEYMETA_BACKUP);

        // Save clean old copy to `keymeta.json.old` before replacing.
        write_atomic(&backup_path, old_clean_bytes.as_bytes())?;

        // Write `keymeta.json`, read it back, and open it with `new` before
        // updating `keymeta.json.bak` or deleting `keymeta.json.old`.
        let commit_res = (|| -> Result<(), StoreError> {
            changed.save_main_only(&dir)?;
            let readback = KeyMeta::load_main(&dir)?;
            if fail_point(FAIL_OP_VERIFY_READBACK) {
                return Err(StoreError::Security(SecurityError::Storage));
            }
            let reopened_mek = unwrap_pin(&readback, new)?;
            if !mek_eq(&reopened_mek, expected_mek) {
                return Err(StoreError::Security(SecurityError::Storage));
            }
            changed.save_copy(&dir)?;
            let copy_readback = KeyMeta::load_copy(&dir)?;
            if copy_readback != readback {
                return Err(StoreError::Security(SecurityError::Storage));
            }
            Ok(())
        })();

        if let Err(e) = commit_res {
            // Roll back `keymeta.json` and `keymeta.json.bak` to the verified
            // clean old metadata; keep `.old` if rollback itself fails so
            // recovery never loses access.
            let main_ok = write_atomic(&main_path, old_clean_bytes.as_bytes()).is_ok();
            let copy_ok = write_atomic(&copy_path, old_clean_bytes.as_bytes()).is_ok();
            if main_ok && copy_ok {
                let _ = remove_if_exists(&backup_path);
            }
            return Err(e);
        }

        // Both `keymeta.json` and `keymeta.json.bak` are verified: now remove
        // `keymeta.json.old` so the old passphrase cannot come back.
        remove_if_exists(&backup_path)?;
        tracing::info!("passphrase changed");
        Ok(())
    }

    /// Rotate the MEK while unlocked: pre-save failed attempt, verify the
    /// passphrase, wrap a fresh key, write and verify `svea.loro.new`, write
    /// and verify `keymeta.json` (+ `.bak`), atomically replace `svea.loro`,
    /// and only then delete `keymeta.json.old`.
    pub fn rotate_key(&mut self, passphrase: &[u8]) -> Result<(), StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let dir = self.data_dir().to_path_buf();
        let meta = KeyMeta::load(&dir)?.ok_or(StoreError::Locked)?;
        check_retry(&meta)?;
        // Persist failed attempt BEFORE checking so killing mid-check yields
        // no free guesses.
        record_failed_attempt(&meta, &dir)?;
        if crash_point(CRASH_STEP_AFTER_THROTTLE_SAVE) {
            return Err(StoreError::Locked);
        }
        let (new_meta, new_mek) = rotate_mek_pin(&meta, passphrase)?;
        let old_bio_id = meta.bio.as_ref().map(|b| b.id.clone());

        let mut clean_old = meta;
        clean_old.clear_failed_attempts();
        let old_keymeta_bytes = serde_json::to_string_pretty(&clean_old)
            .map_err(|_| StoreError::Security(SecurityError::Storage))?
            .into_bytes();

        let plain = self.container_bytes()?;
        let encoded = SnapshotCipher::encrypt(&new_mek, &plain)?;
        let main_keymeta = dir.join(KEYMETA_FILE);
        let copy_keymeta = dir.join(KEYMETA_COPY);
        let backup_keymeta = dir.join(KEYMETA_BACKUP);
        let staging_snapshot = dir.join(SNAPSHOT_STAGING);

        // Crash-safe rotation order:
        // 1. write the re-encrypted snapshot to `svea.loro.new` and verify
        //    read-back decryption + container decode (old pair live);
        // 2. back up the clean old keymeta to `keymeta.json.old` (old pair live);
        // 3. atomically replace `keymeta.json` and `keymeta.json.bak` with the
        //    new wrap and verify read-back;
        // 4. atomically replace `svea.loro` with `svea.loro.new` (new pair live);
        // 5. delete `keymeta.json.old` (old key material gone).
        if let Err(e) = write_atomic(&staging_snapshot, &encoded)
            .map_err(StoreError::IO)
            .and_then(|()| verify_encrypted_snapshot_file(&staging_snapshot, &new_mek))
        {
            let _ = remove_if_exists(&staging_snapshot);
            let _ = clean_old.save_state(&dir);
            return Err(e);
        }
        if crash_point(1) {
            return Ok(());
        }
        if let Err(e) = write_atomic(&backup_keymeta, &old_keymeta_bytes) {
            let _ = remove_if_exists(&staging_snapshot);
            let _ = clean_old.save_state(&dir);
            return Err(e.into());
        }
        if crash_point(2) {
            return Ok(());
        }
        let keymeta_res = new_meta
            .save(&dir)
            .map_err(StoreError::Security)
            .and_then(|()| verify_keymeta_pair(&dir, passphrase, &new_mek));
        if let Err(e) = keymeta_res {
            let main_ok = write_atomic(&main_keymeta, &old_keymeta_bytes).is_ok();
            let copy_ok = write_atomic(&copy_keymeta, &old_keymeta_bytes).is_ok();
            let _ = remove_if_exists(&staging_snapshot);
            if main_ok && copy_ok {
                let _ = remove_if_exists(&backup_keymeta);
            }
            return Err(e);
        }
        if crash_point(3) {
            return Ok(());
        }
        let rename_result = if fail_point(FAIL_OP_RENAME_SNAPSHOT) {
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "simulated snapshot rename failure",
            ))
        } else {
            replace_file_atomic(&staging_snapshot, &self.snapshot_path)
        };
        if let Err(e) = rename_result {
            // Restore BOTH `keymeta.json` and `keymeta.json.bak` so disk
            // matches the still-old running MEK.
            let restored = if fail_point(FAIL_OP_RESTORE_KEYMETA) {
                false
            } else {
                write_atomic(&main_keymeta, &old_keymeta_bytes).is_ok()
                    && write_atomic(&copy_keymeta, &old_keymeta_bytes).is_ok()
            };
            if restored {
                let _ = remove_if_exists(&staging_snapshot);
                let _ = remove_if_exists(&backup_keymeta);
                return Err(e.into());
            }
            // The new keymeta is already on disk and the old one cannot be
            // restored. Adopt the new key in memory and rewrite the current
            // document under it, so later saves stay readable by that keymeta
            // and newer edits always win over the staged snapshot.
            self.mek = Some(new_mek);
            match self.save() {
                Ok(()) => {
                    if let Err(cleanup_err) =
                        cleanup_recovery_files(&dir, &self.snapshot_path)
                    {
                        tracing::warn!(error = %cleanup_err, "rotation recovery cleanup failed");
                    }
                    if let Some(old_id) = old_bio_id {
                        self.delete_biometric_id(&old_id);
                    }
                }
                Err(save_err) => {
                    tracing::error!(
                        error = %save_err,
                        "adopted new key after failed rotation but could not save snapshot"
                    );
                }
            }
            return Err(e.into());
        }
        if crash_point(4) {
            return Ok(());
        }
        self.mek = Some(new_mek);
        cleanup_recovery_files(&dir, &self.snapshot_path)?;
        if let Some(old_id) = old_bio_id {
            self.delete_biometric_id(&old_id);
        }
        if crash_point(5) {
            return Ok(());
        }
        tracing::info!("encryption key rotated");
        Ok(())
    }

    /// Lock: drop the key from memory, empty the document, and wipe the
    /// on-disk read cache, so neither memory nor disk exposes plaintext
    /// until [`unlock`](Self::unlock) runs again.
    pub fn lock(&mut self) -> Result<(), StoreError> {
        // If a pairing was in flight when locking occurred, roll back any
        // unconfirmed entry or uncommitted re-pair while we still hold the
        // MEK, so no half-finished pairing survives on disk.
        if !self.in_demo && !self.is_locked() {
            if let Some(current) = self.device.as_ref() {
                let has_unconfirmed = current.paired.iter().any(|p| !p.confirmed);
                if has_unconfirmed || !self.replaced_pairing_backups.is_empty() {
                    let mut cleaned = current.clone();
                    cleaned.paired.retain(|p| p.confirmed);
                    for (id, old) in &self.replaced_pairing_backups {
                        let id_text = id.to_string();
                        cleaned.paired.retain(|p| p.id != id_text);
                        cleaned.paired.push(old.clone());
                    }
                    let _ = self.write_snapshot_with_state(&cleaned, &self.doc);
                }
            }
        }
        self.in_demo = false;
        self.demo_backup = None;
        self.replaced_pairing_backups.clear();
        self.data_generation = self.data_generation.wrapping_add(1);
        self.set_view_locked(true);
        self.mek = None;
        self.doc = EntryDoc::new();
        self.device = None;
        // A lock never exposes plaintext rows and a cache problem must never
        // make locking fail: switch to a fresh empty memory cache.
        self.cache = open_memory_cache(&[]);
        self.cache_path = None;
        tracing::info!("store locked");
        Ok(())
    }

    /// Open the default location: try the platform data folders in order.
    /// Never falls back to a temporary directory — if no data directory can
    /// be used, returns [`OpenFailure`] so the UI shows an error instead of
    /// writing entries to a temp folder that the OS can clear.
    pub fn default_open() -> Result<Self, OpenFailure> {
        let dirs = default_data_dirs();
        Self::open_in_dirs(&dirs)
    }

    /// Try candidate folders in order. Only a folder with no Süvea data may be
    /// skipped when it cannot be used; the first data folder that cannot be
    /// opened is returned as a failure. An empty usable folder opens a fresh
    /// store (first start).
    pub fn open_in_dirs(dirs: &[PathBuf]) -> Result<Self, OpenFailure> {
        let mut first_failure: Option<OpenFailure> = None;
        for dir in dirs {
            match Store::open(dir) {
                Ok(store) => return Ok(store),
                Err(err) => {
                    let failure = OpenFailure::from_store_error(dir.clone(), &err);
                    if has_suvea_data(dir) {
                        return Err(failure);
                    }
                    if first_failure.is_none() {
                        first_failure = Some(failure);
                    }
                }
            }
        }
        Err(match first_failure {
            Some(mut f) => {
                f.no_data_dir = true;
                f
            }
            None => OpenFailure {
                dir: dirs.first().cloned().unwrap_or_default(),
                message: "no data directory available".into(),
                missing_entries: false,
                no_data_dir: true,
                device_key: false,
            },
        })
    }

    /// All logged days, oldest first, read from the cache.
    /// Returns [`StoreError::Locked`] when the store is locked.
    pub fn all_days(&self) -> Result<Vec<DayLog>, StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        Ok(self.with_runs(self.cache.all_days()?))
    }

    /// Cached logs whose `date` is within `[start, end]` inclusive, oldest
    /// first. Returns [`StoreError::Locked`] when the store is locked.
    #[allow(dead_code)]
    pub fn days_in_range(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<DayLog>, StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        Ok(self.with_runs(self.cache.days_in_range(start, end)?))
    }

    /// The cache does not know about pregnancies, so every way out adds them.
    fn with_runs(&self, mut days: Vec<DayLog>) -> Vec<DayLog> {
        let open = aim_from_doc(&self.doc).pregnancy.map(|p| p.paused_from());
        mark_runs(&mut days, &pauses_from_doc(&self.doc), open);
        days
    }

    /// Insert or replace a day's log in the CRDT, persist, and rebuild the cache.
    ///
    /// The change is applied to a candidate copy of the document and swapped
    /// in only after the write succeeds; on any error the document, cache,
    /// `all_days()` and `export_snapshot()` stay exactly as before the call.
    pub fn upsert(&mut self, log: DayLog) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        upsert_log(&mut candidate, &log);
        self.commit_candidate(candidate, true)
    }

    /// Cycle and period length the user named; nothing while locked.
    pub fn typical(&self) -> Typical {
        if self.is_locked() {
            return Typical::default();
        }
        typical_from_doc(&self.doc)
    }

    /// Store the lengths the user named with the entries, so that they are
    /// encrypted, synced and deleted with them. Transactional like
    /// [`upsert`](Self::upsert).
    pub fn set_typical(&mut self, typical: Typical) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        set_typical(&mut candidate, &typical.checked());
        self.commit_candidate(candidate, true)
    }

    /// What the user uses the app for; the default while locked.
    pub fn aim(&self) -> Aim {
        if self.is_locked() {
            return Aim::default();
        }
        aim_from_doc(&self.doc)
    }

    /// Store the purpose with the entries, like [`set_typical`](Self::set_typical).
    pub fn set_aim(&mut self, aim: Aim) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        set_aim(&mut candidate, &aim);
        self.commit_candidate(candidate, true)
    }

    /// Times without cycles, around earlier pregnancies.
    pub fn pauses(&self) -> Vec<Pause> {
        if self.is_locked() {
            return Vec::new();
        }
        pauses_from_doc(&self.doc)
    }

    pub fn add_pauses(&mut self, pauses: &[Pause]) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        add_pauses(&mut candidate, pauses);
        self.commit_candidate(candidate, true)
    }

    /// Medical contacts by name; none while locked.
    pub fn contacts(&self) -> Vec<Contact> {
        if self.is_locked() {
            return Vec::new();
        }
        contacts_from_doc(&self.doc)
    }

    /// Store medical contacts with the entries, like
    /// [`set_typical`](Self::set_typical).
    pub fn set_contacts(&mut self, contacts: &[Contact]) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        contacts.iter().for_each(|contact| set_contact(&mut candidate, contact));
        self.commit_candidate(candidate, true)
    }

    pub fn delete_contact(&mut self, id: &str) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        delete_contact(&mut candidate, id);
        self.commit_candidate(candidate, true)
    }

    /// After a pregnancy a period began on `first_day`: cycles run again from
    /// there. Enters bleeding on that day if there is none yet.
    pub fn period_back(&mut self, first_day: NaiveDate) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        let (aim, pause) = aim_from_doc(&candidate).period_back(first_day);
        set_aim(&mut candidate, &aim);
        add_pauses(&mut candidate, pause.as_slice());
        let now = chrono::Utc::now().naive_utc();
        let mut log = logs_from_doc(&candidate)
            .into_iter()
            .find(|log| log.date == first_day)
            .unwrap_or_else(|| DayLog::new(first_day, now));
        if !log.bleeding {
            log.bleeding = true;
            log.flow = Flow::Moderate;
            log.updated_at = now;
            upsert_log(&mut candidate, &log);
        }
        self.commit_candidate(candidate, true)
    }

    /// Remove a day's log from the CRDT, persist, and rebuild the cache.
    /// Transactional like [`upsert`](Self::upsert).
    pub fn delete_day(&mut self, date: NaiveDate) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        delete_log(&mut candidate, date);
        self.commit_candidate(candidate, true)
    }

    /// The data directory this store is rooted in (snapshot + cache live here;
    /// the sync peer registry file sits alongside — see `crate::sync`).
    pub fn data_dir(&self) -> &Path {
        self.snapshot_path.parent().unwrap_or_else(|| Path::new("."))
    }

    /// Ensure the day has a log: create a blank one only when none exists.
    /// An existing entry is left completely unchanged.
    #[cfg(test)]
    pub fn ensure_day(
        &mut self,
        date: NaiveDate,
        now: chrono::NaiveDateTime,
    ) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        // Check the CRDT source of truth, never the read cache: a stale or
        // empty cache must not make this overwrite an existing day.
        if logs_from_doc(&self.doc).iter().any(|l| l.date == date) {
            return Ok(());
        }
        self.upsert(DayLog::new(date, now))
    }

    /// Persist the CRDT snapshot to disk and rebuild the read cache from it.
    ///
    /// Refuses with [`StoreError::Locked`] while locked (a plaintext write
    /// must never replace ciphertext); encrypts under the MEK once unlocked.
    pub fn save(&mut self) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            // Demo entries stay in memory: never touch the real snapshot or
            // its cache file.
            self.rebuild_cache_resilient();
            return Ok(());
        }
        self.write_snapshot(&self.doc)?;
        self.rebuild_cache_resilient();
        Ok(())
    }

    /// Apply several log changes as one batch and write the snapshot once.
    /// Used by sample data, import and delete-all so a failure leaves the
    /// previous snapshot file intact instead of half-written. Transactional
    /// like [`upsert`](Self::upsert).
    pub fn apply_batch(
        &mut self,
        logs: &[DayLog],
        delete_dates: &[NaiveDate],
    ) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        let mut candidate = self.doc.clone();
        for date in delete_dates {
            delete_log(&mut candidate, *date);
        }
        for log in logs {
            upsert_log(&mut candidate, log);
        }
        self.commit_candidate(candidate, true)
    }

    /// Merge imported days in one atomic batch and advance `data_generation`
    /// so any pre-import Undo toast can never write across the imported dataset.
    pub fn import_days(&mut self, logs: &[DayLog]) -> Result<(), StoreError> {
        self.apply_batch(logs, &[])?;
        self.data_generation = self.data_generation.wrapping_add(1);
        Ok(())
    }

    /// Enter a separate in-memory demo dataset. The real document is kept as
    /// an in-memory plaintext backup and the cache switches to memory, so
    /// nothing from the demo can reach the snapshot file, cache or sync.
    pub fn enter_demo(&mut self, sample: &[DayLog], aim: Aim) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        // Build the demo document off to the side so a failure leaves the
        // real entries untouched.
        let mut demo_doc = EntryDoc::new();
        for log in sample {
            upsert_log(&mut demo_doc, log);
        }
        set_aim(&mut demo_doc, &aim);
        let logs = logs_from_doc(&demo_doc);
        let demo_cache = open_memory_cache(&logs);
        let backup = if self.in_demo {
            match &self.demo_backup {
                Some(bytes) => bytes.clone(),
                None => Zeroizing::new(snapshot(&self.doc)?),
            }
        } else {
            Zeroizing::new(snapshot(&self.doc)?)
        };
        self.doc = demo_doc;
        self.cache = demo_cache;
        self.cache_path = None;
        self.demo_backup = Some(backup);
        self.in_demo = true;
        self.data_generation = self.data_generation.wrapping_add(1);
        tracing::info!(days = sample.len(), "demo mode entered (in memory only)");
        Ok(())
    }

    /// Leave demo mode and restore the real entries exactly as they were
    /// before the demo opened. Disk was never touched while in demo.
    pub fn exit_demo(&mut self) -> Result<(), StoreError> {
        if !self.in_demo {
            return Ok(());
        }
        let backup = self
            .demo_backup
            .as_deref()
            .map(|v| v.as_slice())
            .ok_or(StoreError::Locked)?;
        let real_doc = load_snapshot_doc(backup)?;
        let logs = logs_from_doc(&real_doc);
        let (cache, active_cache_path) = if self.has_lock || self.device_keys.is_some() {
            (open_memory_cache(&logs), None)
        } else {
            open_cache_for_store(&self.data_dir().join(CACHE_FILE), &logs)
        };
        self.doc = real_doc;
        self.cache = cache;
        self.cache_path = active_cache_path;
        self.demo_backup = None;
        self.in_demo = false;
        self.data_generation = self.data_generation.wrapping_add(1);
        tracing::info!("demo mode exited");
        Ok(())
    }

    /// Snapshot bytes to hand to the Iroh P2P transport for sharing with
    /// peers (consumed by the `menstrual-sync` node — see `crate::sync`).
    /// Refuses while locked so a locked store takes no part in sync, and
    /// while in demo so demo data never leaves the device.
    pub fn export_snapshot(&self) -> Result<Vec<u8>, StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        Ok(snapshot(&self.doc)?)
    }

    /// Import peer snapshot bytes, merge into the CRDT, persist it, and
    /// rebuild the cache. Transactional: a failed import leaves the document
    /// and snapshot unchanged with no imported ops retained for a later save.
    /// (Called by the `menstrual-sync` node — see `crate::sync`.)
    pub fn import_snapshot(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        let mut candidate = self.doc.clone();
        merge(&mut candidate, load_snapshot(bytes)?);
        if candidate.same_content(&self.doc) {
            // Nothing new arrived; skip the write so two synced devices do
            // not keep triggering each other's local-change debounce.
            return Ok(());
        }
        self.commit_candidate(candidate, false)
    }

    /// Atomically verify that `remote_id` is still confirmed with `k_pair`
    /// and import `bytes` under the same store lock. Returns `Ok(true)` if
    /// new updates arrived, `Ok(false)` if nothing changed, or
    /// `Err(StoreError::PairingMissing)` if the device was removed, re-paired
    /// with a new key, or wiped by "Delete all data".
    pub fn import_authorized_snapshot(
        &mut self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
        bytes: &[u8],
    ) -> Result<bool, StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        if !self.is_confirmed_with_key(remote_id, k_pair) {
            return Err(StoreError::PairingMissing);
        }
        let peer = load_snapshot(bytes)?;
        let mut candidate = self.doc.clone();
        merge(&mut candidate, peer.clone());
        // With several devices a day could come back through one that has not
        // heard of the deletion yet, so then the marks stay.
        if self.device_state()?.paired.len() == 1 {
            candidate.forget_deleted_known_to(&peer);
        }
        if candidate.same_content(&self.doc) {
            return Ok(false);
        }
        self.commit_candidate(candidate, false)?;
        Ok(true)
    }

    fn is_confirmed_with_key(&self, id: EndpointId, k_pair: &[u8; 32]) -> bool {
        let Ok(device) = self.device_state() else {
            return false;
        };
        let id_text = id.to_string();
        device.paired.iter().any(|p| {
            p.confirmed
                && p.id == id_text
                && p.to_record()
                    .map(|r| bool::from(r.k_pair.ct_eq(k_pair)))
                    .unwrap_or(false)
        })
    }

    /// Monotonic counter of local entry changes. Imports do not advance it.
    pub fn change_counter(&self) -> u64 {
        self.change_counter
    }

    /// The permanent device identity (secret key, id, editable name).
    pub fn device_identity(&self) -> Result<DeviceIdentity, StoreError> {
        let device = self.device_state()?;
        device
            .identity()
            .map_err(|_| StoreError::Container("device state is damaged"))
    }

    /// This device's editable name.
    pub fn device_name(&self) -> Result<String, StoreError> {
        Ok(self.device_state()?.name.clone())
    }

    /// Rename this device. Persists atomically with the entries/pairings.
    pub fn set_device_name(&mut self, name: &str) -> Result<String, StoreError> {
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        let mut next = self.device_state()?.clone();
        next.name = menstrual_sync::sanitize_device_name(name);
        self.write_snapshot_with_state(&next, &self.doc)?;
        let saved = next.name.clone();
        self.device = Some(next);
        Ok(saved)
    }

    /// All persisted pairings, including hidden pending ones.
    pub fn paired_devices(&self) -> Result<Vec<PairedDeviceRecord>, StoreError> {
        let device = self.device_state()?;
        device
            .paired_records()
            .map_err(|_| StoreError::Container("device state is damaged"))
    }

    /// Persisted pairing rows including their last-sync stamps (for Devices).
    pub fn paired_device_infos(&self) -> Result<Vec<PairedDeviceInfo>, StoreError> {
        let device = self.device_state()?;
        let mut out = Vec::with_capacity(device.paired.len());
        for p in &device.paired {
            let record = p
                .to_record()
                .map_err(|_| StoreError::Container("device state is damaged"))?;
            out.push(PairedDeviceInfo {
                id: record.id,
                name: record.name.clone(),
                last_sync: p.last_sync.clone(),
                confirmed: p.confirmed,
            });
        }
        Ok(out)
    }

    fn device_state(&self) -> Result<&DeviceState, StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        self.device.as_ref().ok_or(StoreError::Locked)
    }

    fn ensure_device_writable(&self) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        Ok(())
    }

    fn write_device_state(&mut self, next: DeviceState) -> Result<(), StoreError> {
        self.write_snapshot_with_state(&next, &self.doc)?;
        self.device = Some(next);
        Ok(())
    }

    /// Persist a pending pairing entry (not shown in the Devices list until
    /// confirmed), keeping any existing confirmed pairing for the same device
    /// intact until confirmation completes.
    pub fn add_pending_pairing(&mut self, peer: PairedDeviceRecord) -> Result<(), StoreError> {
        self.ensure_device_writable()?;
        let mut next = self.device_state()?.clone();
        let mut stored = StoredPairing::from_record(&peer);
        stored.confirmed = false;
        stored.last_sync = None;
        // Only replace a prior unconfirmed entry for this device; keep any
        // working confirmed pairing intact so a failed re-pair never destroys it.
        next.paired.retain(|p| !(p.id == stored.id && !p.confirmed));
        next.paired.push(stored);
        self.write_device_state(next)
    }

    pub fn set_pairing_confirmed(
        &mut self,
        id: EndpointId,
        confirmed: bool,
    ) -> Result<(), StoreError> {
        self.ensure_device_writable()?;
        let mut next = self.device_state()?.clone();
        let id_text = id.to_string();
        if confirmed {
            let pending_idx = next
                .paired
                .iter()
                .position(|p| p.id == id_text && !p.confirmed)
                .ok_or(StoreError::PairingMissing)?;
            let mut promoted = next.paired.remove(pending_idx);
            promoted.confirmed = true;
            let old_confirmed = next
                .paired
                .iter()
                .position(|p| p.id == id_text && p.confirmed)
                .map(|idx| next.paired.remove(idx));
            next.paired.push(promoted);
            self.write_device_state(next)?;
            if let Some(old) = old_confirmed {
                self.replaced_pairing_backups.insert(id, old);
            }
            Ok(())
        } else {
            let Some(entry) = next.paired.iter_mut().find(|p| p.id == id_text) else {
                return Err(StoreError::PairingMissing);
            };
            entry.confirmed = false;
            self.write_device_state(next)
        }
    }

    /// Finalize a confirmed pairing by discarding any rollback backup of an
    /// older pairing it replaced.
    pub fn commit_pairing(&mut self, id: EndpointId) {
        self.replaced_pairing_backups.remove(&id);
    }

    /// Roll back an in-flight pairing (pending or uncommitted-confirmed):
    /// removes the half-finished entry and restores any prior confirmed
    /// pairing (with its `k_pair` and `last_sync`).
    pub fn rollback_pairing(&mut self, id: EndpointId) -> Result<(), StoreError> {
        self.ensure_device_writable()?;
        let mut next = self.device_state()?.clone();
        let id_text = id.to_string();
        let had_pending = next.paired.iter().any(|p| p.id == id_text && !p.confirmed);
        if had_pending {
            next.paired.retain(|p| !(p.id == id_text && !p.confirmed));
            self.write_device_state(next)?;
            self.replaced_pairing_backups.remove(&id);
            return Ok(());
        }
        let had_entry = next.paired.iter().any(|p| p.id == id_text);
        let backup = self.replaced_pairing_backups.get(&id).cloned();
        if !had_entry && backup.is_none() {
            return Ok(());
        }
        next.paired.retain(|p| p.id != id_text);
        if let Some(old) = backup {
            next.paired.push(old);
        }
        self.write_device_state(next)?;
        self.replaced_pairing_backups.remove(&id);
        Ok(())
    }

    pub fn remove_pairing(&mut self, id: EndpointId) -> Result<(), StoreError> {
        self.ensure_device_writable()?;
        let mut next = self.device_state()?.clone();
        let id_text = id.to_string();
        let before = next.paired.len();
        next.paired.retain(|p| p.id != id_text);
        if next.paired.len() == before {
            self.replaced_pairing_backups.remove(&id);
            return Ok(());
        }
        self.write_device_state(next)?;
        self.replaced_pairing_backups.remove(&id);
        Ok(())
    }

    /// Record a successful exchange timestamp only if `id` is still confirmed
    /// with the exact `k_pair` used on the connection (under the same lock).
    pub fn mark_synced_authorized(
        &mut self,
        id: EndpointId,
        k_pair: &[u8; 32],
        timestamp: &str,
    ) -> Result<(), StoreError> {
        self.ensure_device_writable()?;
        if !self.is_confirmed_with_key(id, k_pair) {
            return Err(StoreError::PairingMissing);
        }
        let mut next = self.device_state()?.clone();
        let id_text = id.to_string();
        let Some(entry) = next
            .paired
            .iter_mut()
            .find(|p| p.id == id_text && p.confirmed)
        else {
            return Err(StoreError::PairingMissing);
        };
        entry.last_sync = Some(timestamp.to_string());
        self.write_device_state(next)
    }

    /// Delete everything: replace the CRDT with a brand-new document
    /// (no history) and a fresh permanent device key, drop all pairings, the
    /// read cache, the plaintext reminder state and the passphrase lock with
    /// its biometric key. Rollback-safe: a failed write leaves the previous
    /// container, state and memory untouched.
    pub fn delete_all_data(&mut self) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            return Err(StoreError::DemoMode);
        }
        let old_name = self
            .device
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let new_device = DeviceState::generate(&old_name);
        let new_doc = EntryDoc::new();
        self.write_snapshot_with_state(&new_device, &new_doc)?;
        self.doc = new_doc;
        self.device = Some(new_device);
        self.replaced_pairing_backups.clear();
        self.change_counter = self.change_counter.wrapping_add(1);

        let dir = self.data_dir().to_path_buf();
        // The entries are gone already; without this step the store only stays
        // empty behind the old passphrase.
        if self.has_lock {
            if let Err(e) = self.remove_lock_of_empty_store(&dir) {
                tracing::error!(error = %e, "the passphrase could not be removed");
            }
        }

        // Drop the read cache with the old entries and start a fresh empty one,
        // as a file only where a new store would have one.
        self.cache_path = None;
        self.cache = open_memory_cache(&[]);
        let cache_path = dir.join(CACHE_FILE);
        remove_cache_files(&cache_path);
        if self.mek.is_none() {
            let (cache, active) = open_cache_for_store(&cache_path, &[]);
            self.cache = cache;
            self.cache_path = active;
        }

        remove_notified_state(&dir);
        let _ = remove_if_exists(&dir.join("svea_peers.json"));
        self.data_generation = self.data_generation.wrapping_add(1);
        tracing::info!("all data deleted; new document and device key created");
        Ok(())
    }

    /// Take the passphrase lock off a store that was just emptied. The file
    /// goes before its key, so a crash in between never leaves a file that no
    /// key opens; without any file the next start is a first start.
    fn remove_lock_of_empty_store(&mut self, dir: &Path) -> Result<(), StoreError> {
        // Phones encrypt without a passphrase as well: that key comes first.
        let device_mek = match self.device_keys.as_deref() {
            Some(keys) => Some(
                device_key::load_or_create(dir, keys, || false).map_err(StoreError::DeviceKey)?,
            ),
            None => None,
        };
        let bio_ids = collect_bio_ids(dir);
        let removed = remove_if_exists(&self.snapshot_path)
            .and_then(|()| cleanup_recovery_files(dir, &self.snapshot_path))
            .and_then(|()| remove_if_exists(&dir.join(KEYMETA_COPY)))
            .and_then(|()| remove_if_exists(&dir.join(KEYMETA_FILE)));
        if let Err(e) = removed {
            // Still locked with the same passphrase: put the empty file back.
            self.write_snapshot(&self.doc)?;
            return Err(e.into());
        }
        for id in bio_ids {
            self.delete_biometric_id(&id);
        }
        self.mek = device_mek;
        self.has_lock = false;
        self.write_snapshot(&self.doc)
    }

    /// Encode the current device state with the current entries document into
    /// the versioned container payload.
    fn container_bytes(&self) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        let device = self.device.as_ref().ok_or(StoreError::Locked)?;
        encode_container(device, &snapshot(&self.doc)?).map_err(StoreError::Container)
    }

    /// Write `doc` as the snapshot file (never mutating in-memory state).
    /// The write goes through an atomic temp file + rename so a failure
    /// leaves the previous snapshot bytes on disk.
    fn write_snapshot(&self, doc: &EntryDoc) -> Result<(), StoreError> {
        let device = self.device.as_ref().ok_or(StoreError::Locked)?;
        self.write_snapshot_with_state(device, doc)
    }

    fn write_snapshot_with_state(
        &self,
        device: &DeviceState,
        doc: &EntryDoc,
    ) -> Result<(), StoreError> {
        let body = encode_container(device, &snapshot(doc)?).map_err(StoreError::Container)?;
        let bytes: Vec<u8> = match &self.mek {
            Some(mek) => SnapshotCipher::encrypt(mek, &body)?,
            // Never plain text on a phone or next to a lock.
            None if self.has_lock || self.device_keys.is_some() => {
                return Err(StoreError::Locked)
            }
            None => body.to_vec(),
        };
        if fail_point(FAIL_OP_SAVE) {
            return Err(StoreError::IO(std::io::Error::new(
                std::io::ErrorKind::Other,
                "simulated save failure",
            )));
        }
        note_save_write();
        write_atomic(&self.snapshot_path, &bytes)?;
        Ok(())
    }

    /// Persist a candidate document, then swap it into `self.doc` and rebuild
    /// the cache. A failed write leaves the previous document/cache untouched;
    /// once the snapshot is on disk a cache problem only falls back to memory
    /// and is never reported as a failed save.
    fn commit_candidate(
        &mut self,
        mut candidate: EntryDoc,
        local_change: bool,
    ) -> Result<(), StoreError> {
        if self.is_locked() {
            return Err(StoreError::Locked);
        }
        if self.in_demo {
            // Demo mode is in memory only: build the memory cache before
            // swapping so an error leaves the previous demo state intact.
            let logs = logs_from_doc(&candidate);
            let cache = open_memory_cache(&logs);
            self.doc = candidate;
            self.cache = cache;
            self.cache_path = None;
            return Ok(());
        }
        if self.device_state()?.paired.is_empty() {
            candidate.forget_deleted();
        }
        self.write_snapshot(&candidate)?;
        self.doc = candidate;
        if local_change {
            self.change_counter = self.change_counter.wrapping_add(1);
        }
        self.rebuild_cache_resilient();
        Ok(())
    }

    /// Rebuild the read cache from the current CRDT state. A cache error is
    /// never propagated to callers: it is handled by discarding/rebuilding the
    /// cache file or falling back to an in-memory cache for this session.
    fn rebuild_cache_resilient(&mut self) {
        let logs = logs_from_doc(&self.doc);
        let first_ok = if fail_point(FAIL_OP_CACHE) {
            false
        } else {
            self.cache.rebuild(&logs).is_ok()
        };
        if first_ok {
            return;
        }
        if let Some(path) = self.cache_path.clone() {
            tracing::warn!(
                path = %path.display(),
                "cache update failed; discarding cache file and rebuilding from document"
            );
            // Drop the old file connection before removing sidecars.
            self.cache = open_memory_cache(&logs);
            remove_cache_files(&path);
            match open_and_rebuild(&path, &logs) {
                Ok(cache) => {
                    self.cache = cache;
                    return;
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        path = %path.display(),
                        "cache file could not be rebuilt; using an in-memory cache for this session"
                    );
                }
            }
        } else {
            tracing::warn!("cache update failed; rebuilding in-memory cache from document");
        }
        self.cache = open_memory_cache(&logs);
        self.cache_path = None;
    }
}

/// Verify an encrypted snapshot file by reading it back from disk, decrypting
/// under `mek`, decoding the container, and loading the entries.
fn verify_encrypted_snapshot_file(path: &Path, mek: &Mek) -> Result<(), StoreError> {
    if fail_point(FAIL_OP_VERIFY_READBACK) {
        return Err(StoreError::EntriesUnreadable);
    }
    let disk_bytes = std::fs::read(path)?;
    let plain = SnapshotCipher::decrypt(mek, &disk_bytes)?;
    let (_device, entry_bytes) =
        decode_container(&plain).map_err(|_| StoreError::EntriesUnreadable)?;
    let _doc = load_snapshot_doc(&entry_bytes)?;
    Ok(())
}

/// Verify both `keymeta.json` and `keymeta.json.bak` by reading them back from
/// disk, confirming they are identical, and unwrapping `expected_mek`.
fn verify_keymeta_pair(
    dir: &Path,
    passphrase: &[u8],
    expected_mek: &Mek,
) -> Result<(), StoreError> {
    if fail_point(FAIL_OP_VERIFY_READBACK) {
        return Err(StoreError::Security(SecurityError::Storage));
    }
    let main_meta = KeyMeta::load_main(dir)?;
    let copy_meta = KeyMeta::load_copy(dir)?;
    if main_meta != copy_meta {
        return Err(StoreError::Security(SecurityError::Storage));
    }
    let unwrapped = unwrap_pin(&main_meta, passphrase)?;
    if !mek_eq(&unwrapped, expected_mek) {
        return Err(StoreError::Security(SecurityError::Storage));
    }
    Ok(())
}

/// Passphrase attempt throttle check: refuse while a persisted retry delay
/// is still active.
fn check_retry(meta: &KeyMeta) -> Result<(), StoreError> {
    let wait = meta.retry_remaining(unix_now_secs());
    if wait > 0 {
        Err(StoreError::Security(SecurityError::RetryAfter(wait)))
    } else {
        Ok(())
    }
}

/// Record one failed passphrase attempt and persist the next allowed time
/// before verification runs so a crash/kill mid-check grants no free guess.
fn record_failed_attempt(meta: &KeyMeta, dir: &Path) -> Result<(), StoreError> {
    let mut failed = meta.clone();
    failed.record_failed_attempt(unix_now_secs());
    failed.save_state(dir)?;
    Ok(())
}

fn note_save_write() {
    #[cfg(test)]
    SAVE_WRITES.with(|c| c.set(c.get() + 1));
}

/// Open `path` and rebuild the cache with `logs`, verifying that the rows can
/// also be read back.
fn open_and_rebuild(path: &Path, logs: &[DayLog]) -> Result<Cache, CacheError> {
    let mut cache = Cache::open(path)?;
    cache.rebuild(logs)?;
    cache.all_days()?;
    Ok(cache)
}

/// Open the file cache for a session. If it cannot be opened, rebuilt, or
/// read back, discard the cache file (and SQLite sidecars) and try once more
/// from the document. If that also fails (read-only/locked/unusable path),
/// fall back to an in-memory cache for this session and log a warning.
/// Returns the cache plus `Some(path)` when file-backed or `None` for memory.
fn open_cache_for_store(path: &Path, logs: &[DayLog]) -> (Cache, Option<PathBuf>) {
    match open_and_rebuild(path, logs) {
        Ok(cache) => (cache, Some(path.to_path_buf())),
        Err(first) => {
            tracing::warn!(
                error = %first,
                path = %path.display(),
                "cache file could not be used; discarding it and rebuilding from document"
            );
            remove_cache_files(path);
            match open_and_rebuild(path, logs) {
                Ok(cache) => {
                    tracing::info!(path = %path.display(), "cache file rebuilt from document");
                    (cache, Some(path.to_path_buf()))
                }
                Err(second) => {
                    tracing::warn!(
                        error = %second,
                        path = %path.display(),
                        "cache file could not be rebuilt; using an in-memory cache for this session"
                    );
                    (open_memory_cache(logs), None)
                }
            }
        }
    }
}

/// Build an in-memory cache with `logs`. In-memory SQLite has no file failure
/// modes, so this never blocks startup or saving.
fn open_memory_cache(logs: &[DayLog]) -> Cache {
    match open_and_rebuild(Path::new(":memory:"), logs) {
        Ok(cache) => cache,
        Err(e) => {
            tracing::error!(error = %e, "in-memory cache failed; retrying fresh");
            Cache::open(":memory:")
                .and_then(|mut cache| {
                    cache.rebuild(logs)?;
                    Ok(cache)
                })
                .expect("in-memory SQLite cache must be available")
        }
    }
}

/// Discard the cache file and its `-journal`/`-wal`/`-shm` sidecars. Only
/// regular files are removed: a directory at that path is left alone and the
/// caller falls back to the in-memory cache.
fn remove_cache_files(cache_path: &Path) {
    let mut paths = vec![cache_path.to_path_buf()];
    if let Some(name) = cache_path.file_name().and_then(|n| n.to_str()) {
        let parent = cache_path.parent().unwrap_or_else(|| Path::new("."));
        for suffix in CACHE_SIDECAR_SUFFIXES {
            paths.push(parent.join(format!("{name}{suffix}")));
        }
    }
    for path in paths {
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_file() => {
                if let Err(e) = std::fs::remove_file(&path) {
                    tracing::warn!(
                        error = %e,
                        path = %path.display(),
                        "could not remove cache file"
                    );
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
}

/// Files that mark a folder as holding Süvea data. Used when choosing the
/// default data folder: an empty folder that cannot be used may be skipped,
/// but a folder with any of these files that fails to open must stop the
/// search and show recovery.
pub const DATA_FILES: &[&str] = &[
    "svea.loro",
    "keymeta.json",
    "keymeta.json.bak",
    "keymeta.json.old",
    "svea.loro.new",
    DEVICE_KEY_FILE,
    "svea_cache.db",
    "svea_cache.db-journal",
    "svea_cache.db-wal",
    "svea_cache.db-shm",
    "svea.tmp",
    "keymeta.tmp",
    "keymeta.json.tmp",
    "svea.loro.tmp",
];

/// Files that a device key may be needed for. While one exists, a missing
/// device key is an error. The cache is only a copy and does not count.
fn is_entry_or_lock_file(name: &str) -> bool {
    (name.starts_with("svea.loro") || name.starts_with("keymeta")) && !name.ends_with(".tmp")
}

/// The secure key storage of this platform; `None` on computers.
#[cfg(target_os = "android")]
fn platform_device_keys() -> Option<Arc<dyn DeviceKeyStore>> {
    Some(Arc::new(crate::device_key_android::AndroidKeystore))
}

#[cfg(target_os = "ios")]
fn platform_device_keys() -> Option<Arc<dyn DeviceKeyStore>> {
    Some(Arc::new(crate::device_key_ios::IosKeychain))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn platform_device_keys() -> Option<Arc<dyn DeviceKeyStore>> {
    None
}

/// The platform biometric keystore; `None` on computers.
#[cfg(target_os = "android")]
fn platform_biometrics() -> Option<Arc<dyn BiometricKeyStore>> {
    Some(Arc::new(crate::biometric_android::AndroidBiometrics))
}

#[cfg(target_os = "ios")]
fn platform_biometrics() -> Option<Arc<dyn BiometricKeyStore>> {
    Some(Arc::new(crate::biometric_ios::IosBiometrics))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn platform_biometrics() -> Option<Arc<dyn BiometricKeyStore>> {
    None
}

/// Collect any distinct biometric key ids referenced in `keymeta.json`,
/// `keymeta.json.bak`, or `keymeta.json.old` inside `dir`.
fn collect_bio_ids(dir: &Path) -> Vec<String> {
    let mut ids = Vec::new();
    for name in [KEYMETA_FILE, KEYMETA_COPY, KEYMETA_BACKUP] {
        let Ok(bytes) = std::fs::read(dir.join(name)) else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<KeyMeta>(&bytes) else {
            continue;
        };
        if let Some(bio) = meta.bio {
            if !ids.contains(&bio.id) {
                ids.push(bio.id);
            }
        }
    }
    ids
}

/// Whether `dir` holds any Süvea data file.
pub fn has_suvea_data(dir: &Path) -> bool {
    DATA_FILES.iter().any(|name| dir.join(name).exists())
}

/// Copy the folder's data files into a new, uniquely named folder under
/// `dest_root`, leaving the originals untouched. Returns the created folder.
/// Used by the recovery screen's "Save a copy of the file".
pub fn save_recovery_copy(
    dir: &Path,
    dest_root: &Path,
    stamp: u64,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dest_root)?;
    let mut dest = dest_root.join(format!("suvea-recovery-{stamp}"));
    let mut n = 1u32;
    while dest.exists() {
        dest = dest_root.join(format!("suvea-recovery-{stamp}-{n}"));
        n += 1;
    }
    std::fs::create_dir(&dest)?;
    let mut copied = 0usize;
    let result = (|| -> std::io::Result<()> {
        for name in DATA_FILES {
            let src = dir.join(name);
            if !src.is_file() {
                continue;
            }
            let bytes = std::fs::read(&src)?;
            std::fs::write(dest.join(name), &bytes)?;
            copied += 1;
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(e);
    }
    if copied == 0 {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no Süvea data file found",
        ));
    }
    Ok(dest)
}

/// Start fresh while keeping the old data: rename every existing data file
/// to `<name>.old-<stamp>` (never delete it), delete any platform biometric
/// keys bound to the old lock, then return the rename pairs. On any failure
/// the completed renames are rolled back and biometric keys are untouched.
pub fn start_fresh_keep_old(
    dir: &Path,
    stamp: u64,
) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    start_fresh_keep_old_with_biometrics(dir, stamp, platform_biometrics().as_deref())
}

fn start_fresh_keep_old_with_biometrics(
    dir: &Path,
    stamp: u64,
    biometrics: Option<&dyn BiometricKeyStore>,
) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let bio_ids = collect_bio_ids(dir);
    let mut renamed: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| -> std::io::Result<()> {
        for name in DATA_FILES {
            let src = dir.join(name);
            if !src.exists() {
                continue;
            }
            let mut dest = dir.join(format!("{name}.old-{stamp}"));
            let mut n = 1u32;
            while dest.exists() {
                dest = dir.join(format!("{name}.old-{stamp}-{n}"));
                n += 1;
            }
            std::fs::rename(&src, &dest)?;
            renamed.push((src, dest));
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (src, dest) in renamed.into_iter().rev() {
            let _ = std::fs::rename(&dest, &src);
        }
        return Err(e);
    }
    if let Some(bio) = biometrics {
        for id in bio_ids {
            bio.delete(&id);
        }
    }
    Ok(renamed)
}

fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Whether a passphrase lock exists for `dir` (keymeta or its rotation
/// backup). Unreadable keymeta counts as locked so reminder state is never
/// written beside something that may be a lock.
pub(crate) fn lock_exists(dir: &Path) -> bool {
    match KeyMeta::load(dir) {
        Ok(Some(_)) => true,
        Ok(None) => dir.join(KEYMETA_BACKUP).exists(),
        Err(_) => true,
    }
}

/// Delete the plaintext reminder-state file (`svea_notified.json`) once a
/// lock exists. Best-effort: failure is only a warning (never blocks the
/// lock) and the warning never includes the file's contents.
fn remove_notified_state(dir: &Path) {
    let _gate = REMINDER_FILE_GATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = dir.join(crate::notify::NOTIFIED_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            tracing::warn!(
                error = %e,
                "could not delete plaintext reminder state"
            );
        }
    }
}

/// Remove in-flight rotation files and temp leftovers once a key/snapshot
/// pair is committed (or recovery chose one). Deletes old key material.
fn cleanup_recovery_files(dir: &Path, snapshot_path: &Path) -> std::io::Result<()> {
    let keymeta = dir.join(KEYMETA_FILE);
    let backup = dir.join(KEYMETA_BACKUP);
    let staging = dir.join(SNAPSHOT_STAGING);
    remove_if_exists(&staging)?;
    remove_if_exists(&backup)?;
    for tmp in [
        atomic_tmp_path(&keymeta),
        atomic_tmp_path(&backup),
        atomic_tmp_path(&staging),
        atomic_tmp_path(snapshot_path),
    ] {
        remove_if_exists(&tmp)?;
    }
    Ok(())
}

fn load_snapshot_doc(plain: &[u8]) -> Result<EntryDoc, StoreError> {
    if plain.is_empty() {
        return Ok(EntryDoc::new());
    }
    Ok(load_snapshot(plain)?)
}

fn decrypt_if_encrypted(mek: &Mek, bytes: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if !SnapshotCipher::is_encrypted(bytes) {
        return None;
    }
    SnapshotCipher::decrypt(mek, bytes).ok()
}

fn parse_keymeta_bytes(bytes: &[u8]) -> Result<KeyMeta, StoreError> {
    KeyMeta::from_bytes(bytes).map_err(StoreError::Security)
}

/// Süvea's own folder inside the place where the system keeps the data of
/// programs: the entries (`svea_data`) and on Windows the WebView2 profile
/// (`webview`). Kept separate from the program so updates and uninstalls can
/// never delete entries.
#[cfg(any(not(target_os = "android"), test))]
pub(crate) const APP_DIR: &str = "dev.suvea.app";

/// Resolve `%LOCALAPPDATA%\dev.suvea.app` from the raw `LOCALAPPDATA` value.
/// Returns `None` when the variable is missing, blank, or relative — never
/// falls back to another folder.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_app_base_dir_from(
    local_app_data: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let raw = local_app_data?;
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute() || path.as_os_str().to_string_lossy().trim().is_empty() {
        return None;
    }
    Some(path.join(APP_DIR))
}

/// Windows data directories derived from `LOCALAPPDATA`: either the single
/// `%LOCALAPPDATA%\dev.suvea.app\svea_data` path or empty when missing/invalid.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_data_dirs_from(local_app_data: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    windows_app_base_dir_from(local_app_data)
        .map(|base| vec![base.join("svea_data")])
        .unwrap_or_default()
}

#[cfg(target_os = "windows")]
pub(crate) fn windows_data_dir() -> Option<PathBuf> {
    windows_app_base_dir_from(std::env::var_os("LOCALAPPDATA").as_deref())
        .map(|base| base.join("svea_data"))
}

#[cfg(target_os = "windows")]
pub(crate) fn windows_webview_dir() -> Option<PathBuf> {
    windows_app_base_dir_from(std::env::var_os("LOCALAPPDATA").as_deref())
        .map(|base| base.join("webview"))
}

/// `<home>/Library/Application Support/dev.suvea.app/svea_data`, on Macs and
/// inside the app's own folder on iPhone and iPad.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn apple_data_dirs_from(home: Option<PathBuf>) -> Vec<PathBuf> {
    home.filter(|home| home.is_absolute())
        .map(|home| home.join("Library/Application Support").join(APP_DIR).join("svea_data"))
        .into_iter()
        .collect()
}

/// `$XDG_DATA_HOME/dev.suvea.app/svea_data`, by default in `~/.local/share`.
#[cfg(any(target_os = "linux", test))]
fn linux_data_dirs_from(data_home: Option<PathBuf>, home: Option<PathBuf>) -> Vec<PathBuf> {
    data_home
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.filter(|home| home.is_absolute()).map(|home| home.join(".local/share"))
        })
        .map(|dir| dir.join(APP_DIR).join("svea_data"))
        .into_iter()
        .collect()
}

/// The one folder of this system for the entries. Empty when the system does
/// not name one: never the folder of the program, which an update replaces and
/// which is often read-only.
fn default_data_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    return windows_data_dirs_from(std::env::var_os("LOCALAPPDATA").as_deref());
    #[cfg(target_os = "android")]
    return crate::data_dir_android::app_files_dir()
        .map(|dir| dir.join("svea_data"))
        .into_iter()
        .collect();
    #[cfg(target_os = "ios")]
    return apple_data_dirs_from(Some(crate::data_dir_ios::home()));
    #[cfg(target_os = "macos")]
    return apple_data_dirs_from(std::env::var_os("HOME").map(PathBuf::from));
    #[cfg(target_os = "linux")]
    return linux_data_dirs_from(
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use menstrual_core::symptom::Symptom;
    use menstrual_core::purpose::Purpose;
    use menstrual_core::sync::logs_from_doc;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn now() -> chrono::NaiveDateTime {
        chrono::Utc::now().naive_utc()
    }

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-store-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Test helper: expire a persisted retry delay without sleeping.
    fn expire_retry(dir: &Path) {
        if let Some(mut meta) = KeyMeta::load(dir).unwrap() {
            meta.next_allowed_at = 0;
            meta.save_state(dir).unwrap();
        }
    }

    #[test]
    fn a_pregnancy_keeps_bleeding_and_periods_apart() {
        use menstrual_core::purpose::{Aim, Purpose};

        let dir = unique_dir("pregnancy");
        let mut store = Store::open(&dir).unwrap();
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        for date in [d(1, 1), d(5, 1)] {
            let mut log = DayLog::new(date, now());
            log.bleeding = true;
            log.flow = Flow::Light;
            store.upsert(log).unwrap();
        }
        store.set_aim(Aim::default().switched(Purpose::Pregnant, d(2, 10), Some(d(1, 1)))).unwrap();
        let runs = |store: &Store| store.all_days().unwrap().iter().map(|l| l.run).collect::<Vec<_>>();
        assert_eq!(runs(&store), [Some(0), None]);

        store.set_aim(store.aim().ended(d(6, 1))).unwrap();
        store.period_back(d(8, 1)).unwrap();
        assert!(!store.aim().paused());
        store.save().unwrap();
        drop(store);
        let store = Store::open(&dir).unwrap();
        assert_eq!(runs(&store), [Some(0), None, Some(1)]);
        assert!(store.all_days().unwrap()[2].is_period(), "entered along with it");
        assert_eq!(store.pauses().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upsert_persists_across_reopen() {
        let dir = unique_dir("persist");
        let mut store = Store::open(&dir).unwrap();
        assert!(store.all_days().unwrap().is_empty());

        let d = NaiveDate::from_ymd_opt(2024, 6, 1).unwrap();
        let mut log = DayLog::new(d, now());
        log.bleeding = true;
        log.flow = Flow::Heavy;
        log.symptoms = vec![Symptom::Cramps];
        log.set_attr("bbt", serde_json::json!(36.6));
        store.upsert(log).unwrap();
        store.save().unwrap();
        drop(store);

        // Reopen from disk: the cache is rebuilt and the day is present.
        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, d);
        assert_eq!(days[0].flow, Flow::Heavy);
        assert!(days[0].bleeding);
        assert_eq!(days[0].symptoms, vec![Symptom::Cramps]);
        let expected = serde_json::json!(36.6);
        assert_eq!(days[0].extra.get("bbt"), Some(&expected));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lock_setup_unlock_round_trip() {
        let dir = unique_dir("lock");
        let mut store = Store::open(&dir).unwrap();
        assert!(!store.has_lock());
        assert!(!store.is_locked());

        let d = NaiveDate::from_ymd_opt(2024, 6, 1).unwrap();
        let mut log = DayLog::new(d, now());
        log.bleeding = true;
        store.upsert(log).unwrap();

        // Setting up the lock encrypts the snapshot on disk and drops the
        // plaintext file cache (memory only from now on).
        assert!(dir.join("svea_cache.db").exists());
        store.setup_lock(b"correct horse").unwrap();
        assert!(store.has_lock());
        assert!(!store.is_locked());
        let raw = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&raw));
        assert!(!dir.join("svea_cache.db").exists());

        // A fresh open sees ciphertext: locked, refusing reads and writes.
        drop(store);
        let mut locked = Store::open(&dir).unwrap();
        assert!(locked.has_lock());
        assert!(locked.is_locked());
        assert!(matches!(locked.all_days(), Err(StoreError::Locked)));
        assert!(matches!(locked.save(), Err(StoreError::Locked)));
        assert!(matches!(
            locked.unlock(b"wrong horse"),
            Err(StoreError::Security(
                menstrual_core::security::SecurityError::WrongPin
            ))
        ));

        // The right passphrase restores everything (after the first failed
        // attempt's one-second retry delay has elapsed).
        expire_retry(&dir);
        locked.unlock(b"correct horse").unwrap();
        assert!(!locked.is_locked());
        let days = locked.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, d);
        assert!(days[0].bleeding);

        // Locking drops the key: reads return Locked again until unlocked.
        locked.lock().unwrap();
        assert!(locked.is_locked());
        assert!(matches!(locked.all_days(), Err(StoreError::Locked)));
        locked.unlock(b"correct horse").unwrap();
        assert_eq!(locked.all_days().unwrap().len(), 1);
        // Still no plaintext cache file at any point while locked.
        assert!(!dir.join("svea_cache.db").exists());

        // Rotating the passphrase keeps the same data, moves the wrap.
        locked.change_passphrase(b"correct horse", b"new horse").unwrap();
        drop(locked);
        let mut rotated = Store::open(&dir).unwrap();
        assert!(rotated.unlock(b"correct horse").is_err());
        expire_retry(&dir);
        rotated.unlock(b"new horse").unwrap();
        assert_eq!(rotated.all_days().unwrap().len(), 1);

        // Rotating the MEK re-encrypts: bytes change, data survives.
        let before = std::fs::read(dir.join("svea.loro")).unwrap();
        rotated.rotate_key(b"new horse").unwrap();
        let after = std::fs::read(dir.join("svea.loro")).unwrap();
        assert_ne!(before, after);
        assert!(SnapshotCipher::is_encrypted(&after));
        drop(rotated);
        let mut again = Store::open(&dir).unwrap();
        assert!(again.unlock(b"wrong horse").is_err());
        expire_retry(&dir);
        again.unlock(b"new horse").unwrap();
        assert_eq!(again.all_days().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn setup_lock_deletes_plaintext_reminder_state() {
        let dir = unique_dir("lock-notified-setup");
        let mut store = Store::open(&dir).unwrap();
        let notified = dir.join(crate::notify::NOTIFIED_FILE);
        std::fs::write(&notified, r#"{"PeriodDue|2026-09-10":"2026-09-10"}"#).unwrap();
        assert!(notified.exists());

        store.setup_lock(b"correct horse").unwrap();
        assert!(store.has_lock());
        assert!(!notified.exists(), "reminder state survived lock setup");
        assert!(KeyMeta::load(&dir).unwrap().is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_locked_store_deletes_plaintext_reminder_state() {
        let dir = unique_dir("lock-notified-open");
        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(b"correct horse").unwrap();
        drop(store);

        let notified = dir.join(crate::notify::NOTIFIED_FILE);
        std::fs::write(&notified, r#"{"FertileStarts|2026-09-10":"2026-09-10"}"#).unwrap();
        assert!(notified.exists());

        let locked = Store::open(&dir).unwrap();
        assert!(locked.is_locked());
        assert!(!notified.exists(), "locked open left reminder state on disk");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reminder_delete_failure_does_not_block_lock_setup_or_open() {
        let dir = unique_dir("lock-notified-fail");
        let mut store = Store::open(&dir).unwrap();
        let notified = dir.join(crate::notify::NOTIFIED_FILE);
        // A directory at the file path makes remove_file fail on every OS.
        std::fs::create_dir_all(&notified).unwrap();
        store.setup_lock(b"correct horse").unwrap();
        assert!(store.has_lock());
        drop(store);

        let locked = Store::open(&dir).unwrap();
        assert!(locked.is_locked(), "open must still succeed while delete fails");
        assert!(notified.is_dir(), "the obstruction was not replaced");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn days_in_range_filters_and_orders() {
        let dir = unique_dir("range");
        let mut store = Store::open(&dir).unwrap();
        for (month, day) in [(1u32, 5), (2, 10), (3, 15)] {
            let date = NaiveDate::from_ymd_opt(2024, month, day).unwrap();
            store.upsert(DayLog::new(date, now())).unwrap();
        }

        let in_range = store
            .days_in_range(
                NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                NaiveDate::from_ymd_opt(2024, 1, 31).unwrap(),
            )
            .unwrap();
        assert_eq!(in_range.len(), 1);
        assert_eq!(
            in_range[0].date,
            NaiveDate::from_ymd_opt(2024, 1, 5).unwrap()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_shares_between_docs() {
        // Export from one store, import into a fresh doc: the data survives.
        // This is the byte pair Iroh would ship to a peer.
        let dir = unique_dir("snapshot");
        let mut store = Store::open(&dir).unwrap();
        let d = NaiveDate::from_ymd_opt(2024, 7, 1).unwrap();
        let mut log = DayLog::new(d, now());
        log.mood = "great".into();
        store.upsert(log).unwrap();

        let bytes = store.export_snapshot().unwrap();
        assert!(!bytes.is_empty());

        let doc = load_snapshot(&bytes).unwrap();
        let loaded = logs_from_doc(&doc);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].mood, "great");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn noted_on(date: NaiveDate, note: &str) -> DayLog {
        let mut l = DayLog::new(date, now());
        l.bleeding = true;
        l.flow = Flow::Moderate;
        l.notes = note.into();
        l
    }

    #[test]
    fn imported_snapshot_persists_across_restart() {
        let dir_a = unique_dir("import-a");
        let mut a = Store::open(&dir_a).unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        a.upsert(noted_on(d, "from peer")).unwrap();
        let bytes = a.export_snapshot().unwrap();

        let dir_b = unique_dir("import-b");
        let mut b = Store::open(&dir_b).unwrap();
        b.import_snapshot(&bytes).unwrap();
        assert_eq!(b.all_days().unwrap().len(), 1);
        drop(b);

        let reopened = Store::open(&dir_b).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 1, "synced day lost on restart");
        assert_eq!(days[0].notes, "from peer");

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn imported_snapshot_is_saved_encrypted_under_lock() {
        let dir_a = unique_dir("import-lock-a");
        let mut a = Store::open(&dir_a).unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        a.upsert(noted_on(d, "encrypted sync")).unwrap();
        let bytes = a.export_snapshot().unwrap();

        let dir_b = unique_dir("import-lock-b");
        let mut b = Store::open(&dir_b).unwrap();
        b.setup_lock(b"correct horse").unwrap();
        b.import_snapshot(&bytes).unwrap();
        assert_eq!(b.all_days().unwrap().len(), 1);
        let raw = std::fs::read(dir_b.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&raw));
        drop(b);

        let mut reopened = Store::open(&dir_b).unwrap();
        assert!(reopened.is_locked());
        reopened.unlock(b"correct horse").unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "encrypted sync");

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn locked_store_refuses_import_and_export_without_changes() {
        let dir_a = unique_dir("locked-sync-a");
        let mut a = Store::open(&dir_a).unwrap();
        a.upsert(noted_on(NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(), "incoming"))
            .unwrap();
        let incoming = a.export_snapshot().unwrap();

        let dir = unique_dir("locked-sync");
        let mut s = Store::open(&dir).unwrap();
        s.upsert(noted_on(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), "original"))
            .unwrap();
        s.setup_lock(b"correct horse").unwrap();
        let before_disk = std::fs::read(dir.join("svea.loro")).unwrap();
        s.lock().unwrap();

        assert!(matches!(s.import_snapshot(&incoming), Err(StoreError::Locked)));
        assert!(matches!(s.export_snapshot(), Err(StoreError::Locked)));
        assert!(s.is_locked());
        assert!(matches!(s.all_days(), Err(StoreError::Locked)), "locked store exposed days");
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), before_disk);

        s.unlock(b"correct horse").unwrap();
        let days = s.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "original");

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_day_preserves_existing_and_creates_missing_only() {
        let dir = unique_dir("ensure-day");
        let mut s = Store::open(&dir).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let created = date.and_hms_opt(8, 0, 0).unwrap();
        let mut existing = DayLog::new(date, created);
        existing.bleeding = true;
        existing.flow = Flow::Heavy;
        existing.symptoms = vec![Symptom::Cramps];
        existing.mood = "mood.good".into();
        existing.notes = "keep everything".into();
        existing.set_attr("bbt", serde_json::json!(36.6));
        s.upsert(existing.clone()).unwrap();

        let later = created + chrono::Duration::hours(5);
        s.ensure_day(date, later).unwrap();
        let days = s.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0], existing, "existing entry was modified");

        let next = date + chrono::Duration::days(1);
        s.ensure_day(next, later).unwrap();
        let days = s.all_days().unwrap();
        assert_eq!(days.len(), 2);
        let created_day = days.iter().find(|l| l.date == next).unwrap();
        assert_eq!(created_day.updated_at, later);
        assert!(!created_day.bleeding);
        drop(s);

        let reopened = Store::open(&dir).unwrap();
        assert_eq!(reopened.all_days().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn setup_lock_keeps_days_and_ensure_day_preserves_existing() {
        let dir = unique_dir("setup-cache");
        let mut s = Store::open(&dir).unwrap();
        let base = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        for i in 0..5 {
            s.upsert(noted_on(base + chrono::Duration::days(i), &format!("day {i}")))
                .unwrap();
        }
        let existing = s.all_days().unwrap();
        assert_eq!(existing.len(), 5);

        s.setup_lock(b"correct horse").unwrap();
        let after = s.all_days().unwrap();
        assert_eq!(after, existing, "setup_lock lost the view cache");
        assert_eq!(after.len(), 5);

        let today = base + chrono::Duration::days(2);
        let before = after.iter().find(|l| l.date == today).unwrap().clone();
        let later = today.and_hms_opt(12, 0, 0).unwrap();
        s.ensure_day(today, later).unwrap();
        let after_ensure = s.all_days().unwrap();
        assert_eq!(after_ensure.len(), 5);
        assert_eq!(
            after_ensure.iter().find(|l| l.date == today).unwrap(),
            &before,
            "ensure_day overwrote an existing day after setup_lock"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_day_checks_document_even_with_empty_cache() {
        let dir = unique_dir("ensure-doc");
        let mut s = Store::open(&dir).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let created = date.and_hms_opt(8, 0, 0).unwrap();
        let mut existing = DayLog::new(date, created);
        existing.bleeding = true;
        existing.flow = Flow::Heavy;
        existing.notes = "document truth".into();
        s.upsert(existing.clone()).unwrap();

        // Deliberately empty the read cache: ensure_day must not trust it.
        s.cache.rebuild(&[]).unwrap();
        assert!(s.all_days().unwrap().is_empty());
        let later = created + chrono::Duration::hours(5);
        s.ensure_day(date, later).unwrap();
        let doc_days = logs_from_doc(&s.doc);
        assert_eq!(doc_days.len(), 1);
        assert_eq!(doc_days[0], existing, "document entry was overwritten");
        drop(s);

        let reopened = Store::open(&dir).unwrap();
        assert_eq!(reopened.all_days().unwrap(), vec![existing]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn assert_no_recovery_leftovers(dir: &Path, snapshot: &Path, context: &str) {
        let keymeta = dir.join(KEYMETA_FILE);
        let backup = dir.join(KEYMETA_BACKUP);
        let staging = dir.join(SNAPSHOT_STAGING);
        assert!(!backup.exists(), "{context}: old keymeta backup remains");
        assert!(!staging.exists(), "{context}: staged snapshot remains");
        for tmp in [
            atomic_tmp_path(&keymeta),
            atomic_tmp_path(&backup),
            atomic_tmp_path(&staging),
            atomic_tmp_path(snapshot),
        ] {
            assert!(!tmp.exists(), "{context}: temp file {tmp:?} remains");
        }
    }

    #[test]
    fn rotation_recovers_after_crash_at_every_step() {
        let pass = b"correct horse";
        for crash_step in 1..=5 {
            let dir = unique_dir(&format!("rotate-crash-{crash_step}"));
            let mut s = Store::open(&dir).unwrap();
            let d = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
            s.upsert(noted_on(d, "keep across rotation")).unwrap();
            s.setup_lock(pass).unwrap();
            let old_keymeta = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();

            CRASH_AFTER_STEP.with(|c| c.set(Some(crash_step)));
            s.rotate_key(pass).unwrap();
            CRASH_AFTER_STEP.with(|c| c.set(None));
            drop(s);

            let mut recovered = Store::open(&dir).unwrap();
            assert!(recovered.is_locked(), "step {crash_step}: not locked after restart");
            expire_retry(&dir);
            recovered
                .unlock(pass)
                .unwrap_or_else(|e| panic!("step {crash_step}: unlock failed: {e}"));
            let days = recovered.all_days().unwrap();
            assert_eq!(days.len(), 1, "step {crash_step}: data lost");
            assert_eq!(days[0].notes, "keep across rotation");
            assert!(days[0].bleeding);
            assert_eq!(days[0].flow, Flow::Moderate);

            let raw = std::fs::read(dir.join("svea.loro")).unwrap();
            assert!(SnapshotCipher::is_encrypted(&raw), "step {crash_step}");
            assert_no_recovery_leftovers(&dir, &dir.join("svea.loro"), &format!("step {crash_step}"));
            if crash_step >= 3 {
                let new_keymeta = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();
                assert_ne!(old_keymeta, new_keymeta, "step {crash_step}: key not rotated");
                // Old key material must not remain in any file in the data dir.
                for entry in std::fs::read_dir(&dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_file() {
                        let bytes = std::fs::read(&path).unwrap();
                        assert_ne!(
                            bytes, old_keymeta,
                            "step {crash_step}: old key material still in {path:?}"
                        );
                    }
                }
            }
            drop(recovered);

            // The recovered store opens cleanly on the next start too.
            let mut again = Store::open(&dir).unwrap();
            assert!(again.is_locked());
            again.unlock(pass).unwrap();
            assert_eq!(again.all_days().unwrap().len(), 1);

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn setup_lock_recovers_after_crash_at_every_step() {
        let pass = b"correct horse";
        for crash_step in 1..=4 {
            let dir = unique_dir(&format!("setup-crash-{crash_step}"));
            let mut s = Store::open(&dir).unwrap();
            let d = NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
            s.upsert(noted_on(d, "keep across setup")).unwrap();
            assert!(dir.join("svea_cache.db").exists());

            CRASH_AFTER_STEP.with(|c| c.set(Some(crash_step)));
            s.setup_lock(pass).unwrap();
            CRASH_AFTER_STEP.with(|c| c.set(None));
            drop(s);

            let mut recovered = Store::open(&dir).unwrap();
            if crash_step == 1 {
                // Crash after writing & verifying `svea.loro.new` but BEFORE
                // `keymeta.json` was saved: no lock exists yet, original
                // entries are intact and readable immediately.
                assert!(!recovered.has_lock(), "step 1: keymeta must not exist yet");
                assert!(!recovered.is_locked(), "step 1: store must not be locked");
                let days = recovered.all_days().unwrap();
                assert_eq!(days.len(), 1, "step 1: data lost");
                assert_eq!(days[0].notes, "keep across setup");
                let _ = std::fs::remove_dir_all(&dir);
                continue;
            }
            assert!(recovered.has_lock(), "step {crash_step}: keymeta missing");
            assert!(recovered.is_locked(), "step {crash_step}: not locked");
            assert!(matches!(recovered.all_days(), Err(StoreError::Locked)));
            recovered
                .unlock(pass)
                .unwrap_or_else(|e| panic!("step {crash_step}: unlock failed: {e}"));
            let days = recovered.all_days().unwrap();
            assert_eq!(days.len(), 1, "step {crash_step}: data lost");
            assert_eq!(days[0].notes, "keep across setup");
            let raw = std::fs::read(dir.join("svea.loro")).unwrap();
            assert!(
                SnapshotCipher::is_encrypted(&raw),
                "step {crash_step}: snapshot left plaintext"
            );
            assert!(!dir.join("svea_cache.db").exists(), "step {crash_step}: plaintext cache remains");
            assert_no_recovery_leftovers(&dir, &dir.join("svea.loro"), &format!("setup step {crash_step}"));
            drop(recovered);

            let mut again = Store::open(&dir).unwrap();
            assert!(again.is_locked());
            again.unlock(pass).unwrap();
            assert_eq!(again.all_days().unwrap().len(), 1);

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn overwritten_keymeta_recovers_from_backup() {
        let dir = unique_dir("keymeta-backup-recover");
        let pass = b"correct horse";
        let mut s = Store::open(&dir).unwrap();
        s.upsert(noted_on(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap(), "keep"))
            .unwrap();
        s.setup_lock(pass).unwrap();
        let old_meta = KeyMeta::load(&dir).unwrap().unwrap();
        // Crash right after overwriting keymeta.json with a fresh key, before
        // the snapshot was re-encrypted (the old broken rotation order).
        let (new_meta, _) = rotate_mek_pin(&old_meta, pass).unwrap();
        new_meta.save(&dir).unwrap();
        assert!(dir.join(KEYMETA_BACKUP).exists());
        drop(s);

        let mut recovered = Store::open(&dir).unwrap();
        assert!(recovered.is_locked());
        recovered.unlock(pass).unwrap();
        let days = recovered.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "keep");
        assert!(!dir.join(KEYMETA_BACKUP).exists());
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap(), old_meta);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_rotation_leaves_store_consistent_with_disk() {
        let dir = unique_dir("rotate-fail");
        let mut s = Store::open(&dir).unwrap();
        s.upsert(noted_on(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap(), "before"))
            .unwrap();
        s.setup_lock(b"correct horse").unwrap();
        let before_meta = KeyMeta::load(&dir).unwrap().unwrap();
        let before_snapshot = std::fs::read(dir.join("svea.loro")).unwrap();

        let err = s.rotate_key(b"wrong horse").unwrap_err();
        assert!(matches!(err, StoreError::Security(SecurityError::WrongPin)));
        // The failed attempt records only retry state; the key wrap and
        // snapshot stay untouched.
        let after_meta = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(after_meta.salt, before_meta.salt);
        assert_eq!(after_meta.pin, before_meta.pin);
        assert_eq!(after_meta.argon2, before_meta.argon2);
        assert_eq!(after_meta.fail_count, 1);
        assert!(after_meta.next_allowed_at > 0);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), before_snapshot);
        assert_no_recovery_leftovers(&dir, &dir.join("svea.loro"), "failed rotation");

        // Running store still saves under the old key and reopens with it.
        s.upsert(noted_on(NaiveDate::from_ymd_opt(2026, 2, 2).unwrap(), "after"))
            .unwrap();
        drop(s);
        expire_retry(&dir);
        let mut reopened = Store::open(&dir).unwrap();
        reopened.unlock(b"correct horse").unwrap();
        assert_eq!(reopened.all_days().unwrap().len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_double_failure_adopts_new_key_and_preserves_later_edits() {
        let dir = unique_dir("rotate-double-fail");
        let pass = b"correct horse";
        let mut s = Store::open(&dir).unwrap();
        let d1 = NaiveDate::from_ymd_opt(2026, 5, 1).unwrap();
        s.upsert(noted_on(d1, "before rotation")).unwrap();
        s.setup_lock(pass).unwrap();
        let old_keymeta = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();

        // Force both failures: the snapshot rename and the keymeta restore.
        FILE_OP_FAILURES.with(|c| {
            c.set((1 << FAIL_OP_RENAME_SNAPSHOT) | (1 << FAIL_OP_RESTORE_KEYMETA))
        });
        let err = s.rotate_key(pass).unwrap_err();
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        FILE_OP_FAILURES.with(|c| c.set(0));
        // Both injected failures were consumed; the new key is now live on
        // disk and adopted in memory.
        assert_eq!(FILE_OP_FAILURES.with(|c| c.get()), 0);
        let new_keymeta = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();
        assert_ne!(old_keymeta, new_keymeta, "new keymeta should be live");

        // Later save must be encrypted with the adopted key, not the old one.
        let d2 = NaiveDate::from_ymd_opt(2026, 5, 2).unwrap();
        s.upsert(noted_on(d2, "after failed rotation")).unwrap();
        drop(s);

        let mut reopened = Store::open(&dir).unwrap();
        assert!(reopened.is_locked());
        reopened.unlock(pass).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2, "a day was lost after the failed rotation");
        assert!(days
            .iter()
            .any(|l| l.date == d1 && l.notes == "before rotation"));
        assert!(days
            .iter()
            .any(|l| l.date == d2 && l.notes == "after failed rotation"));
        assert_no_recovery_leftovers(&dir, &dir.join("svea.loro"), "double failure");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_in_dirs_skips_unusable_empty_and_opens_fresh_start() {
        let base = unique_dir("open-dirs-empty");
        let unusable = base.join("not-a-dir");
        std::fs::write(&unusable, b"not a directory").unwrap();
        let fresh = base.join("svea_data");
        assert!(!fresh.exists());

        // An empty candidate that cannot be used is skipped; the next empty
        // folder opens as a normal first start, including Android's
        // app-private `files/svea_data` shape (a missing folder that is
        // created on demand).
        let store = Store::open_in_dirs(&[unusable.clone(), fresh.clone()])
            .expect("first start should open the usable empty folder");
        assert!(store.all_days().unwrap().is_empty());
        assert!(fresh.exists());
        assert!(store.data_dir().ends_with("svea_data"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn open_in_dirs_stops_at_damaged_data_folder() {
        let base = unique_dir("open-dirs-damaged");
        let damaged = base.join("svea_data");
        let fallback = base.join("fallback");
        std::fs::create_dir_all(&damaged).unwrap();
        let corrupt = b"this is not an entries document at all";
        std::fs::write(damaged.join("svea.loro"), corrupt).unwrap();
        assert!(
            Store::open(&damaged).is_err(),
            "test needs bytes the document rejects"
        );

        let failure = match Store::open_in_dirs(&[damaged.clone(), fallback.clone()]) {
            Ok(_) => panic!("damaged data must not fall through to an empty store"),
            Err(failure) => failure,
        };
        assert_eq!(failure.dir, damaged);
        assert!(!failure.message.is_empty());
        // Nothing changed in the data folder and the later candidate was not
        // opened or created.
        assert_eq!(std::fs::read(damaged.join("svea.loro")).unwrap(), corrupt);
        assert!(!damaged.join("svea_cache.db").exists());
        assert!(!fallback.exists(), "fallback folder was touched");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn encrypted_snapshot_without_keymeta_reports_failure() {
        let dir = unique_dir("encrypted-no-keymeta");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store
            .upsert(noted_on(
                NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
                "still here",
            ))
            .unwrap();
        store.setup_lock(pass).unwrap();
        drop(store);
        let encrypted = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&encrypted));
        std::fs::remove_file(dir.join(KEYMETA_FILE)).unwrap();
        let _ = std::fs::remove_file(dir.join(KEYMETA_COPY));
        let _ = std::fs::remove_file(dir.join(KEYMETA_BACKUP));

        assert!(
            Store::open(&dir).is_err(),
            "encrypted data without key metadata must not open empty"
        );
        let fallback_parent = unique_dir("encrypted-no-keymeta-fallback");
        let fallback = fallback_parent.join("fallback");
        let failure = match Store::open_in_dirs(&[dir.clone(), fallback.clone()]) {
            Ok(_) => panic!("missing key metadata fell through"),
            Err(failure) => failure,
        };
        assert_eq!(failure.dir, dir);
        assert_eq!(
            std::fs::read(dir.join("svea.loro")).unwrap(),
            encrypted,
            "failed open must not change the data file"
        );
        assert!(!fallback.exists());

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&fallback_parent);
    }

    #[test]
    fn recovery_copy_and_start_fresh_keep_old_files() {
        let dir = unique_dir("recovery-copy");
        let dest_root = unique_dir("recovery-dest");
        let snap = b"damaged-snapshot-bytes";
        let meta = b"damaged-keymeta-bytes";
        std::fs::write(dir.join("svea.loro"), snap).unwrap();
        std::fs::write(dir.join(KEYMETA_FILE), meta).unwrap();

        let copy = save_recovery_copy(&dir, &dest_root, 123).unwrap();
        assert_eq!(std::fs::read(copy.join("svea.loro")).unwrap(), snap);
        assert_eq!(std::fs::read(copy.join(KEYMETA_FILE)).unwrap(), meta);
        // Originals untouched and a repeat copy never overwrites the first.
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), snap);
        let copy2 = save_recovery_copy(&dir, &dest_root, 123).unwrap();
        assert_ne!(copy, copy2);
        assert!(copy.exists() && copy2.exists());

        // Start fresh renames the old files aside, never deletes them, and
        // leaves a folder that opens as a clean empty store.
        let renamed = start_fresh_keep_old(&dir, 456).unwrap();
        assert_eq!(renamed.len(), 2);
        assert!(!dir.join("svea.loro").exists());
        assert!(!dir.join(KEYMETA_FILE).exists());
        assert!(!has_suvea_data(&dir));
        assert_eq!(
            std::fs::read(dir.join("svea.loro.old-456")).unwrap(),
            snap
        );
        assert_eq!(
            std::fs::read(dir.join("keymeta.json.old-456")).unwrap(),
            meta
        );

        let fresh = Store::open(&dir).unwrap();
        assert!(fresh.all_days().unwrap().is_empty());
        assert_eq!(
            std::fs::read(dir.join("svea.loro.old-456")).unwrap(),
            snap,
            "opening fresh must leave the old file beside the new store"
        );

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dest_root);
    }

    #[test]
    fn apply_batch_writes_once_and_failure_keeps_previous_file() {
        let dir = unique_dir("batch");
        let mut store = Store::open(&dir).unwrap();
        let d0 = NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
        let d1 = NaiveDate::from_ymd_opt(2026, 4, 2).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 4, 3).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2026, 4, 4).unwrap();
        store.upsert(noted_on(d0, "seed")).unwrap();
        let before = std::fs::read(dir.join("svea.loro")).unwrap();

        SAVE_WRITES.with(|c| c.set(0));
        store
            .apply_batch(&[noted_on(d1, "one"), noted_on(d2, "two")], &[d0])
            .unwrap();
        assert_eq!(
            SAVE_WRITES.with(|c| c.get()),
            1,
            "batch must write the snapshot once"
        );
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].date, d1);
        assert_eq!(days[1].date, d2);
        let after = std::fs::read(dir.join("svea.loro")).unwrap();
        assert_ne!(before, after);

        // A failed batch write errors visibly and leaves the previous file
        // intact; reopening still sees the last successful batch only.
        FILE_OP_FAILURES.with(|c| c.set(1 << FAIL_OP_SAVE));
        let err = store
            .apply_batch(&[noted_on(d3, "lost")], &[])
            .unwrap_err();
        FILE_OP_FAILURES.with(|c| c.set(0));
        assert!(matches!(err, StoreError::IO(_)));
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), after);
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().all(|l| l.date != d3));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn demo_mode_stays_in_memory_and_restores_real_entries() {
        let dir = unique_dir("demo");
        let mut store = Store::open(&dir).unwrap();
        let real_date = NaiveDate::from_ymd_opt(2026, 5, 1).unwrap();
        let demo_a = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let demo_b = NaiveDate::from_ymd_opt(2026, 6, 2).unwrap();
        let demo_c = NaiveDate::from_ymd_opt(2026, 6, 3).unwrap();
        store.upsert(noted_on(real_date, "real entry")).unwrap();
        let own_aim = Aim::default().switched(Purpose::Conceive, real_date, None);
        store.set_aim(own_aim).unwrap();
        let snapshot_before = std::fs::read(dir.join("svea.loro")).unwrap();
        let sample = vec![noted_on(demo_a, "sample one"), noted_on(demo_b, "sample two")];
        let demo_aim = Aim::default().switched(Purpose::Pregnant, demo_a, Some(demo_a));

        SAVE_WRITES.with(|c| c.set(0));
        store.enter_demo(&sample, demo_aim).unwrap();
        assert!(store.is_demo());
        assert_eq!(store.aim(), demo_aim);
        // From one demo straight to another.
        store.enter_demo(&sample, Aim::default()).unwrap();
        assert_eq!(store.aim(), Aim::default());
        let demo_days = store.all_days().unwrap();
        assert_eq!(demo_days.len(), 2);
        assert!(demo_days.iter().all(|l| l.date != real_date));

        // Demo edits work in memory but never write the snapshot/cache.
        store.upsert(noted_on(demo_c, "sample edit")).unwrap();
        store
            .apply_batch(&[noted_on(demo_b, "changed")], &[demo_a])
            .unwrap();
        assert_eq!(SAVE_WRITES.with(|c| c.get()), 0);
        assert_eq!(
            std::fs::read(dir.join("svea.loro")).unwrap(),
            snapshot_before
        );
        let cache_bytes = std::fs::read(dir.join("svea_cache.db")).unwrap();
        assert!(
            !cache_bytes.windows(b"sample one".len()).any(|w| w == b"sample one"),
            "demo entry leaked into the disk cache"
        );
        assert!(matches!(
            store.export_snapshot(),
            Err(StoreError::DemoMode)
        ));
        assert!(matches!(
            store.import_snapshot(b"peer bytes"),
            Err(StoreError::DemoMode)
        ));
        assert!(matches!(
            store.setup_lock(b"correct horse"),
            Err(StoreError::DemoMode)
        ));
        assert!(matches!(
            store.change_passphrase(b"old horse", b"new horse"),
            Err(StoreError::DemoMode)
        ));
        assert!(matches!(
            store.rotate_key(b"correct horse"),
            Err(StoreError::DemoMode)
        ));

        // Exit restores the real entry unchanged with no demo residue.
        store.exit_demo().unwrap();
        assert!(!store.is_demo());
        assert_eq!(store.aim(), own_aim);
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, real_date);
        assert_eq!(days[0].notes, "real entry");
        assert_eq!(
            std::fs::read(dir.join("svea.loro")).unwrap(),
            snapshot_before
        );
        assert_eq!(SAVE_WRITES.with(|c| c.get()), 0);

        // Locking during demo leaves demo and drops the key; unlocking gives
        // the real entry back, never a demo day.
        store.setup_lock(b"correct horse").unwrap();
        store.enter_demo(&sample, Aim::default()).unwrap();
        store.lock().unwrap();
        assert!(store.is_locked());
        assert!(!store.is_demo());
        store.unlock(b"correct horse").unwrap();
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, real_date);
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        assert!(matches!(reopened.all_days(), Err(StoreError::Locked)));
        let mut reopened = reopened;
        reopened.unlock(b"correct horse").unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "real entry");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_state_persists_across_restart_and_clears_after_success() {
        let dir = unique_dir("retry-state");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store
            .upsert(noted_on(
                NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
                "keep",
            ))
            .unwrap();
        store.setup_lock(pass).unwrap();
        drop(store);

        let mut locked = Store::open(&dir).unwrap();
        assert!(locked.is_locked());
        let before = unix_now_secs();
        let err = locked.unlock(b"wrong horse").unwrap_err();
        let after = unix_now_secs();
        assert!(matches!(
            err,
            StoreError::Security(SecurityError::WrongPin)
        ));
        let meta = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta.fail_count, 1);
        // Delay for the first failure is one second (allow clock tick range).
        assert!(meta.next_allowed_at >= before + 1);
        assert!(meta.next_allowed_at <= after + 1);

        // Put the deadline in the near future so the immediate retry is
        // deterministically refused, and verify that state survives restart.
        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.next_allowed_at = unix_now_secs() + 100;
        meta.save_state(&dir).unwrap();
        let wait = match locked.unlock(pass) {
            Err(StoreError::Security(SecurityError::RetryAfter(wait))) => wait,
            other => panic!("expected RetryAfter, got {other:?}"),
        };
        assert!(wait > 0 && wait <= 100);
        drop(locked);

        let mut reopened = Store::open(&dir).unwrap();
        assert!(matches!(
            reopened.unlock(pass),
            Err(StoreError::Security(SecurityError::RetryAfter(_)))
        ));

        // Once the delay expires, the right passphrase unlocks and resets both
        // failure count and deadline.
        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.next_allowed_at = unix_now_secs().saturating_sub(1);
        meta.save_state(&dir).unwrap();
        reopened.unlock(pass).unwrap();
        let meta = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta.fail_count, 0);
        assert_eq!(meta.next_allowed_at, 0);
        assert_eq!(reopened.all_days().unwrap().len(), 1);

        // A clock set far back leaves a stored deadline far beyond the
        // maximum delay: it is treated as expired rather than locking the
        // user out permanently.
        reopened.lock().unwrap();
        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.fail_count = 5;
        meta.next_allowed_at =
            unix_now_secs() + menstrual_core::security::MAX_RETRY_DELAY_SECS + 1_000_000;
        meta.save_state(&dir).unwrap();
        reopened.unlock(pass).unwrap();
        let meta = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta.fail_count, 0);
        assert_eq!(meta.next_allowed_at, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_attempts_accumulate_delay_and_cap() {
        let dir = unique_dir("retry-grow");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(pass).unwrap();
        drop(store);
        let mut locked = Store::open(&dir).unwrap();

        for expected_count in 1..=3u32 {
            // Expire the previous deadline directly so the test does not wait.
            if let Some(mut meta) = KeyMeta::load(&dir).unwrap() {
                meta.next_allowed_at = 0;
                meta.save_state(&dir).unwrap();
            }
            let before = unix_now_secs();
            assert!(matches!(
                locked.unlock(b"wrong horse"),
                Err(StoreError::Security(SecurityError::WrongPin))
            ));
            let after = unix_now_secs();
            let meta = KeyMeta::load(&dir).unwrap().unwrap();
            assert_eq!(meta.fail_count, expected_count);
            let delay = menstrual_core::security::retry_delay_secs(expected_count);
            assert!(meta.next_allowed_at >= before + delay);
            assert!(meta.next_allowed_at <= after + delay);
            assert!(
                meta.retry_remaining(after) <= delay,
                "delay grew beyond the expected step"
            );
        }

        // Clear once and confirm the next failure starts at one second again.
        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.next_allowed_at = 0;
        meta.save_state(&dir).unwrap();
        locked.unlock(pass).unwrap();
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 0);
        locked.lock().unwrap();
        assert!(matches!(
            locked.unlock(b"wrong horse"),
            Err(StoreError::Security(SecurityError::WrongPin))
        ));
        let meta = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta.fail_count, 1);
        assert!(meta.retry_remaining(unix_now_secs()) <= 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn change_passphrase_and_rotate_check_length_and_backoff() {
        let dir = unique_dir("change-rotate-rules");
        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(b"correct horse").unwrap();

        // 5 characters (and 3 multibyte characters = 6 bytes) are rejected
        // without counting as a failed old-passphrase attempt.
        assert!(matches!(
            store.change_passphrase(b"correct horse", b"12345"),
            Err(StoreError::Security(SecurityError::PassphraseTooShort))
        ));
        assert!(matches!(
            store.change_passphrase(b"correct horse", "äöü".as_bytes()),
            Err(StoreError::Security(SecurityError::PassphraseTooShort))
        ));
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 0);

        // Six characters, including six multibyte characters, is accepted.
        store
            .change_passphrase(b"correct horse", "äöüßéè".as_bytes())
            .unwrap();
        store
            .change_passphrase("äöüßéè".as_bytes(), b"correct horse")
            .unwrap();
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 0);

        // A wrong old passphrase on change counts and a successful change
        // resets.
        assert!(matches!(
            store.change_passphrase(b"wrong horse", b"new horse"),
            Err(StoreError::Security(SecurityError::WrongPin))
        ));
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 1);

        // While a delay is active both change and renew-key refuse before
        // even checking the passphrase.
        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.next_allowed_at = unix_now_secs() + 60;
        meta.save_state(&dir).unwrap();
        assert!(matches!(
            store.change_passphrase(b"correct horse", b"new horse"),
            Err(StoreError::Security(SecurityError::RetryAfter(_)))
        ));
        assert!(matches!(
            store.rotate_key(b"correct horse"),
            Err(StoreError::Security(SecurityError::RetryAfter(_)))
        ));

        // Expire the delay; a wrong renew-key passphrase counts, success
        // resets the persisted state, and the data stays readable.
        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.next_allowed_at = 0;
        meta.save_state(&dir).unwrap();
        assert!(matches!(
            store.rotate_key(b"wrong horse"),
            Err(StoreError::Security(SecurityError::WrongPin))
        ));
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 2);

        let mut meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.next_allowed_at = 0;
        meta.save_state(&dir).unwrap();
        store.rotate_key(b"correct horse").unwrap();
        let meta = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta.fail_count, 0);
        assert_eq!(meta.next_allowed_at, 0);
        store.lock().unwrap();
        store.unlock(b"correct horse").unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_short_passphrase_still_unlocks_store() {
        let dir = unique_dir("old-short");
        let mut store = Store::open(&dir).unwrap();
        store
            .upsert(noted_on(
                NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
                "from before minimum",
            ))
            .unwrap();
        let plain = std::fs::read(dir.join("svea.loro")).unwrap();
        drop(store);

        // Forge metadata from before the 6-character minimum existed.
        let (old_meta, old_mek) = setup_pin(b"1234", &Argon2Config::default()).unwrap();
        assert!(validate_new_passphrase(b"1234").is_err());
        let encrypted = SnapshotCipher::encrypt(&old_mek, &plain).unwrap();
        std::fs::write(dir.join("svea.loro"), &encrypted).unwrap();
        old_meta.save(&dir).unwrap();

        let mut reopened = Store::open(&dir).unwrap();
        assert!(reopened.is_locked());
        reopened.unlock(b"1234").unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "from before minimum");
        // A new passphrase must still meet the minimum.
        assert!(matches!(
            reopened.change_passphrase(b"1234", b"5678"),
            Err(StoreError::Security(SecurityError::PassphraseTooShort))
        ));
        reopened
            .change_passphrase(b"1234", b"long enough")
            .unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn expect_save_failpoint(f: impl FnOnce() -> Result<(), StoreError>) -> StoreError {
        FILE_OP_FAILURES.with(|c| c.set(1 << FAIL_OP_SAVE));
        let err = match f() {
            Ok(()) => panic!("write was expected to fail"),
            Err(e) => e,
        };
        assert_eq!(
            FILE_OP_FAILURES.with(|c| c.get()),
            0,
            "injected write failure was not reached"
        );
        err
    }

    #[test]
    fn failed_upsert_is_not_kept_or_written_by_a_later_save() {
        let dir = unique_dir("tx-upsert");
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 10, 1);
        let d_failed = ymd(2026, 10, 2);
        let d_ok = ymd(2026, 10, 3);
        store.upsert(noted_on(d1, "base")).unwrap();
        let days_before = store.all_days().unwrap();
        let export_before = store.export_snapshot().unwrap();
        let disk_before = std::fs::read(dir.join("svea.loro")).unwrap();

        let err = expect_save_failpoint(|| store.upsert(noted_on(d_failed, "must not stick")));
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        assert_eq!(store.all_days().unwrap(), days_before);
        assert_eq!(store.export_snapshot().unwrap(), export_before);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk_before);

        // An unrelated successful save must not carry the failed edit along.
        store.upsert(noted_on(d_ok, "unrelated")).unwrap();
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().all(|l| l.date != d_failed));
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().any(|l| l.date == d1 && l.notes == "base"));
        assert!(days.iter().any(|l| l.date == d_ok && l.notes == "unrelated"));
        assert!(days.iter().all(|l| l.date != d_failed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_delete_day_is_not_kept_or_written_by_a_later_save() {
        let dir = unique_dir("tx-delete-day");
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 10, 5);
        let d2 = ymd(2026, 10, 6);
        let d_ok = ymd(2026, 10, 7);
        store.upsert(noted_on(d1, "keep me")).unwrap();
        store.upsert(noted_on(d2, "second")).unwrap();
        let days_before = store.all_days().unwrap();
        let export_before = store.export_snapshot().unwrap();
        let disk_before = std::fs::read(dir.join("svea.loro")).unwrap();

        let err = expect_save_failpoint(|| store.delete_day(d1));
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        assert_eq!(store.all_days().unwrap(), days_before);
        assert_eq!(store.export_snapshot().unwrap(), export_before);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk_before);

        store.upsert(noted_on(d_ok, "unrelated")).unwrap();
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 3, "failed delete was applied by the next save");
        assert!(days.iter().any(|l| l.date == d1 && l.notes == "keep me"));
        assert!(days.iter().any(|l| l.date == d2 && l.notes == "second"));
        assert!(days.iter().any(|l| l.date == d_ok && l.notes == "unrelated"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_delete_all_batch_is_not_kept_or_written_by_a_later_save() {
        let dir = unique_dir("tx-delete-all");
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 10, 10);
        let d2 = ymd(2026, 10, 11);
        let d_ok = ymd(2026, 10, 12);
        store.upsert(noted_on(d1, "today")).unwrap();
        store.upsert(noted_on(d2, "yesterday")).unwrap();
        let days_before = store.all_days().unwrap();
        let export_before = store.export_snapshot().unwrap();
        let disk_before = std::fs::read(dir.join("svea.loro")).unwrap();

        // Reproduce the reported app failure: the atomic temp path is a folder.
        let blocker = dir.join("svea.tmp");
        std::fs::create_dir(&blocker).unwrap();
        let err = store.apply_batch(&[], &[d1, d2]).unwrap_err();
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        assert_eq!(store.all_days().unwrap(), days_before);
        assert_eq!(store.export_snapshot().unwrap(), export_before);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk_before);

        std::fs::remove_dir(&blocker).unwrap();
        store.upsert(noted_on(d_ok, "10 Nov")).unwrap();
        assert_eq!(store.all_days().unwrap().len(), 3);
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(
            days.len(),
            3,
            "failed delete-all was silently applied on the next save"
        );
        assert!(days.iter().any(|l| l.date == d1 && l.notes == "today"));
        assert!(days.iter().any(|l| l.date == d2 && l.notes == "yesterday"));
        assert!(days.iter().any(|l| l.date == d_ok && l.notes == "10 Nov"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_locked_delete_all_batch_is_not_kept_or_written_by_a_later_save() {
        let dir = unique_dir("tx-locked-delete-all");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 11, 1);
        let d2 = ymd(2026, 11, 2);
        let d_ok = ymd(2026, 11, 3);
        store.upsert(noted_on(d1, "one")).unwrap();
        store.upsert(noted_on(d2, "two")).unwrap();
        store.setup_lock(pass).unwrap();
        let days_before = store.all_days().unwrap();
        let export_before = store.export_snapshot().unwrap();
        let disk_before = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&disk_before));

        let err = expect_save_failpoint(|| store.apply_batch(&[], &[d1, d2]));
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        assert_eq!(store.all_days().unwrap(), days_before);
        assert_eq!(store.export_snapshot().unwrap(), export_before);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk_before);

        store.upsert(noted_on(d_ok, "after fail")).unwrap();
        let disk_after = std::fs::read(dir.join("svea.loro")).unwrap();
        assert_ne!(disk_after, disk_before);
        assert!(SnapshotCipher::is_encrypted(&disk_after));
        drop(store);

        let mut reopened = Store::open(&dir).unwrap();
        assert!(reopened.is_locked());
        reopened.unlock(pass).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(
            days.len(),
            3,
            "failed locked delete-all was silently applied on the next save"
        );
        assert!(days.iter().any(|l| l.date == d1 && l.notes == "one"));
        assert!(days.iter().any(|l| l.date == d2 && l.notes == "two"));
        assert!(days.iter().any(|l| l.date == d_ok && l.notes == "after fail"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_import_snapshot_is_not_kept_or_written_by_a_later_save() {
        let src_dir = unique_dir("tx-import-src");
        let mut src = Store::open(&src_dir).unwrap();
        let incoming_day = ymd(2026, 12, 1);
        src.upsert(noted_on(incoming_day, "incoming")).unwrap();
        let incoming = src.export_snapshot().unwrap();
        drop(src);

        let dir = unique_dir("tx-import");
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 12, 2);
        let d_ok = ymd(2026, 12, 3);
        store.upsert(noted_on(d1, "base")).unwrap();
        let days_before = store.all_days().unwrap();
        let export_before = store.export_snapshot().unwrap();
        let disk_before = std::fs::read(dir.join("svea.loro")).unwrap();

        let err = expect_save_failpoint(|| store.import_snapshot(&incoming));
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        assert_eq!(store.all_days().unwrap(), days_before);
        assert_eq!(store.export_snapshot().unwrap(), export_before);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk_before);

        store.upsert(noted_on(d_ok, "unrelated")).unwrap();
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().all(|l| l.date != incoming_day));
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2, "failed import leaked into the next save");
        assert!(days.iter().any(|l| l.date == d1 && l.notes == "base"));
        assert!(days.iter().any(|l| l.date == d_ok && l.notes == "unrelated"));
        assert!(days.iter().all(|l| l.date != incoming_day));
        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_ensure_day_is_not_kept_or_written_by_a_later_save() {
        let dir = unique_dir("tx-ensure-day");
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 12, 5);
        let d_failed = ymd(2026, 12, 6);
        let d_ok = ymd(2026, 12, 7);
        store.upsert(noted_on(d1, "base")).unwrap();
        let days_before = store.all_days().unwrap();
        let export_before = store.export_snapshot().unwrap();

        let err = expect_save_failpoint(|| store.ensure_day(d_failed, now()));
        assert!(matches!(err, StoreError::IO(_)), "unexpected error: {err:?}");
        assert_eq!(store.all_days().unwrap(), days_before);
        assert_eq!(store.export_snapshot().unwrap(), export_before);

        store.upsert(noted_on(d_ok, "unrelated")).unwrap();
        drop(store);
        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().any(|l| l.date == d1));
        assert!(days.iter().any(|l| l.date == d_ok));
        assert!(days.iter().all(|l| l.date != d_failed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_update_failure_after_snapshot_write_still_saves_and_rebuilds_cache() {
        let dir = unique_dir("tx-cache-fail");
        let mut store = Store::open(&dir).unwrap();
        let d1 = ymd(2026, 11, 10);
        let d2 = ymd(2026, 11, 11);
        store.upsert(noted_on(d1, "first")).unwrap();

        FILE_OP_FAILURES.with(|c| c.set(1 << FAIL_OP_CACHE));
        store
            .upsert(noted_on(d2, "saved despite cache error"))
            .expect("a cache error after the snapshot write must not fail the save");
        assert_eq!(
            FILE_OP_FAILURES.with(|c| c.get()),
            0,
            "injected cache failure was not reached"
        );
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days
            .iter()
            .any(|l| l.date == d2 && l.notes == "saved despite cache error"));
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days
            .iter()
            .any(|l| l.date == d2 && l.notes == "saved despite cache error"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn garbage_cache_file_is_discarded_and_rebuilt_without_recovery() {
        let dir = unique_dir("cache-garbage");
        let fallback_parent = unique_dir("cache-garbage-fallback");
        let fallback_data = fallback_parent.join("svea_data");
        {
            let mut store = Store::open(&dir).unwrap();
            store.upsert(noted_on(ymd(2026, 10, 20), "kept one")).unwrap();
            store.upsert(noted_on(ymd(2026, 10, 21), "kept two")).unwrap();
        }
        let snapshot_before = std::fs::read(dir.join("svea.loro")).unwrap();
        std::fs::write(
            dir.join("svea_cache.db"),
            b"this is not a sqlite database at all, just garbage bytes",
        )
        .unwrap();
        for side in ["svea_cache.db-journal", "svea_cache.db-wal", "svea_cache.db-shm"] {
            std::fs::write(dir.join(side), b"junk").unwrap();
        }

        let mut store = Store::open_in_dirs(&[dir.clone(), fallback_data.clone()])
            .expect("a damaged cache file must not block opening healthy entries");
        assert_eq!(store.data_dir(), dir.as_path());
        assert!(!fallback_data.exists(), "unrelated fallback folder was touched");
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().any(|l| l.notes == "kept one"));
        assert!(days.iter().any(|l| l.notes == "kept two"));
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), snapshot_before);
        for side in ["svea_cache.db-journal", "svea_cache.db-wal", "svea_cache.db-shm"] {
            let p = dir.join(side);
            if p.exists() {
                assert_ne!(
                    std::fs::read(&p).unwrap(),
                    b"junk",
                    "{side} was not discarded with the cache file"
                );
            }
        }

        store.upsert(noted_on(ymd(2026, 10, 22), "after recovery")).unwrap();
        assert_eq!(store.all_days().unwrap().len(), 3);
        drop(store);
        let reopened = Store::open(&dir).unwrap();
        assert_eq!(reopened.all_days().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&fallback_parent);
    }

    #[test]
    fn cache_path_folder_falls_back_to_memory_and_saves_still_work() {
        let dir = unique_dir("cache-folder");
        let fallback_parent = unique_dir("cache-folder-fallback");
        let fallback_data = fallback_parent.join("svea_data");
        {
            let mut store = Store::open(&dir).unwrap();
            store.upsert(noted_on(ymd(2026, 10, 25), "kept")).unwrap();
        }
        let snapshot_before = std::fs::read(dir.join("svea.loro")).unwrap();
        std::fs::remove_file(dir.join("svea_cache.db")).unwrap();
        std::fs::create_dir(dir.join("svea_cache.db")).unwrap();

        let mut store = Store::open_in_dirs(&[dir.clone(), fallback_data.clone()])
            .expect("an unusable cache path must fall back to memory, not recovery");
        assert_eq!(store.data_dir(), dir.as_path());
        assert!(!fallback_data.exists());
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "kept");
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), snapshot_before);
        assert!(
            dir.join("svea_cache.db").is_dir(),
            "a folder at the cache path must be left alone"
        );

        store.upsert(noted_on(ymd(2026, 10, 26), "still saves")).unwrap();
        let days = store.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().any(|l| l.notes == "still saves"));
        assert_ne!(std::fs::read(dir.join("svea.loro")).unwrap(), snapshot_before);
        drop(store);

        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(dir.join("svea_cache.db").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&fallback_parent);
    }

    #[test]
    fn damaged_encrypted_entries_need_recovery_only_after_correct_passphrase() {
        let dir = unique_dir("encrypted-damaged");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store.upsert(noted_on(ymd(2026, 9, 1), "private")).unwrap();
        store.setup_lock(pass).unwrap();
        drop(store);

        let mut raw = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&raw));
        let last = raw.len() - 1;
        raw[last] ^= 0xff;
        std::fs::write(dir.join("svea.loro"), &raw).unwrap();

        let mut locked = Store::open(&dir).unwrap();
        assert!(locked.has_lock());
        assert!(locked.is_locked());

        // Wrong passphrase: only the wrong-passphrase message, never recovery.
        let err = locked.unlock(b"wrong horse").unwrap_err();
        assert!(
            matches!(err, StoreError::Security(SecurityError::WrongPin)),
            "unexpected error: {err:?}"
        );
        assert!(!crate::lock::is_entries_recovery_error(&err));
        assert_eq!(
            crate::lock::lock_error_text("en", &err),
            "Wrong passphrase. Try again."
        );
        assert!(locked.is_locked());
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), raw);
        expire_retry(&dir);

        let keymeta_before = KeyMeta::load(&dir).unwrap().unwrap();
        let err = locked.unlock(pass).unwrap_err();
        assert!(
            matches!(err, StoreError::EntriesUnreadable),
            "unexpected error: {err:?}"
        );
        assert!(crate::lock::is_entries_recovery_error(&err));
        let failure = OpenFailure::from_store_error(dir.clone(), &err);
        assert!(!failure.missing_entries);
        assert!(locked.is_locked());
        assert!(matches!(locked.all_days(), Err(StoreError::Locked)));
        // Entries file was untouched and key wrap did not change.
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), raw);
        let keymeta_after = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(keymeta_after.salt, keymeta_before.salt);
        assert_eq!(keymeta_after.argon2, keymeta_before.argon2);
        assert_eq!(keymeta_after.pin, keymeta_before.pin);
        assert_eq!(keymeta_after.fail_count, 0);
        let keymeta_bytes_after = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();
        assert!(!dir.join("svea_cache.db").exists());
        assert!(!dir.join(SNAPSHOT_STAGING).exists());
        drop(locked);

        // Start fresh keeps all old files beside the new unlocked empty store.
        let renamed = start_fresh_keep_old(&dir, 789).unwrap();
        assert_eq!(renamed.len(), 3);
        assert_eq!(std::fs::read(dir.join("svea.loro.old-789")).unwrap(), raw);
        assert_eq!(
            std::fs::read(dir.join("keymeta.json.old-789")).unwrap(),
            keymeta_bytes_after
        );
        assert_eq!(
            std::fs::read(dir.join("keymeta.json.bak.old-789")).unwrap(),
            keymeta_bytes_after
        );
        let fresh = Store::open(&dir).unwrap();
        assert!(!fresh.has_lock(), "start fresh left a lock behind");
        assert!(!fresh.is_locked());
        assert!(fresh.all_days().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_empty_encrypted_entries_report_missing_without_writing() {
        for empty in [false, true] {
            let tag = if empty { "encrypted-empty" } else { "encrypted-missing" };
            let dir = unique_dir(tag);
            let pass = b"correct horse";
            let mut store = Store::open(&dir).unwrap();
            store.upsert(noted_on(ymd(2026, 8, 1), "saved")).unwrap();
            store.setup_lock(pass).unwrap();
            drop(store);

            let snapshot = dir.join("svea.loro");
            if empty {
                std::fs::write(&snapshot, b"").unwrap();
            } else {
                std::fs::remove_file(&snapshot).unwrap();
            }
            let keymeta_before = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();
            let mut locked = Store::open(&dir).unwrap();
            assert!(locked.has_lock() && locked.is_locked());
            let err = locked.unlock(pass).unwrap_err();
            assert!(
                matches!(err, StoreError::EntriesMissing),
                "empty={empty}: unexpected error: {err:?}"
            );
            assert!(crate::lock::is_entries_recovery_error(&err));
            let failure = OpenFailure::from_store_error(dir.clone(), &err);
            assert!(failure.missing_entries);
            assert!(locked.is_locked());
            assert!(matches!(locked.all_days(), Err(StoreError::Locked)));
            // No writes: entries file stays missing/empty, keymeta unchanged.
            if empty {
                assert_eq!(std::fs::read(&snapshot).unwrap(), b"");
            } else {
                assert!(!snapshot.exists(), "unlock wrote a new entries file");
            }
            assert_eq!(std::fs::read(dir.join(KEYMETA_FILE)).unwrap(), keymeta_before);
            assert!(!dir.join("svea_cache.db").exists());
            drop(locked);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn lock_set_on_empty_store_writes_a_snapshot_and_unlocks() {
        let dir = unique_dir("empty-lock");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(pass).unwrap();
        assert!(store.has_lock());
        assert!(!store.is_locked());
        let raw = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(
            !raw.is_empty(),
            "setup_lock must write a snapshot even with no entries"
        );
        assert!(SnapshotCipher::is_encrypted(&raw));
        assert!(!dir.join("svea_cache.db").exists());
        drop(store);

        let mut reopened = Store::open(&dir).unwrap();
        assert!(reopened.is_locked());
        reopened.unlock(pass).unwrap();
        assert!(!reopened.is_locked());
        assert!(reopened.all_days().unwrap().is_empty());

        reopened.upsert(noted_on(ymd(2026, 9, 2), "first")).unwrap();
        assert_eq!(reopened.all_days().unwrap().len(), 1);
        drop(reopened);
        let mut again = Store::open(&dir).unwrap();
        assert!(again.is_locked());
        again.unlock(pass).unwrap();
        assert_eq!(again.all_days().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_copy_and_start_fresh_keep_encrypted_pair_and_backup_usable() {
        let dir = unique_dir("recovery-encrypted");
        let dest_root = unique_dir("recovery-encrypted-dest");
        let copy_check = unique_dir("recovery-encrypted-copy-open");
        let restore_dir = unique_dir("recovery-encrypted-restore");
        let pass = b"correct horse";
        let day = ymd(2026, 7, 4);
        let mut store = Store::open(&dir).unwrap();
        store
            .upsert(noted_on(day, "kept across recovery"))
            .unwrap();
        store.setup_lock(pass).unwrap();

        // Create a real keymeta backup: persisting keymeta again keeps the
        // previous keymeta.json as keymeta.json.old.
        let meta = KeyMeta::load(&dir).unwrap().unwrap();
        meta.save(&dir).unwrap();
        assert!(dir.join(KEYMETA_FILE).exists());
        assert!(dir.join(KEYMETA_BACKUP).exists());
        let snapshot_before = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&snapshot_before));
        let keymeta_before = std::fs::read(dir.join(KEYMETA_FILE)).unwrap();
        let backup_before = std::fs::read(dir.join(KEYMETA_BACKUP)).unwrap();
        drop(store);

        // Save a copy keeps the snapshot, keymeta.json and its backup together.
        let copy = save_recovery_copy(&dir, &dest_root, 123).unwrap();
        assert_eq!(
            std::fs::read(copy.join("svea.loro")).unwrap(),
            snapshot_before
        );
        assert_eq!(
            std::fs::read(copy.join(KEYMETA_FILE)).unwrap(),
            keymeta_before
        );
        assert_eq!(
            std::fs::read(copy.join(KEYMETA_BACKUP)).unwrap(),
            backup_before
        );
        // The saved copy opens with the same passphrase and entries.
        for name in ["svea.loro", KEYMETA_FILE, KEYMETA_BACKUP] {
            std::fs::copy(copy.join(name), copy_check.join(name)).unwrap();
        }
        let mut opened = Store::open(&copy_check).unwrap();
        opened.unlock(pass).unwrap();
        let days = opened.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "kept across recovery");
        drop(opened);

        // Start fresh keeps both old files (snapshot + keymeta and its backup)
        // beside the fresh, unlocked, empty store; nothing is deleted.
        let renamed = start_fresh_keep_old(&dir, 456).unwrap();
        let find_renamed = |name: &str| -> PathBuf {
            renamed
                .iter()
                .find(|(src, _)| src.file_name().and_then(|n| n.to_str()) == Some(name))
                .unwrap_or_else(|| panic!("{name} was not kept"))
                .1
                .clone()
        };
        let kept_snapshot = find_renamed("svea.loro");
        let kept_keymeta = find_renamed(KEYMETA_FILE);
        let kept_backup = find_renamed(KEYMETA_BACKUP);
        assert_eq!(std::fs::read(&kept_snapshot).unwrap(), snapshot_before);
        assert_eq!(std::fs::read(&kept_keymeta).unwrap(), keymeta_before);
        assert_eq!(std::fs::read(&kept_backup).unwrap(), backup_before);
        assert!(!dir.join("svea.loro").exists());
        assert!(!dir.join(KEYMETA_FILE).exists());
        assert!(!dir.join(KEYMETA_BACKUP).exists());

        let fresh = Store::open(&dir).unwrap();
        assert!(!fresh.has_lock(), "start fresh left a lock behind");
        assert!(!fresh.is_locked());
        assert!(fresh.all_days().unwrap().is_empty());
        drop(fresh);

        // Putting the old pair back together opens the original entries.
        std::fs::copy(&kept_snapshot, restore_dir.join("svea.loro")).unwrap();
        std::fs::copy(&kept_keymeta, restore_dir.join(KEYMETA_FILE)).unwrap();
        std::fs::copy(&kept_backup, restore_dir.join(KEYMETA_BACKUP)).unwrap();
        let mut restored = Store::open(&restore_dir).unwrap();
        assert!(restored.is_locked());
        restored.unlock(pass).unwrap();
        let days = restored.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, day);
        assert_eq!(days[0].notes, "kept across recovery");

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dest_root);
        let _ = std::fs::remove_dir_all(&copy_check);
        let _ = std::fs::remove_dir_all(&restore_dir);
    }

    /// Everything on disk and sent to other devices, decrypted.
    fn stored_text(store: &Store) -> String {
        let mut text = String::from_utf8_lossy(&store.export_snapshot().unwrap()).into_owned();
        for entry in std::fs::read_dir(store.data_dir()).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                text.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
            }
        }
        text
    }

    #[test]
    fn deleted_and_overwritten_entries_leave_no_trace_here_or_on_a_paired_device() {
        let (dir_a, dir_b) = (unique_dir("trace-a"), unique_dir("trace-b"));
        let mut a = Store::open(&dir_a).unwrap();
        let mut b = Store::open(&dir_b).unwrap();
        let d = ymd(2026, 11, 3);
        let k_pair = [9u8; 32];
        let (id_a, id_b) = (a.device_identity().unwrap().id, b.device_identity().unwrap().id);
        for (store, id) in [(&mut a, id_b), (&mut b, id_a)] {
            store
                .add_pending_pairing(PairedDeviceRecord { id, name: "Other".into(), k_pair, confirmed: false })
                .unwrap();
            store.set_pairing_confirmed(id, true).unwrap();
            store.commit_pairing(id);
        }
        // Both send first and then import, like a real exchange.
        let sync = |a: &mut Store, b: &mut Store| {
            let (from_a, from_b) = (a.export_snapshot().unwrap(), b.export_snapshot().unwrap());
            a.import_authorized_snapshot(id_b, &k_pair, &from_b).unwrap();
            b.import_authorized_snapshot(id_a, &k_pair, &from_a).unwrap();
        };

        a.upsert(noted_on(d, "OLD_WORDING")).unwrap();
        sync(&mut a, &mut b);
        a.upsert(noted_on(d, "NEW_WORDING")).unwrap();
        assert!(!stored_text(&a).contains("OLD_WORDING"));
        assert!(stored_text(&b).contains("OLD_WORDING"));
        sync(&mut a, &mut b);
        assert!(!stored_text(&b).contains("OLD_WORDING"));

        a.delete_day(d).unwrap();
        assert!(!stored_text(&a).contains("NEW_WORDING"));
        sync(&mut a, &mut b);
        sync(&mut a, &mut b);
        for store in [&a, &b] {
            assert!(store.all_days().unwrap().is_empty());
            let text = stored_text(store);
            assert!(!text.contains("NEW_WORDING"));
            assert!(!text.contains("2026-11-03"), "not even the date stays");
        }
        // Nothing left to exchange, so two idle devices stay quiet.
        let idle = b.export_snapshot().unwrap();
        assert!(!a.import_authorized_snapshot(id_b, &k_pair, &idle).unwrap());

        // Without paired devices the date goes at once.
        a.remove_pairing(id_b).unwrap();
        a.upsert(noted_on(d, "ALONE")).unwrap();
        a.delete_day(d).unwrap();
        assert!(!stored_text(&a).contains("ALONE") && !stored_text(&a).contains("2026-11-03"));

        drop((a, b));
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn repeated_saves_keep_snapshot_size_stable() {
        let dir = unique_dir("peer-size");
        let mut store = Store::open(&dir).unwrap();
        let day = ymd(2026, 12, 25);
        let log = noted_on(day, "same entry");
        let mut first_size = 0usize;
        for i in 0..60 {
            store.upsert(log.clone()).unwrap();
            if i == 0 {
                first_size = std::fs::read(dir.join("svea.loro")).unwrap().len();
            }
        }
        let last_size = std::fs::read(dir.join("svea.loro")).unwrap().len();
        assert!(
            last_size <= first_size + 120,
            "60 saves grew snapshot from {first_size} to {last_size} bytes"
        );
        drop(store);
        let reopened = Store::open(&dir).unwrap();
        let days = reopened.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "same entry");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_save_then_different_edit_merges_with_a_peer_both_ways() {
        let dir_a = unique_dir("peer-merge-a");
        let dir_b = unique_dir("peer-merge-b");
        let mut a = Store::open(&dir_a).unwrap();
        let mut b = Store::open(&dir_b).unwrap();
        let d_base = ymd(2026, 12, 20);
        let d_failed = ymd(2026, 12, 21);
        let d_after = ymd(2026, 12, 22);
        let d_peer = ymd(2026, 12, 23);

        a.upsert(noted_on(d_base, "base")).unwrap();
        let err = expect_save_failpoint(|| a.upsert(noted_on(d_failed, "discard me")));
        assert!(matches!(err, StoreError::IO(_)), "unexpected: {err:?}");
        a.upsert(noted_on(d_after, "after failed save")).unwrap();
        b.upsert(noted_on(d_peer, "from peer")).unwrap();

        let a_to_b = a.export_snapshot().unwrap();
        b.import_snapshot(&a_to_b).unwrap();
        let b_to_a = b.export_snapshot().unwrap();
        a.import_snapshot(&b_to_a).unwrap();

        for (name, store) in [("a", &a), ("b", &b)] {
            let days = store.all_days().unwrap();
            assert_eq!(days.len(), 3, "{name}: {days:?}");
            assert!(days.iter().any(|l| l.date == d_base && l.notes == "base"));
            assert!(days
                .iter()
                .any(|l| l.date == d_after && l.notes == "after failed save"));
            assert!(days.iter().any(|l| l.date == d_peer && l.notes == "from peer"));
            assert!(
                days.iter().all(|l| l.date != d_failed),
                "{name}: discarded edit leaked through sync"
            );
        }
        drop(a);
        drop(b);

        let reopened_a = Store::open(&dir_a).unwrap();
        let reopened_b = Store::open(&dir_b).unwrap();
        assert_eq!(reopened_a.all_days().unwrap().len(), 3);
        assert_eq!(reopened_b.all_days().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn device_state_is_encrypted_with_entries_and_survives_lock_rotation_restart() {
        let dir = unique_dir("device-state-lock");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store
            .upsert(noted_on(ymd(2026, 10, 10), "private entry"))
            .unwrap();
        let original = store.device_identity().unwrap();
        assert_eq!(store.set_device_name("My Phone").unwrap(), "My Phone");
        let peer_id = menstrual_sync::endpoint_id_from_secret(&[5u8; 32]);
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Peer Tablet".into(),
                k_pair: [7u8; 32],
                confirmed: false,
            })
            .unwrap();
        store.set_pairing_confirmed(peer_id, true).unwrap();
        let infos = store.paired_device_infos().unwrap();
        assert_eq!(infos.len(), 1);
        assert!(infos[0].confirmed);
        assert_eq!(infos[0].name, "Peer Tablet");

        // Plaintext container carries the device state before a lock.
        let plain = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(plain.starts_with(b"SVC1"));
        assert!(
            plain.windows(b"My Phone".len()).any(|w| w == b"My Phone"),
            "unlocked container holds the device name"
        );

        store.setup_lock(pass).unwrap();
        let encrypted = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&encrypted));
        assert!(!encrypted.windows(b"My Phone".len()).any(|w| w == b"My Phone"));
        assert!(!encrypted.windows(b"Peer Tablet".len()).any(|w| w == b"Peer Tablet"));
        let secret_hex: String = original
            .secret_key
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(!encrypted
            .windows(secret_hex.len())
            .any(|w| w == secret_hex.as_bytes()));
        drop(store);

        let mut reopened = Store::open(&dir).unwrap();
        assert!(reopened.is_locked());
        assert!(reopened.device_identity().is_err());
        reopened.unlock(pass).unwrap();
        assert_eq!(reopened.device_identity().unwrap().id, original.id);
        assert_eq!(reopened.device_name().unwrap(), "My Phone");
        let infos = reopened.paired_device_infos().unwrap();
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].id, peer_id);
        assert_eq!(infos[0].name, "Peer Tablet");
        assert!(infos[0].confirmed);
        assert!(reopened
            .all_days()
            .unwrap()
            .iter()
            .any(|d| d.notes == "private entry"));

        // A key rotation re-encrypts the same container: device key/pairs stay.
        reopened.rotate_key(pass).unwrap();
        assert_eq!(reopened.device_identity().unwrap().id, original.id);
        assert_eq!(reopened.device_name().unwrap(), "My Phone");
        assert_eq!(reopened.paired_device_infos().unwrap().len(), 1);
        drop(reopened);

        let mut again = Store::open(&dir).unwrap();
        again.unlock(pass).unwrap();
        assert_eq!(again.device_identity().unwrap().id, original.id);
        assert_eq!(again.device_name().unwrap(), "My Phone");
        assert_eq!(again.paired_device_infos().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_all_data_is_rollback_safe_and_removes_secrets_from_decrypted_file() {
        let dir = unique_dir("delete-all-locked");
        let pass = b"correct horse";
        let note = "deleted note text 9f3a";
        let mut store = Store::open(&dir).unwrap();
        let day = ymd(2026, 11, 11);
        store.upsert(noted_on(day, note)).unwrap();
        let old_id = store.device_identity().unwrap().id;
        let peer_id = menstrual_sync::endpoint_id_from_secret(&[6u8; 32]);
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Paired Device Name".into(),
                k_pair: [8u8; 32],
                confirmed: false,
            })
            .unwrap();
        store.set_pairing_confirmed(peer_id, true).unwrap();
        store.setup_lock(pass).unwrap();
        let notified = dir.join(crate::notify::NOTIFIED_FILE);
        std::fs::write(&notified, r#"{"stamp":"private"}"#).unwrap();

        let disk_before = std::fs::read(dir.join("svea.loro")).unwrap();
        let export_before = store.export_snapshot().unwrap();
        let id_before = store.device_identity().unwrap();
        let infos_before = store.paired_device_infos().unwrap();

        // A failed write leaves everything intact.
        FILE_OP_FAILURES.with(|c| c.set(1 << FAIL_OP_SAVE));
        let err = store.delete_all_data().unwrap_err();
        assert!(matches!(err, StoreError::IO(_)), "unexpected: {err:?}");
        assert_eq!(store.export_snapshot().unwrap(), export_before);
        assert_eq!(store.device_identity().unwrap(), id_before);
        assert_eq!(store.paired_device_infos().unwrap(), infos_before);
        assert_eq!(store.all_days().unwrap().len(), 1);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk_before);
        assert!(notified.exists());

        // Successful delete: new document, new device key, no pairs/cache/reminder.
        store.delete_all_data().unwrap();
        assert!(!store.has_lock(), "the passphrase is gone");
        assert!(!store.is_locked(), "store remains unlocked after delete");
        let new_id = store.device_identity().unwrap().id;
        assert_ne!(new_id, old_id, "delete-all creates a new device key/id");
        assert!(store.all_days().unwrap().is_empty());
        assert!(store.paired_devices().unwrap().is_empty());
        assert!(store.paired_device_infos().unwrap().is_empty());
        assert!(!notified.exists(), "reminder state was removed");
        let export_after = store.export_snapshot().unwrap();
        assert_ne!(export_after, export_before);
        drop(store);

        // No key is left, and the old note/device/pairing data must not be in
        // the fresh container.
        for name in [KEYMETA_FILE, KEYMETA_COPY, KEYMETA_BACKUP, SNAPSHOT_STAGING] {
            assert!(!dir.join(name).exists(), "{name} was removed");
        }
        let plain = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(plain.starts_with(b"SVC1"));
        assert_nowhere_in(&dir, note);
        assert_nowhere_in(&dir, "Paired Device Name");
        let (state, entry_bytes) = crate::device::decode_container(&plain).unwrap();
        assert!(state.paired.is_empty());
        let old_secret_hex: String = id_before
            .secret_key
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_ne!(state.secret_key, old_secret_hex);
        let doc = load_snapshot(&entry_bytes).unwrap();
        assert!(logs_from_doc(&doc).is_empty(), "the new document is empty");

        // Opens without a passphrase, empty, with the new device key; a new
        // passphrase can be set and the old one no longer opens anything.
        let mut reopened = Store::open(&dir).unwrap();
        assert!(!reopened.has_lock() && !reopened.is_locked());
        assert!(reopened.all_days().unwrap().is_empty());
        assert!(reopened.paired_devices().unwrap().is_empty());
        assert_eq!(reopened.device_identity().unwrap().id, new_id);
        reopened.setup_lock(b"another horse").unwrap();
        reopened.lock().unwrap();
        assert!(reopened.unlock(pass).is_err());
        expire_retry(&dir);
        reopened.unlock(b"another horse").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_all_data_without_lock_drops_plaintext_cache_and_reminder_state() {
        let dir = unique_dir("delete-all-unlocked");
        let note = "cache secret note 77aa";
        let mut store = Store::open(&dir).unwrap();
        store.upsert(noted_on(ymd(2026, 12, 1), note)).unwrap();
        assert!(dir.join(CACHE_FILE).exists());
        let notified = dir.join(crate::notify::NOTIFIED_FILE);
        std::fs::write(&notified, r#"{"stamp":"private"}"#).unwrap();
        store.delete_all_data().unwrap();
        assert!(store.all_days().unwrap().is_empty());
        assert!(!store.has_lock());
        assert!(!notified.exists());
        assert!(!dir.join("svea_peers.json").exists());
        if let Ok(bytes) = std::fs::read(dir.join(CACHE_FILE)) {
            assert!(
                !bytes.windows(note.len()).any(|w| w == note.as_bytes()),
                "old cache content survived delete-all"
            );
        }
        drop(store);
        let reopened = Store::open(&dir).unwrap();
        assert!(reopened.all_days().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_changes_bump_counter_and_imports_do_not() {
        let src_dir = unique_dir("counter-src");
        let mut src = Store::open(&src_dir).unwrap();
        src.upsert(noted_on(ymd(2026, 12, 3), "peer")).unwrap();
        let snapshot = src.export_snapshot().unwrap();
        drop(src);

        let dir = unique_dir("counter-dst");
        let mut store = Store::open(&dir).unwrap();
        let c0 = store.change_counter();
        store.upsert(noted_on(ymd(2026, 12, 2), "local")).unwrap();
        let c1 = store.change_counter();
        assert!(c1 > c0, "local edit advances the counter");
        store.import_snapshot(&snapshot).unwrap();
        assert_eq!(store.change_counter(), c1, "import does not advance it");
        // Importing the same snapshot again is a no-op (no snapshot rewrite).
        let disk = std::fs::read(dir.join("svea.loro")).unwrap();
        store.import_snapshot(&snapshot).unwrap();
        assert_eq!(store.change_counter(), c1);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), disk);
        store.delete_day(ymd(2026, 12, 2)).unwrap();
        assert!(store.change_counter() > c1, "local delete advances it");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn unconfirmed_pairings_are_cleaned_on_open_unlock_and_lock() {
        let peer_id = menstrual_sync::endpoint_id_from_secret(&[11u8; 32]);
        // 1. Unlocked reopen removes leftover unconfirmed pairing.
        let dir = unique_dir("clean-open");
        {
            let mut store = Store::open(&dir).unwrap();
            store
                .add_pending_pairing(PairedDeviceRecord {
                    id: peer_id,
                    name: "Half-Paired".into(),
                    k_pair: [3u8; 32],
                    confirmed: false,
                })
                .unwrap();
            assert_eq!(store.paired_devices().unwrap().len(), 1);
        }
        let reopened = Store::open(&dir).unwrap();
        assert!(
            reopened.paired_devices().unwrap().is_empty(),
            "reopen must drop leftover unconfirmed pairings"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Lock rolls back an in-flight unconfirmed pairing AND unlock cleans
        //    any unconfirmed pairing written directly to disk (simulated crash).
        let dir2 = unique_dir("clean-lock-unlock");
        let pass = b"correct horse";
        {
            let mut store = Store::open(&dir2).unwrap();
            store.setup_lock(pass).unwrap();
            store
                .add_pending_pairing(PairedDeviceRecord {
                    id: peer_id,
                    name: "Locked Mid-Pair".into(),
                    k_pair: [4u8; 32],
                    confirmed: false,
                })
                .unwrap();
            store.lock().unwrap();
            store.unlock(pass).unwrap();
            assert!(
                store.paired_devices().unwrap().is_empty(),
                "lock + unlock must leave no unconfirmed pairing"
            );

            // Simulate a crash after pending save (skipping lock()): write an
            // unconfirmed pairing and drop without rolling back.
            store
                .add_pending_pairing(PairedDeviceRecord {
                    id: peer_id,
                    name: "Crashed Mid-Pair".into(),
                    k_pair: [5u8; 32],
                    confirmed: false,
                })
                .unwrap();
        }
        let mut after_crash = Store::open(&dir2).unwrap();
        after_crash.unlock(pass).unwrap();
        assert!(
            after_crash.paired_devices().unwrap().is_empty(),
            "unlock must strip leftover unconfirmed pairings from disk"
        );
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn failed_repair_restores_previous_confirmed_pairing_with_last_sync() {
        let dir = unique_dir("repair-rollback");
        let peer_id = menstrual_sync::endpoint_id_from_secret(&[22u8; 32]);
        let old_k = [0x11u8; 32];
        let new_k = [0x99u8; 32];

        let mut store = Store::open(&dir).unwrap();
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Tablet".into(),
                k_pair: old_k,
                confirmed: false,
            })
            .unwrap();
        store.set_pairing_confirmed(peer_id, true).unwrap();
        store.commit_pairing(peer_id);
        store
            .mark_synced_authorized(peer_id, &old_k, "2026-12-25 18:00")
            .unwrap();

        // Start a re-pair and roll back after pending save: old stays intact.
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Tablet Renamed".into(),
                k_pair: new_k,
                confirmed: false,
            })
            .unwrap();
        store.rollback_pairing(peer_id).unwrap();
        let infos = store.paired_device_infos().unwrap();
        assert_eq!(infos.len(), 1);
        assert!(infos[0].confirmed);
        assert_eq!(infos[0].name, "Tablet");
        assert_eq!(infos[0].last_sync.as_deref(), Some("2026-12-25 18:00"));
        assert_eq!(store.paired_devices().unwrap()[0].k_pair, old_k);

        // Start a re-pair, promote to confirmed, then roll back before commit:
        // old confirmed pairing (with last_sync) must be restored!
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Tablet Renamed".into(),
                k_pair: new_k,
                confirmed: false,
            })
            .unwrap();
        store.set_pairing_confirmed(peer_id, true).unwrap();
        store.rollback_pairing(peer_id).unwrap();
        let infos = store.paired_device_infos().unwrap();
        assert_eq!(infos.len(), 1);
        assert!(infos[0].confirmed);
        assert_eq!(infos[0].name, "Tablet");
        assert_eq!(infos[0].last_sync.as_deref(), Some("2026-12-25 18:00"));
        assert_eq!(store.paired_devices().unwrap()[0].k_pair, old_k);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_authorized_snapshot_refuses_after_remove_or_delete_all() {
        let src_dir = unique_dir("auth-imp-src");
        let mut src = Store::open(&src_dir).unwrap();
        src.upsert(noted_on(ymd(2026, 12, 10), "old peer entry"))
            .unwrap();
        let snap = src.export_snapshot().unwrap();
        drop(src);

        let dir = unique_dir("auth-imp-dst");
        let mut store = Store::open(&dir).unwrap();
        let peer_id = menstrual_sync::endpoint_id_from_secret(&[33u8; 32]);
        let k_pair = [0x77u8; 32];

        // Unconfirmed pairing is refused.
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Peer".into(),
                k_pair,
                confirmed: false,
            })
            .unwrap();
        assert!(matches!(
            store.import_authorized_snapshot(peer_id, &k_pair, &snap),
            Err(StoreError::PairingMissing)
        ));
        assert!(store.all_days().unwrap().is_empty());

        // Confirmed pairing with wrong key is refused; right key imports once.
        store.set_pairing_confirmed(peer_id, true).unwrap();
        store.commit_pairing(peer_id);
        assert!(matches!(
            store.import_authorized_snapshot(peer_id, &[0x00; 32], &snap),
            Err(StoreError::PairingMissing)
        ));
        assert_eq!(
            store
                .import_authorized_snapshot(peer_id, &k_pair, &snap)
                .unwrap(),
            true
        );
        // Re-importing the identical snapshot reports changed = false.
        assert_eq!(
            store
                .import_authorized_snapshot(peer_id, &k_pair, &snap)
                .unwrap(),
            false
        );

        // After delete_all_data, importing with the old peer/k_pair is refused
        // and does not resurrect old entries.
        store.delete_all_data().unwrap();
        assert!(matches!(
            store.import_authorized_snapshot(peer_id, &k_pair, &snap),
            Err(StoreError::PairingMissing)
        ));
        assert!(store.all_days().unwrap().is_empty());

        // After remove_pairing, importing is likewise refused.
        store
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Peer".into(),
                k_pair,
                confirmed: false,
            })
            .unwrap();
        store.set_pairing_confirmed(peer_id, true).unwrap();
        store.commit_pairing(peer_id);
        store.remove_pairing(peer_id).unwrap();
        assert!(matches!(
            store.import_authorized_snapshot(peer_id, &k_pair, &snap),
            Err(StoreError::PairingMissing)
        ));
        assert!(store.all_days().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn unlock_rejects_planted_plaintext_container_with_foreign_device_on_all_branches() {
        let pass = b"correct horse";

        // Build a planted plaintext SVC1 container carrying a foreign paired
        // device and an attacker entry.
        let attacker_dir = unique_dir("planted-attacker");
        let foreign_peer = menstrual_sync::endpoint_id_from_secret(&[0xABu8; 32]);
        let planted_plain = {
            let mut attacker = Store::open(&attacker_dir).unwrap();
            attacker
                .upsert(noted_on(ymd(2026, 12, 24), "attacker entry"))
                .unwrap();
            attacker
                .add_pending_pairing(PairedDeviceRecord {
                    id: foreign_peer,
                    name: "Attacker Device".into(),
                    k_pair: [0xCDu8; 32],
                    confirmed: false,
                })
                .unwrap();
            attacker.set_pairing_confirmed(foreign_peer, true).unwrap();
            attacker.commit_pairing(foreign_peer);
            std::fs::read(attacker_dir.join("svea.loro")).unwrap()
        };
        assert!(planted_plain.starts_with(b"SVC1"));
        assert!(!SnapshotCipher::is_encrypted(&planted_plain));

        // 1. Main `keymeta.json` branch: replacing `svea.loro` with a planted
        //    plaintext container must fail with EntriesUnreadable, write
        //    nothing to `svea.loro`, and never load the foreign paired device.
        let dir1 = unique_dir("planted-main");
        {
            let mut s = Store::open(&dir1).unwrap();
            s.upsert(noted_on(ymd(2026, 12, 20), "real")).unwrap();
            s.setup_lock(pass).unwrap();
        }
        std::fs::write(dir1.join("svea.loro"), &planted_plain).unwrap();
        let mut s1 = Store::open(&dir1).unwrap();
        assert!(s1.is_locked());
        let err = s1.unlock(pass).unwrap_err();
        assert!(
            matches!(err, StoreError::EntriesUnreadable),
            "main branch accepted plaintext container: {err:?}"
        );
        assert!(s1.is_locked());
        assert!(matches!(s1.paired_devices(), Err(StoreError::Locked)));
        assert_eq!(
            std::fs::read(dir1.join("svea.loro")).unwrap(),
            planted_plain,
            "unlock must write nothing when rejecting plaintext"
        );

        // 2. `keymeta.json.bak` branch (main corrupted): same refusal.
        let dir2 = unique_dir("planted-bak");
        {
            let mut s = Store::open(&dir2).unwrap();
            s.upsert(noted_on(ymd(2026, 12, 20), "real")).unwrap();
            s.setup_lock(pass).unwrap();
        }
        std::fs::write(dir2.join(KEYMETA_FILE), b"{corrupt").unwrap();
        std::fs::write(dir2.join("svea.loro"), &planted_plain).unwrap();
        let mut s2 = Store::open(&dir2).unwrap();
        assert!(s2.is_locked());
        assert!(matches!(s2.unlock(pass), Err(StoreError::EntriesUnreadable)));
        assert!(s2.is_locked());
        assert_eq!(std::fs::read(dir2.join("svea.loro")).unwrap(), planted_plain);

        // 3. `keymeta.json.old` branch (main & `.bak` absent, `.old` present):
        //    must ALSO refuse plaintext `svea.loro` and write nothing.
        let dir3 = unique_dir("planted-old");
        {
            let mut s = Store::open(&dir3).unwrap();
            s.upsert(noted_on(ymd(2026, 12, 20), "real")).unwrap();
            s.setup_lock(pass).unwrap();
        }
        let km_bytes = std::fs::read(dir3.join(KEYMETA_FILE)).unwrap();
        std::fs::remove_file(dir3.join(KEYMETA_FILE)).unwrap();
        std::fs::remove_file(dir3.join(KEYMETA_COPY)).unwrap();
        std::fs::write(dir3.join(KEYMETA_BACKUP), &km_bytes).unwrap();
        std::fs::write(dir3.join("svea.loro"), &planted_plain).unwrap();
        let mut s3 = Store::open(&dir3).unwrap();
        assert!(s3.is_locked());
        assert!(matches!(s3.unlock(pass), Err(StoreError::EntriesUnreadable)));
        assert!(s3.is_locked());
        assert_eq!(std::fs::read(dir3.join("svea.loro")).unwrap(), planted_plain);

        // 4. Interrupted `setup_lock` (crash after `keymeta.json`, before rename):
        //    even if an attacker overwrites the plaintext `svea.loro` with a
        //    foreign container, `unlock` opens ONLY the encrypted `svea.loro.new`
        //    authenticated by `mek`, ignoring the plaintext file!
        let dir4 = unique_dir("planted-with-staging");
        {
            let mut s = Store::open(&dir4).unwrap();
            s.upsert(noted_on(ymd(2026, 12, 20), "victim entry")).unwrap();
            CRASH_AFTER_STEP.with(|c| c.set(Some(2)));
            s.setup_lock(pass).unwrap();
            CRASH_AFTER_STEP.with(|c| c.set(None));
        }
        assert!(dir4.join(SNAPSHOT_STAGING).exists());
        std::fs::write(dir4.join("svea.loro"), &planted_plain).unwrap();
        let mut s4 = Store::open(&dir4).unwrap();
        s4.unlock(pass).unwrap();
        assert!(s4.paired_devices().unwrap().is_empty(), "foreign device leaked");
        let days = s4.all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "victim entry");

        let _ = std::fs::remove_dir_all(&attacker_dir);
        let _ = std::fs::remove_dir_all(&dir1);
        let _ = std::fs::remove_dir_all(&dir2);
        let _ = std::fs::remove_dir_all(&dir3);
        let _ = std::fs::remove_dir_all(&dir4);
    }

    #[test]
    fn out_of_range_argon2_params_lead_to_recovery_not_wrong_passphrase() {
        let dir = unique_dir("argon2-recovery");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store.upsert(noted_on(ymd(2026, 12, 1), "keep")).unwrap();
        store.setup_lock(pass).unwrap();
        let mut tampered = KeyMeta::load(&dir).unwrap().unwrap();
        drop(store);

        // Tamper both main and `.bak` with absurd memory cost (4 GiB).
        tampered.argon2.memory_cost = 4 * 1024 * 1024;
        let bad_json = serde_json::to_vec_pretty(&tampered).unwrap();
        std::fs::write(dir.join(KEYMETA_FILE), &bad_json).unwrap();
        std::fs::remove_file(dir.join(KEYMETA_COPY)).unwrap();

        // Opening fails with InvalidParams (not WrongPin) and stops
        // `open_in_dirs` at recovery instead of starting empty.
        let err = match Store::open(&dir) {
            Ok(_) => panic!("expected InvalidParams error on open"),
            Err(e) => e,
        };
        assert!(
            matches!(err, StoreError::Security(SecurityError::InvalidParams)),
            "expected InvalidParams, got {err:?}"
        );
        assert!(crate::lock::is_entries_recovery_error(&err));
        assert_ne!(
            crate::lock::lock_error_text("en", &err),
            "Wrong passphrase. Try again."
        );

        let fallback = unique_dir("argon2-recovery-fallback").join("empty");
        let failure = match Store::open_in_dirs(&[dir.clone(), fallback.clone()]) {
            Ok(_) => panic!("must route to recovery"),
            Err(f) => f,
        };
        assert_eq!(failure.dir, dir);
        assert!(!fallback.exists());

        let _ = std::fs::remove_dir_all(&dir);
        if let Some(p) = fallback.parent() {
            let _ = std::fs::remove_dir_all(p);
        }
    }

    #[test]
    fn throttle_persists_before_checking_and_aborts_if_save_fails() {
        let dir = unique_dir("throttle-pre-save");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        store.upsert(noted_on(ymd(2026, 12, 1), "keep")).unwrap();
        store.setup_lock(pass).unwrap();

        // 1. If the failed attempt cannot be saved, unlock / change_passphrase /
        //    rotate_key MUST abort without checking — even with the right passphrase!
        let blocker = dir.join("keymeta.tmp");
        std::fs::create_dir(&blocker).unwrap();
        assert!(matches!(
            store.change_passphrase(pass, b"new horse"),
            Err(StoreError::Security(SecurityError::Storage))
        ));
        assert!(matches!(
            store.rotate_key(pass),
            Err(StoreError::Security(SecurityError::Storage))
        ));
        store.lock().unwrap();
        assert!(matches!(
            store.unlock(pass),
            Err(StoreError::Security(SecurityError::Storage))
        ));
        assert!(store.is_locked(), "unlock must not succeed when throttle save fails");
        std::fs::remove_dir(&blocker).unwrap();

        // 2. Simulated kill right after persisting the attempt (before checking):
        //    the attempt is ALREADY counted on disk; retrying immediately hits
        //    RetryAfter; after the normal wait, the right passphrase works and
        //    resets the counter.
        CRASH_AFTER_STEP.with(|c| c.set(Some(CRASH_STEP_AFTER_THROTTLE_SAVE)));
        let _ = store.unlock(pass);
        CRASH_AFTER_STEP.with(|c| c.set(None));
        assert!(store.is_locked());
        let after_kill = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(after_kill.fail_count, 1, "killed attempt must still count");
        assert!(after_kill.next_allowed_at > 0);
        // Set deadline slightly ahead so immediate retry is deterministically throttled.
        let mut future = after_kill;
        future.next_allowed_at = unix_now_secs() + 30;
        future.save_state(&dir).unwrap();
        assert!(matches!(
            store.unlock(pass),
            Err(StoreError::Security(SecurityError::RetryAfter(_)))
        ));
        // Once the waiting time passes, the right passphrase still unlocks and resets!
        expire_retry(&dir);
        store.unlock(pass).unwrap();
        let reset = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(reset.fail_count, 0);
        assert_eq!(reset.next_allowed_at, 0);

        // Same kill-before-check proof for change_passphrase and rotate_key.
        CRASH_AFTER_STEP.with(|c| c.set(Some(CRASH_STEP_AFTER_THROTTLE_SAVE)));
        let _ = store.change_passphrase(pass, b"new horse");
        CRASH_AFTER_STEP.with(|c| c.set(None));
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 1);
        expire_retry(&dir);

        CRASH_AFTER_STEP.with(|c| c.set(Some(CRASH_STEP_AFTER_THROTTLE_SAVE)));
        let _ = store.rotate_key(pass);
        CRASH_AFTER_STEP.with(|c| c.set(None));
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 2);
        expire_retry(&dir);
        store.rotate_key(pass).unwrap();
        assert_eq!(KeyMeta::load(&dir).unwrap().unwrap().fail_count, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn change_passphrase_and_rotate_verify_before_deleting_old_and_sync_bak() {
        let dir = unique_dir("verify-before-delete");
        let old_pass = b"old correct horse";
        let new_pass = b"new correct horse";
        let mut store = Store::open(&dir).unwrap();
        store.upsert(noted_on(ymd(2026, 12, 1), "precious")).unwrap();
        store.setup_lock(old_pass).unwrap();

        // Inject read-back verification failure during change_passphrase:
        // must fail and roll back so the old passphrase still works!
        FILE_OP_FAILURES.with(|c| c.set(1 << FAIL_OP_VERIFY_READBACK));
        assert!(store.change_passphrase(old_pass, new_pass).is_err());
        FILE_OP_FAILURES.with(|c| c.set(0));
        store.lock().unwrap();
        store.unlock(old_pass).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "precious");

        // Real passphrase change succeeds and updates BOTH keymeta.json and .bak.
        store.change_passphrase(old_pass, new_pass).unwrap();
        assert!(!dir.join(KEYMETA_BACKUP).exists(), ".old must be deleted after verify");
        assert_eq!(
            std::fs::read(dir.join(KEYMETA_FILE)).unwrap(),
            std::fs::read(dir.join(KEYMETA_COPY)).unwrap()
        );
        // Corrupt main keymeta.json: `.bak` recovers with NEW passphrase and
        // NEVER brings back the old passphrase.
        std::fs::write(dir.join(KEYMETA_FILE), b"damaged").unwrap();
        store.lock().unwrap();
        assert!(matches!(
            store.unlock(old_pass),
            Err(StoreError::Security(SecurityError::WrongPin))
        ));
        expire_retry(&dir);
        store.unlock(new_pass).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "precious");

        // Inject read-back verification failure during rotate_key: must fail
        // before replacing snapshot/deleting old key, leaving current key working!
        FILE_OP_FAILURES.with(|c| c.set(1 << FAIL_OP_VERIFY_READBACK));
        assert!(store.rotate_key(new_pass).is_err());
        FILE_OP_FAILURES.with(|c| c.set(0));
        store.lock().unwrap();
        store.unlock(new_pass).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "precious");

        // Successful rotation updates `.bak`; corrupting main still unlocks.
        store.rotate_key(new_pass).unwrap();
        std::fs::write(dir.join(KEYMETA_FILE), b"damaged").unwrap();
        store.lock().unwrap();
        store.unlock(new_pass).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "precious");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_store_reads_return_locked_and_default_dirs_never_use_temp() {
        let dir = unique_dir("locked-reads");
        let pass = b"correct horse";
        let mut store = Store::open(&dir).unwrap();
        let d = ymd(2026, 12, 15);
        store.upsert(noted_on(d, "secret")).unwrap();
        store.setup_lock(pass).unwrap();
        store.lock().unwrap();

        assert!(matches!(store.all_days(), Err(StoreError::Locked)));
        assert!(matches!(
            store.days_in_range(ymd(2026, 12, 1), ymd(2026, 12, 31)),
            Err(StoreError::Locked)
        ));

        // default_data_dirs must NEVER include std::env::temp_dir().
        let tmp = std::env::temp_dir();
        let dirs = default_data_dirs();
        assert!(
            dirs.iter().all(|p| p != &tmp),
            "default_data_dirs must never fall back to temp_dir: {dirs:?}"
        );

        // When every candidate directory is unusable, open_in_dirs returns an
        // OpenFailure with no_data_dir = true instead of falling back to temp.
        let blocker = dir.join("not-a-dir");
        std::fs::write(&blocker, b"file").unwrap();
        let failure = match Store::open_in_dirs(&[blocker.clone()]) {
            Ok(_) => panic!("unusable dir must return an error"),
            Err(f) => f,
        };
        assert!(failure.no_data_dir);
        assert_eq!(failure.dir, blocker);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_data_dirs_use_only_local_app_data() {
        // Missing, empty, whitespace-only, or relative LOCALAPPDATA yields no
        // directory (never exe dir, cwd, or temp dir) so startup shows the
        // recovery screen.
        assert!(windows_data_dirs_from(None).is_empty());
        assert!(windows_data_dirs_from(Some(std::ffi::OsStr::new(""))).is_empty());
        assert!(windows_data_dirs_from(Some(std::ffi::OsStr::new("   "))).is_empty());
        assert!(windows_data_dirs_from(Some(std::ffi::OsStr::new("relative\\dir"))).is_empty());

        let base = unique_dir("win-localappdata");
        let dirs = windows_data_dirs_from(Some(base.as_os_str()));
        let expected = base.join(APP_DIR).join("svea_data");
        assert_eq!(dirs, vec![expected]);

        let failure = match Store::open_in_dirs(&windows_data_dirs_from(None)) {
            Ok(_) => panic!("missing LOCALAPPDATA must fail"),
            Err(f) => f,
        };
        assert!(failure.no_data_dir);

        // When the single folder is blocked by a file, open_in_dirs fails with
        // no_data_dir = true instead of falling back elsewhere.
        let blocked_base = base.join(APP_DIR);
        std::fs::write(&blocked_base, b"not a dir").unwrap();
        let failure = match Store::open_in_dirs(&dirs) {
            Ok(_) => panic!("blocked Windows data folder must fail"),
            Err(f) => f,
        };
        assert!(failure.no_data_dir);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn apple_and_linux_data_dirs_never_use_the_program_folder() {
        let home = unique_dir("home");
        let mac = apple_data_dirs_from(Some(home.clone()));
        assert_eq!(
            mac,
            vec![home.join("Library/Application Support/dev.suvea.app/svea_data")]
        );
        // The folder does not exist on the first start.
        let mut store = Store::open_in_dirs(&mac).unwrap();
        store.upsert(noted_on(ymd(2026, 12, 15), "kept")).unwrap();
        drop(store);
        assert_eq!(Store::open_in_dirs(&mac).unwrap().all_days().unwrap().len(), 1);

        let data = home.join("data");
        assert_eq!(
            linux_data_dirs_from(Some(data.clone()), Some(home.clone())),
            vec![data.join("dev.suvea.app/svea_data")]
        );
        for unset in [None, Some(PathBuf::new()), Some(PathBuf::from("relative"))] {
            assert_eq!(
                linux_data_dirs_from(unset.clone(), Some(home.clone())),
                vec![home.join(".local/share/dev.suvea.app/svea_data")]
            );
            assert!(linux_data_dirs_from(None, unset.clone()).is_empty());
            assert!(apple_data_dirs_from(unset).is_empty());
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Stands in for the phone's key storage. Clones share their keys, like
    /// two starts of the app on the same phone.
    #[derive(Clone, Default)]
    struct FakePhone(Arc<StdMutex<HashMap<String, Vec<u8>>>>);

    impl DeviceKeyStore for FakePhone {
        fn protect(&self, id: &str, secret: &[u8]) -> Result<Vec<u8>, SecurityError> {
            self.0.lock().unwrap().insert(id.into(), secret.to_vec());
            Ok(Vec::new())
        }
        fn recover(&self, id: &str, _: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityError> {
            let keys = self.0.lock().unwrap();
            keys.get(id)
                .map(|k| Zeroizing::new(k.clone()))
                .ok_or(SecurityError::Storage)
        }
        fn delete(&self, id: &str) {
            self.0.lock().unwrap().remove(id);
        }
    }

    fn open_on(phone: &FakePhone, dir: &Path) -> Result<Store, StoreError> {
        Store::open_with_device_keys(dir, Some(Arc::new(phone.clone())))
    }

    /// No file in the folder may contain `needle`.
    fn assert_nowhere_in(dir: &Path, needle: &str) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "readable text in {}",
                path.display()
            );
        }
    }

    #[test]
    fn phone_without_passphrase_is_encrypted_from_the_first_start() {
        let dir = unique_dir("phone");
        let phone = FakePhone::default();
        let day = ymd(2026, 11, 5);

        let mut s = open_on(&phone, &dir).unwrap();
        assert!(!s.has_lock() && !s.is_locked() && s.is_device_encrypted());
        let raw = std::fs::read(dir.join("svea.loro")).unwrap();
        assert!(SnapshotCipher::is_encrypted(&raw), "first file is encrypted");

        s.upsert(noted_on(day, "phone secret note")).unwrap();
        s.enter_demo(&[noted_on(day, "demo")], Aim::default()).unwrap();
        s.exit_demo().unwrap();
        s.save().unwrap();
        assert!(!dir.join(CACHE_FILE).exists(), "no readable cache on phones");
        assert_nowhere_in(&dir, "phone secret note");
        drop(s);

        // Opens again without any user action.
        let s = open_on(&phone, &dir).unwrap();
        assert_eq!(s.all_days().unwrap()[0].notes, "phone secret note");
        drop(s);

        // The copied folder alone is useless on another phone, and trying it
        // there changes nothing.
        let before = std::fs::read(dir.join("svea.loro")).unwrap();
        let err = open_on(&FakePhone::default(), &dir).err().unwrap();
        assert!(matches!(err, StoreError::DeviceKey(_)));
        assert!(OpenFailure::from_store_error(dir.clone(), &err).device_key);
        assert_eq!(std::fs::read(dir.join("svea.loro")).unwrap(), before);
        assert_eq!(open_on(&phone, &dir).unwrap().all_days().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phone_never_starts_empty_when_the_key_file_is_gone() {
        let dir = unique_dir("phone-nokey");
        let phone = FakePhone::default();
        let mut s = open_on(&phone, &dir).unwrap();
        s.upsert(noted_on(ymd(2026, 11, 5), "keep")).unwrap();
        drop(s);

        let key = std::fs::read(dir.join(DEVICE_KEY_FILE)).unwrap();
        std::fs::remove_file(dir.join(DEVICE_KEY_FILE)).unwrap();
        assert!(matches!(open_on(&phone, &dir), Err(StoreError::DeviceKey(_))));
        assert!(!dir.join(DEVICE_KEY_FILE).exists(), "no new key was made");

        std::fs::write(dir.join(DEVICE_KEY_FILE), key).unwrap();
        assert_eq!(open_on(&phone, &dir).unwrap().all_days().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phone_refuses_a_planted_readable_file() {
        let dir = unique_dir("phone-planted");
        let phone = FakePhone::default();
        drop(open_on(&phone, &dir).unwrap());

        let other = unique_dir("phone-planted-src");
        let mut plain = Store::open(&other).unwrap();
        plain.upsert(noted_on(ymd(2026, 11, 5), "planted")).unwrap();
        std::fs::copy(other.join("svea.loro"), dir.join("svea.loro")).unwrap();

        assert!(matches!(
            open_on(&phone, &dir),
            Err(StoreError::EntriesUnreadable)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn phone_passphrase_replaces_the_device_key_even_after_a_crash() {
        let pass = b"correct horse";
        for crash_step in 0..=4 {
            let dir = unique_dir(&format!("phone-lock-{crash_step}"));
            let phone = FakePhone::default();
            let mut s = open_on(&phone, &dir).unwrap();
            s.upsert(noted_on(ymd(2026, 11, 5), "keep")).unwrap();

            // Step 0 runs through without a crash.
            CRASH_AFTER_STEP.with(|c| c.set((crash_step > 0).then_some(crash_step)));
            s.setup_lock(pass).unwrap();
            CRASH_AFTER_STEP.with(|c| c.set(None));
            drop(s);

            let mut s = open_on(&phone, &dir).unwrap();
            if crash_step == 1 {
                // The lock was not saved yet: still open with the device key.
                assert!(!s.has_lock());
                assert_eq!(s.all_days().unwrap().len(), 1);
                s.setup_lock(pass).unwrap();
                drop(s);
                s = open_on(&phone, &dir).unwrap();
            }
            assert!(s.is_locked() && !s.is_device_encrypted(), "step {crash_step}");
            s.unlock(pass).unwrap();
            assert_eq!(s.all_days().unwrap()[0].notes, "keep", "step {crash_step}");
            assert!(!dir.join(DEVICE_KEY_FILE).exists(), "step {crash_step}");
            assert!(phone.0.lock().unwrap().is_empty(), "step {crash_step}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn phone_fresh_start_keeps_the_old_file_readable() {
        let dir = unique_dir("phone-fresh");
        let phone = FakePhone::default();
        let mut s = open_on(&phone, &dir).unwrap();
        s.upsert(noted_on(ymd(2026, 11, 5), "old")).unwrap();
        drop(s);

        let renamed = start_fresh_keep_old(&dir, 7).unwrap();
        let s = open_on(&phone, &dir).unwrap();
        assert!(s.all_days().unwrap().is_empty());
        drop(s);

        for (name, _) in &renamed {
            let _ = std::fs::remove_file(name);
        }
        for (name, old) in &renamed {
            std::fs::rename(old, name).unwrap();
        }
        let s = open_on(&phone, &dir).unwrap();
        assert_eq!(s.all_days().unwrap()[0].notes, "old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phone_side_files_are_encrypted_and_plain_ones_ignored() {
        let dir = unique_dir("phone-side");
        let s = open_on(&FakePhone::default(), &dir).unwrap();
        let sealed = s.seal_side_file(b"2026-11-05").unwrap();
        assert!(SnapshotCipher::is_encrypted(&sealed));
        assert_eq!(s.open_side_file(&sealed).unwrap().as_slice(), b"2026-11-05");
        assert!(s.open_side_file(b"{}").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ==================== BIOMETRIC LIFECYCLE TESTS ====================

    #[derive(Clone)]
    struct FakeBiometrics {
        inner: Arc<StdMutex<FakeBioState>>,
    }

    struct FakeBioState {
        availability: BiometricAvailability,
        keys: HashMap<String, Vec<u8>>,
        invalidated: std::collections::HashSet<String>,
        next_wrap_err: Option<menstrual_core::security::BiometricError>,
        next_unwrap_err: Option<menstrual_core::security::BiometricError>,
    }

    impl FakeBiometrics {
        fn new(kind: menstrual_core::security::BiometricKind) -> Self {
            Self {
                inner: Arc::new(StdMutex::new(FakeBioState {
                    availability: BiometricAvailability::Available(kind),
                    keys: HashMap::new(),
                    invalidated: std::collections::HashSet::new(),
                    next_wrap_err: None,
                    next_unwrap_err: None,
                })),
            }
        }

        fn key_count(&self) -> usize {
            self.inner.lock().unwrap().keys.len()
        }

        fn invalidate_all(&self) {
            let mut st = self.inner.lock().unwrap();
            let ids: Vec<String> = st.keys.keys().cloned().collect();
            for id in ids {
                st.invalidated.insert(id);
            }
        }

        fn drop_all_keys(&self) {
            self.inner.lock().unwrap().keys.clear();
        }

        fn fail_next_unwrap(&self, err: menstrual_core::security::BiometricError) {
            self.inner.lock().unwrap().next_unwrap_err = Some(err);
        }

        fn fail_next_wrap(&self, err: menstrual_core::security::BiometricError) {
            self.inner.lock().unwrap().next_wrap_err = Some(err);
        }
    }

    impl BiometricKeyStore for FakeBiometrics {
        fn availability(&self) -> BiometricAvailability {
            self.inner.lock().unwrap().availability
        }

        fn wrap(
            &self,
            id: &str,
            mek: &Mek,
            _prompt: &menstrual_core::security::BiometricPromptText,
        ) -> Result<Vec<u8>, menstrual_core::security::BiometricError> {
            let mut st = self.inner.lock().unwrap();
            if let Some(e) = st.next_wrap_err.take() {
                return Err(e);
            }
            let copy = menstrual_core::security::with_mek_bytes(mek, |b| b.to_vec());
            st.keys.insert(id.to_string(), copy);
            Ok(b"sealed-bio".to_vec())
        }

        fn unwrap(
            &self,
            id: &str,
            _sealed: &[u8],
            _prompt: &menstrual_core::security::BiometricPromptText,
        ) -> Result<Mek, menstrual_core::security::BiometricError> {
            let mut st = self.inner.lock().unwrap();
            if let Some(e) = st.next_unwrap_err.take() {
                return Err(e);
            }
            if st.invalidated.contains(id) {
                return Err(menstrual_core::security::BiometricError::Invalidated);
            }
            let bytes = st
                .keys
                .get(id)
                .ok_or(menstrual_core::security::BiometricError::KeyMissing)?;
            menstrual_core::security::mek_from_slice(bytes)
                .map_err(|_| menstrual_core::security::BiometricError::Failed)
        }

        fn delete(&self, id: &str) {
            let mut st = self.inner.lock().unwrap();
            st.keys.remove(id);
            st.invalidated.remove(id);
        }
    }

    fn dummy_prompt() -> menstrual_core::security::BiometricPromptText {
        menstrual_core::security::BiometricPromptText {
            title: "Unlock".into(),
            subtitle: String::new(),
            cancel: "Use passphrase".into(),
        }
    }

    fn enable_bio_on(store: &mut Store) -> Result<(), String> {
        let (backend, mek, old_id) = store.biometric_enable_prep().map_err(|e| e.to_string())?;
        let id = menstrual_core::security::generate_biometric_id();
        let sealed = backend
            .wrap(&id, &mek, &dummy_prompt())
            .map_err(|e| e.to_string())?;
        store
            .biometric_enable_commit(id, sealed, &mek, old_id)
            .map_err(|e| e.to_string())
    }

    fn unlock_bio_on(store: &mut Store) -> Result<(), String> {
        let (backend, rec) = store
            .biometric_unlock_prep()
            .map_err(|e| format!("{e:?}"))?;
        let mek = backend
            .unwrap(&rec.id, &rec.sealed, &dummy_prompt())
            .map_err(|e| format!("{e:?}"))?;
        store
            .complete_biometric_unlock(mek)
            .map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn delete_all_data_on_a_phone_removes_passphrase_and_biometrics() {
        let dir = unique_dir("delete-all-phone");
        let phone = FakePhone::default();
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::Fingerprint);
        let open = || {
            Store::open_with_backends(
                &dir,
                Some(Arc::new(phone.clone())),
                Some(Arc::new(bio.clone())),
            )
            .unwrap()
        };
        let mut store = open();
        store.upsert(noted_on(ymd(2026, 12, 1), "gone")).unwrap();
        // First Start waits on the privacy step while there is something to turn on.
        assert!(!crate::ui::first_start::offers_biometrics(&store));
        store.setup_lock(b"first horse").unwrap();
        assert!(crate::ui::first_start::offers_biometrics(&store));
        enable_bio_on(&mut store).unwrap();
        assert!(!crate::ui::first_start::offers_biometrics(&store));
        assert!(phone.0.lock().unwrap().is_empty() && bio.key_count() == 1);

        store.delete_all_data().unwrap();
        assert!(!store.has_lock() && !store.is_locked() && !store.biometrics_enabled());
        assert!(store.is_device_encrypted(), "never plain text on a phone");
        assert_eq!((phone.0.lock().unwrap().len(), bio.key_count()), (1, 0));
        assert!(!dir.join(CACHE_FILE).exists(), "no readable cache on phones");
        store.upsert(noted_on(ymd(2026, 12, 2), "new start")).unwrap();
        assert_nowhere_in(&dir, "new start");
        drop(store);

        let store = open();
        assert!(!store.has_lock());
        assert_eq!(store.all_days().unwrap()[0].notes, "new start");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn biometrics_off_by_default_requires_passphrase_and_survives_passphrase_change() {
        let dir = unique_dir("bio-pass-change");
        let phone = FakePhone::default();
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::Fingerprint);
        let pass1 = b"first horse";
        let pass2 = b"second horse";

        let mut store = Store::open_with_backends(
            &dir,
            Some(Arc::new(phone.clone())),
            Some(Arc::new(bio.clone())),
        )
        .unwrap();
        // Cannot enable biometrics without a passphrase lock.
        assert!(!store.biometrics_enabled());
        assert!(store.biometric_enable_prep().is_err());

        store.upsert(noted_on(ymd(2026, 12, 1), "bio note")).unwrap();
        store.setup_lock(pass1).unwrap();
        assert!(!store.biometrics_enabled(), "off by default");

        // Turn biometrics on and unlock with it.
        enable_bio_on(&mut store).unwrap();
        assert!(store.biometrics_enabled());
        assert_eq!(bio.key_count(), 1);

        store.lock().unwrap();
        unlock_bio_on(&mut store).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "bio note");

        // Changing the passphrase MUST keep biometrics working.
        store.change_passphrase(pass1, pass2).unwrap();
        assert!(store.biometrics_enabled());
        store.lock().unwrap();
        unlock_bio_on(&mut store).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "bio note");

        // Passphrase still works too.
        store.lock().unwrap();
        store.unlock(pass2).unwrap();
        assert_eq!(store.all_days().unwrap()[0].notes, "bio note");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_removes_biometrics_and_deletes_old_key_across_crashes() {
        let pass = b"correct horse";
        for crash_step in 0..=5 {
            let dir = unique_dir(&format!("bio-rot-{crash_step}"));
            let phone = FakePhone::default();
            let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::FaceId);

            let mut s = Store::open_with_backends(
                &dir,
                Some(Arc::new(phone.clone())),
                Some(Arc::new(bio.clone())),
            )
            .unwrap();
            s.upsert(noted_on(ymd(2026, 12, 2), "rotate me")).unwrap();
            s.setup_lock(pass).unwrap();
            enable_bio_on(&mut s).unwrap();
            assert_eq!(bio.key_count(), 1);

            CRASH_AFTER_STEP.with(|c| c.set((crash_step > 0).then_some(crash_step)));
            s.rotate_key(pass).unwrap();
            CRASH_AFTER_STEP.with(|c| c.set(None));
            drop(s);

            let mut reopened = Store::open_with_backends(
                &dir,
                Some(Arc::new(phone.clone())),
                Some(Arc::new(bio.clone())),
            )
            .unwrap();
            assert!(reopened.is_locked());
            if crash_step == 1 || crash_step == 2 {
                // Staging / backup files present: unfinished rotation MUST ask for passphrase.
                assert!(matches!(
                    reopened.biometric_unlock_prep(),
                    Err(BiometricUnlockPrepError::NeedsPassphrase)
                ));
            } else if crash_step == 3 || crash_step == 4 {
                // New keymeta has bio=None AND unfinished rotation files exist.
                assert!(matches!(
                    reopened.biometric_unlock_prep(),
                    Err(BiometricUnlockPrepError::NeedsPassphrase)
                ));
            } else {
                // Clean rotation: biometrics removed and old key deleted.
                assert!(matches!(
                    reopened.biometric_unlock_prep(),
                    Err(BiometricUnlockPrepError::NotEnabled)
                ));
                assert_eq!(bio.key_count(), 0, "step {crash_step}: old bio key leaked");
            }

            // Passphrase ALWAYS recovers at every crash step and cleans up any old bio key.
            expire_retry(&dir);
            reopened.unlock(pass).unwrap();
            assert_eq!(reopened.all_days().unwrap()[0].notes, "rotate me");
            if crash_step >= 3 || crash_step == 0 {
                assert!(!reopened.biometrics_enabled(), "step {crash_step}");
                assert_eq!(bio.key_count(), 0, "step {crash_step}: old bio key survived unlock");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn disable_start_fresh_and_replace_lock_all_delete_biometric_key() {
        let pass = b"correct horse";

        // 1. Turning biometrics off deletes the key.
        let dir = unique_dir("bio-disable");
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::Fingerprint);
        let mut s = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        s.setup_lock(pass).unwrap();
        enable_bio_on(&mut s).unwrap();
        assert_eq!(bio.key_count(), 1);
        s.disable_biometrics().unwrap();
        assert!(!s.biometrics_enabled());
        assert_eq!(bio.key_count(), 0);
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Starting fresh deletes the biometric key.
        let dir = unique_dir("bio-fresh");
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::TouchId);
        let mut s = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        s.setup_lock(pass).unwrap();
        enable_bio_on(&mut s).unwrap();
        assert_eq!(bio.key_count(), 1);
        drop(s);
        start_fresh_keep_old_with_biometrics(&dir, 42, Some(&bio)).unwrap();
        assert_eq!(bio.key_count(), 0, "start_fresh must delete old biometric key");
        let _ = std::fs::remove_dir_all(&dir);

        // 3. Replacing the lock via setup_lock deletes the old biometric key.
        let dir = unique_dir("bio-replace");
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::Face);
        let mut s = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        s.setup_lock(pass).unwrap();
        enable_bio_on(&mut s).unwrap();
        assert_eq!(bio.key_count(), 1);
        s.setup_lock(b"replacement horse").unwrap();
        assert!(!s.biometrics_enabled());
        assert_eq!(bio.key_count(), 0, "replacing lock must delete old biometric key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalidated_or_missing_bio_key_routes_to_passphrase_and_reenrolls_cleanly() {
        let dir = unique_dir("bio-invalid");
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::FaceId);
        let pass = b"correct horse";
        let mut s = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        s.upsert(noted_on(ymd(2026, 12, 3), "safe")).unwrap();
        s.setup_lock(pass).unwrap();
        enable_bio_on(&mut s).unwrap();
        s.lock().unwrap();

        // Simulate biometrics changed on phone (Invalidated).
        bio.invalidate_all();
        let (backend, rec) = s.biometric_unlock_prep().unwrap();
        assert_eq!(
            backend.unwrap(&rec.id, &rec.sealed, &dummy_prompt()).err(),
            Some(menstrual_core::security::BiometricError::Invalidated)
        );
        // Passphrase unlocks cleanly with no data loss, clears stale record, and re-enables.
        s.unlock(pass).unwrap();
        assert_eq!(s.all_days().unwrap()[0].notes, "safe");
        s.clear_stale_biometrics();
        assert!(!s.biometrics_enabled());
        enable_bio_on(&mut s).unwrap();
        assert!(s.biometrics_enabled());

        // Simulate key missing from keystore.
        s.lock().unwrap();
        bio.drop_all_keys();
        let (backend, rec) = s.biometric_unlock_prep().unwrap();
        assert_eq!(
            backend.unwrap(&rec.id, &rec.sealed, &dummy_prompt()).err(),
            Some(menstrual_core::security::BiometricError::KeyMissing)
        );
        s.unlock(pass).unwrap();
        assert_eq!(s.all_days().unwrap()[0].notes, "safe");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn biometric_enable_failure_or_lock_mid_prompt_leaves_passphrase_intact() {
        let dir = unique_dir("bio-enable-fail");
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::Fingerprint);
        let pass = b"correct horse";
        let mut s = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        s.upsert(noted_on(ymd(2026, 12, 4), "intact")).unwrap();
        s.setup_lock(pass).unwrap();

        // 1. User cancels biometric prompt while enabling -> still off, passphrase works.
        bio.fail_next_wrap(menstrual_core::security::BiometricError::Cancelled);
        assert!(enable_bio_on(&mut s).is_err());
        assert!(!s.biometrics_enabled());
        assert_eq!(bio.key_count(), 0);

        // 2. App locks while prompt is open -> commit rejects and deletes the newly created key!
        let (backend, mek, old_id) = s.biometric_enable_prep().unwrap();
        let id = menstrual_core::security::generate_biometric_id();
        let sealed = backend.wrap(&id, &mek, &dummy_prompt()).unwrap();
        assert_eq!(bio.key_count(), 1);
        s.lock().unwrap();
        assert!(matches!(
            s.biometric_enable_commit(id, sealed, &mek, old_id),
            Err(StoreError::Locked)
        ));
        assert_eq!(bio.key_count(), 0, "aborted commit must delete newly wrapped key");
        s.unlock(pass).unwrap();
        assert_eq!(s.all_days().unwrap()[0].notes, "intact");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn biometric_unlock_enforces_snapshot_checks_unconfirmed_pairings_and_throttle_rules() {
        let dir = unique_dir("bio-checks");
        let bio = FakeBiometrics::new(menstrual_core::security::BiometricKind::Fingerprint);
        let pass = b"correct horse";
        let mut s = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        s.upsert(noted_on(ymd(2026, 12, 5), "guarded")).unwrap();
        s.setup_lock(pass).unwrap();
        enable_bio_on(&mut s).unwrap();

        // Plant an unconfirmed pairing in the encrypted snapshot before locking.
        let fake_peer = PairedDeviceRecord {
            id: DeviceIdentity::from_secret([9u8; 32], "other").id,
            name: "Unfinished".into(),
            k_pair: [7u8; 32],
            confirmed: false,
        };
        s.add_pending_pairing(fake_peer).unwrap();
        // Simulate crash (reopen from disk without Store::lock rolling back).
        drop(s);

        let mut locked = Store::open_with_backends(&dir, None, Some(Arc::new(bio.clone()))).unwrap();
        assert!(locked.is_locked());

        // 1. Trigger a wrong passphrase attempt so persisted delay is active.
        assert!(matches!(
            locked.unlock(b"wrong horse"),
            Err(StoreError::Security(SecurityError::WrongPin))
        ));
        let meta_after_wrong = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta_after_wrong.fail_count, 1);
        assert!(meta_after_wrong.next_allowed_at > 0);

        // 2. Biometric cancel / failure must NOT increment fail_count and must NOT clear delay.
        bio.fail_next_unwrap(menstrual_core::security::BiometricError::Cancelled);
        let (backend, rec) = locked.biometric_unlock_prep().unwrap();
        assert_eq!(
            backend.unwrap(&rec.id, &rec.sealed, &dummy_prompt()).err(),
            Some(menstrual_core::security::BiometricError::Cancelled)
        );
        let meta_after_cancel = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta_after_cancel.fail_count, 1);
        assert_eq!(
            meta_after_cancel.next_allowed_at,
            meta_after_wrong.next_allowed_at
        );

        // 3. Biometric unlock succeeds -> drops unconfirmed pairing AND clears passphrase throttle!
        unlock_bio_on(&mut locked).unwrap();
        assert!(locked.paired_devices().unwrap().is_empty());
        assert_eq!(locked.all_days().unwrap()[0].notes, "guarded");
        let meta_after_ok = KeyMeta::load(&dir).unwrap().unwrap();
        assert_eq!(meta_after_ok.fail_count, 0);
        assert_eq!(meta_after_ok.next_allowed_at, 0);

        // 4. Planted readable snapshot next to lock MUST be refused by biometric unlock too.
        let saved_enc = std::fs::read(dir.join("svea.loro")).unwrap();
        let other = unique_dir("bio-plain-src");
        let mut plain_store = Store::open(&other).unwrap();
        plain_store.upsert(noted_on(ymd(2026, 12, 6), "planted")).unwrap();
        drop(plain_store);
        locked.lock().unwrap();
        std::fs::copy(other.join("svea.loro"), dir.join("svea.loro")).unwrap();
        let (backend, rec) = locked.biometric_unlock_prep().unwrap();
        let mek = backend.unwrap(&rec.id, &rec.sealed, &dummy_prompt()).unwrap();
        assert!(matches!(
            locked.complete_biometric_unlock(mek),
            Err(StoreError::EntriesUnreadable)
        ));
        assert!(locked.is_locked());

        // 5. Missing entries file -> EntriesMissing without modifying anything.
        std::fs::remove_file(dir.join("svea.loro")).unwrap();
        let (backend, rec) = locked.biometric_unlock_prep().unwrap();
        let mek = backend.unwrap(&rec.id, &rec.sealed, &dummy_prompt()).unwrap();
        assert!(matches!(
            locked.complete_biometric_unlock(mek),
            Err(StoreError::EntriesMissing)
        ));
        assert!(!dir.join("svea.loro").exists());

        // 6. Restore encrypted snapshot, simulate unfinished rotation (`svea.loro.new` present) ->
        //    biometric unlock refuses and requires passphrase.
        std::fs::write(dir.join("svea.loro"), &saved_enc).unwrap();
        std::fs::write(dir.join(SNAPSHOT_STAGING), b"staged").unwrap();
        assert!(matches!(
            locked.biometric_unlock_prep(),
            Err(BiometricUnlockPrepError::NeedsPassphrase)
        ));
        let _ = std::fs::remove_file(dir.join(SNAPSHOT_STAGING));

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }
}
