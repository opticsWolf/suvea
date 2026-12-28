//! P2P sync runtime for the Dioxus app.
//!
//! The runtime owns the permanent authenticated iroh [`SyncNode`] and the
//! one-time pairing tasks on a background thread. It only runs a network
//! endpoint while the app is unlocked, not in demo mode, sync is enabled (or
//! a manual "Sync now" was requested), and there is at least one confirmed
//! paired device or an active pairing screen (`docs/09-security.md` §2.3).
//!
//! Device state (permanent key, name, paired devices and their `K_pair` and
//! last-sync stamps) lives inside the encrypted `svea.loro` container through
//! [`StoreSync`]; exchange snapshots are entries only and never carry
//! device state. No code, key, endpoint id, device name or entry is logged.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dioxus::prelude::{SyncSignal, WritableExt};
use menstrual_core::model::DayLog;
use menstrual_sync::{
    enter_code, normalize_code, parse_qr_payload, DeviceIdentity, EndpointAddr, EndpointId,
    Error as SyncError, PairedDeviceRecord, PairingError, PairingHost, PairingOptions,
    SnapshotStore, SyncNode, SyncStore, MAX_FAILED_PROOFS, PAIRING_CONNECT_TIMEOUT,
    PAIRING_IO_TIMEOUT, PAIRING_TTL, QR_PREFIX,
};
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::store::{PairedDeviceInfo, Store, StoreError, ViewGate};

/// Delay before the first automatic exchange after the endpoint becomes ready.
pub const INITIAL_SYNC_DELAY: Duration = Duration::from_millis(400);
/// Local entry changes are debounced so a burst of edits becomes one round.
pub const LOCAL_CHANGE_DEBOUNCE: Duration = Duration::from_secs(3);
/// First retry delay for an unreachable paired device; doubles per failure.
pub const RETRY_BASE: Duration = Duration::from_secs(5);
/// Maximum delay between retries.
pub const RETRY_MAX: Duration = Duration::from_secs(300);

/// Exponential retry delay: 5s, 10s, 20s, … capped at 5 minutes.
pub fn retry_delay(attempts: u32) -> Duration {
    let shift = attempts.saturating_sub(1).min(8);
    let secs = (RETRY_BASE.as_secs().saturating_mul(1u64 << shift)).min(RETRY_MAX.as_secs());
    Duration::from_secs(secs)
}

/// Whether the permanent node may run in the given state. With no confirmed
/// paired device and no open pairing screen the app opens no network
/// connection.
pub fn should_run_node(
    paused: bool,
    sync_enabled: bool,
    manual_sync: bool,
    has_pairs: bool,
    pairing_active: bool,
) -> bool {
    !paused && (has_pairs || pairing_active) && (sync_enabled || manual_sync)
}

/// Whether a running permanent node's identity has become stale (e.g. after
/// "Delete all data" generated a fresh device key).
pub fn node_identity_stale(
    running_id: Option<EndpointId>,
    store_id: Option<EndpointId>,
) -> bool {
    match (running_id, store_id) {
        (Some(running), Some(current)) => running != current,
        (Some(_), None) => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Pure time-driven sync scheduler (unit-tested over simulated timelines)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct PeerDue {
    not_before: Instant,
    attempts: u32,
    generation: u64,
}

/// Decides which paired devices are due for a sync at a given [`Instant`].
///
/// A peer is due **only** when explicitly scheduled by:
/// - startup / unlock / enabling sync / completing pairing,
/// - a settled local change (debounced by [`LOCAL_CHANGE_DEBOUNCE`]),
/// - a remote import that brought **new** entries (forwards once to all *other*
///   confirmed peers, never bouncing back to the sender),
/// - a failed attempt whose exponential backoff has elapsed, or
/// - a manual "Sync now".
///
/// Once a peer succeeds (and no newer trigger arrived while the round was in
/// flight), it is removed from `pending` and stays completely idle until one
/// of those events happens again.
#[derive(Debug, Default)]
pub struct SyncScheduler {
    pending: HashMap<EndpointId, PeerDue>,
    in_flight: HashMap<EndpointId, u64>,
    generation: u64,
    /// Set when a local change happened while the node was stopped/starting so
    /// the change is never lost once the node becomes ready.
    deferred_local_at: Option<Instant>,
}

impl SyncScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    fn next_gen(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Schedule all confirmed peers at `at` (startup, unlock, enabling sync).
    /// Resets backoff and folds in any local change deferred while stopped.
    pub fn schedule_all(&mut self, peers: &[EndpointId], at: Instant) {
        let target = match self.deferred_local_at.take() {
            Some(deferred) => at.max(deferred),
            None => at,
        };
        let generation = self.next_gen();
        for &id in peers {
            self.pending.insert(
                id,
                PeerDue {
                    not_before: target,
                    attempts: 0,
                    generation,
                },
            );
        }
    }

    /// Schedule one peer (e.g. first sync right after pairing).
    pub fn schedule_peer(&mut self, id: EndpointId, at: Instant) {
        let generation = self.next_gen();
        self.pending.insert(
            id,
            PeerDue {
                not_before: at,
                attempts: 0,
                generation,
            },
        );
    }

    /// Record a local entry change at `now`. Debounces rapid edits by
    /// [`LOCAL_CHANGE_DEBOUNCE`]. Never loses changes made during a running
    /// round or while the node is starting/stopped.
    pub fn on_local_change(&mut self, peers: &[EndpointId], now: Instant, node_ready: bool) {
        let target = now + LOCAL_CHANGE_DEBOUNCE;
        if !node_ready {
            self.deferred_local_at = Some(target);
        }
        let generation = self.next_gen();
        for &id in peers {
            match self.pending.get_mut(&id) {
                Some(entry) if entry.attempts > 0 => {
                    // Keep existing retry backoff for an unreachable peer,
                    // while bumping generation so a concurrent round won't drop it.
                    entry.generation = generation;
                }
                _ => {
                    self.pending.insert(
                        id,
                        PeerDue {
                            not_before: target,
                            attempts: 0,
                            generation,
                        },
                    );
                }
            }
        }
    }

    /// Flush any local change deferred while the node was stopped/starting.
    pub fn on_node_ready(&mut self, peers: &[EndpointId], now: Instant) {
        let at = now + INITIAL_SYNC_DELAY;
        self.schedule_all(peers, at);
    }

    /// Forward newly imported entries once to every confirmed peer other than
    /// `source` (A → B → C), never bouncing back to `source`.
    pub fn on_remote_import(&mut self, source: EndpointId, peers: &[EndpointId], now: Instant) {
        let target = now + INITIAL_SYNC_DELAY;
        let generation = self.next_gen();
        for &id in peers {
            if id == source {
                continue;
            }
            match self.pending.get_mut(&id) {
                Some(entry) if entry.attempts > 0 => {
                    entry.generation = generation;
                }
                _ => {
                    self.pending.insert(
                        id,
                        PeerDue {
                            not_before: target,
                            attempts: 0,
                            generation,
                        },
                    );
                }
            }
        }
    }

    /// Manual "Sync now": every confirmed peer is due immediately with zero
    /// backoff.
    pub fn schedule_sync_now(&mut self, peers: &[EndpointId], now: Instant) {
        self.deferred_local_at = None;
        let generation = self.next_gen();
        for &id in peers {
            self.pending.insert(
                id,
                PeerDue {
                    not_before: now,
                    attempts: 0,
                    generation,
                },
            );
        }
    }

    /// Return confirmed peers whose scheduled time has arrived and mark them
    /// in-flight. Peers with no pending reason are **never** returned.
    pub fn take_due(&mut self, confirmed_peers: &[EndpointId], now: Instant) -> Vec<EndpointId> {
        self.pending.retain(|id, _| confirmed_peers.contains(id));
        let mut due = Vec::new();
        for &id in confirmed_peers {
            if self.in_flight.contains_key(&id) {
                continue;
            }
            if let Some(entry) = self.pending.get(&id) {
                if now >= entry.not_before {
                    self.in_flight.insert(id, entry.generation);
                    due.push(id);
                }
            }
        }
        due
    }

    /// Record the outcome of a finished round.
    ///
    /// On success, the peer becomes idle **unless** a newer local change,
    /// remote import, or "Sync now" arrived while the round was running.
    /// On failure, exponential backoff schedules the next retry.
    pub fn on_round_done(
        &mut self,
        results: &[(EndpointId, bool)],
        confirmed_peers: &[EndpointId],
        now: Instant,
    ) {
        for &(id, ok) in results {
            let started_gen = self.in_flight.remove(&id);
            if !confirmed_peers.contains(&id) {
                self.pending.remove(&id);
                continue;
            }
            if ok {
                let newer_trigger = match (self.pending.get(&id), started_gen) {
                    (Some(entry), Some(sgen)) => entry.generation != sgen,
                    _ => false,
                };
                if newer_trigger {
                    if let Some(entry) = self.pending.get_mut(&id) {
                        entry.attempts = 0;
                    }
                } else {
                    self.pending.remove(&id);
                }
            } else {
                let prev_attempts = self.pending.get(&id).map_or(0, |e| e.attempts);
                let attempts = prev_attempts.saturating_add(1);
                let generation = match self.pending.get(&id) {
                    Some(e) => e.generation,
                    None => self.next_gen(),
                };
                self.pending.insert(
                    id,
                    PeerDue {
                        not_before: now + retry_delay(attempts),
                        attempts,
                        generation,
                    },
                );
            }
        }
    }

    /// Drop in-flight markers when the node stops (keeping deferred local
    /// changes so they still sync when the node starts again).
    pub fn on_node_stopped(&mut self) {
        self.in_flight.clear();
        self.pending.clear();
    }

    pub fn remove_peer(&mut self, id: EndpointId) {
        self.pending.remove(&id);
        self.in_flight.remove(&id);
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.in_flight.clear();
        self.deferred_local_at = None;
    }

    pub fn is_retrying(&self, id: &EndpointId) -> bool {
        self.pending.get(id).is_some_and(|e| e.attempts > 0)
    }
}

/// Stable message for a store failure used internally by the transport; it
/// never carries secrets, ids or entry data.
fn store_key(err: &StoreError) -> String {
    match err {
        StoreError::Locked => "locked",
        StoreError::DemoMode => "demo",
        StoreError::PairingMissing => "pairing_missing",
        StoreError::Container(_) => "container",
        StoreError::Security(_) => "security",
        StoreError::EntriesUnreadable => "unreadable",
        StoreError::EntriesMissing => "missing",
        _ => "store_error",
    }
    .to_string()
}

fn store_err_to_sync(err: StoreError) -> SyncError {
    match err {
        StoreError::Locked | StoreError::DemoMode | StoreError::PairingMissing => {
            SyncError::Refused
        }
        other => SyncError::Store(store_key(&other)),
    }
}

fn default_pairing_options() -> PairingOptions {
    PairingOptions {
        ttl: PAIRING_TTL,
        io_timeout: PAIRING_IO_TIMEOUT,
        connect_timeout: PAIRING_CONNECT_TIMEOUT,
        max_failed_proofs: MAX_FAILED_PROOFS,
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_pair_input(input: &str) -> Result<Zeroizing<String>, PairingError> {
    let trimmed = input.trim();
    let normalized = if trimmed
        .get(..QR_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(QR_PREFIX))
    {
        parse_qr_payload(trimmed)?
    } else {
        normalize_code(trimmed)?
    };
    Ok(Zeroizing::new(normalized))
}

// ---------------------------------------------------------------------------
// StoreSync: Store behind the sync crate traits
// ---------------------------------------------------------------------------

/// A [`SnapshotStore`] + [`SyncStore`] view over the app store. The node and
/// pairing tasks call this from the background runtime; one store lock covers
/// each exported snapshot, authorized import, or device-state mutation.
pub struct StoreSync {
    store: Arc<StdMutex<Store>>,
    on_import: Option<Arc<dyn Fn(Option<EndpointId>) + Send + Sync>>,
    on_synced: Option<Arc<dyn Fn(EndpointId) + Send + Sync>>,
}

impl StoreSync {
    #[cfg(test)]
    pub fn new(store: Arc<StdMutex<Store>>) -> Self {
        Self {
            store,
            on_import: None,
            on_synced: None,
        }
    }

    /// Run `on_import` after every incoming import that actually brought new
    /// entries, and `on_synced` after every authenticated exchange completes
    /// (both initiating and accepting sides).
    pub fn with_callbacks(
        store: Arc<StdMutex<Store>>,
        on_import: impl Fn(Option<EndpointId>) + Send + Sync + 'static,
        on_synced: impl Fn(EndpointId) + Send + Sync + 'static,
    ) -> Self {
        Self {
            store,
            on_import: Some(Arc::new(on_import)),
            on_synced: Some(Arc::new(on_synced)),
        }
    }

    #[cfg(test)]
    pub fn with_on_import(
        store: Arc<StdMutex<Store>>,
        on_import: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            store,
            on_import: Some(Arc::new(move |_| on_import())),
            on_synced: None,
        }
    }

    pub fn change_counter(&self) -> u64 {
        self.store
            .lock()
            .map(|g| g.change_counter())
            .unwrap_or(0)
    }

    /// Only **confirmed** pairings keep the network on; a hidden unconfirmed
    /// pairing never counts.
    pub fn has_any_pairings(&self) -> bool {
        self.paired_infos().iter().any(|p| p.confirmed)
    }

    pub fn confirmed_peer_ids(&self) -> Vec<EndpointId> {
        self.paired_infos()
            .into_iter()
            .filter(|p| p.confirmed)
            .map(|p| p.id)
            .collect()
    }

    pub fn paired_infos(&self) -> Vec<PairedDeviceInfo> {
        self.store
            .lock()
            .ok()
            .and_then(|g| g.paired_device_infos().ok())
            .unwrap_or_default()
    }

    pub fn latest_last_sync(&self) -> Option<String> {
        self.paired_infos()
            .into_iter()
            .filter(|p| p.confirmed)
            .filter_map(|p| p.last_sync)
            .max()
    }

    pub fn current_identity_id(&self) -> Option<EndpointId> {
        self.store
            .lock()
            .ok()
            .and_then(|g| g.device_identity().ok())
            .map(|id| id.id)
    }
}

impl SnapshotStore for StoreSync {
    fn export_snapshot(&self) -> Result<Vec<u8>, String> {
        let guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard.export_snapshot().map_err(|e| store_key(&e))
    }

    fn import_snapshot(&self, bytes: &[u8]) -> Result<(), String> {
        {
            let mut guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
            guard.import_snapshot(bytes).map_err(|e| store_key(&e))?;
        }
        if let Some(on_import) = &self.on_import {
            on_import(None);
        }
        Ok(())
    }
}

impl SyncStore for StoreSync {
    fn device_identity(&self) -> Result<DeviceIdentity, String> {
        let guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard.device_identity().map_err(|e| store_key(&e))
    }

    fn paired_devices(&self) -> Result<Vec<PairedDeviceRecord>, String> {
        let guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard.paired_devices().map_err(|e| store_key(&e))
    }

    fn add_pending_pairing(&self, peer: PairedDeviceRecord) -> Result<(), String> {
        let mut guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard.add_pending_pairing(peer).map_err(|e| store_key(&e))
    }

    fn set_pairing_confirmed(&self, id: EndpointId, confirmed: bool) -> Result<(), String> {
        let mut guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard
            .set_pairing_confirmed(id, confirmed)
            .map_err(|e| store_key(&e))
    }

    fn commit_pairing(&self, id: EndpointId) {
        if let Ok(mut guard) = self.store.lock() {
            guard.commit_pairing(id);
        }
    }

    fn rollback_pairing(&self, id: EndpointId) -> Result<(), String> {
        let mut guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard.rollback_pairing(id).map_err(|e| store_key(&e))
    }

    fn remove_pairing(&self, id: EndpointId) -> Result<(), String> {
        let mut guard = self.store.lock().map_err(|_| "store_lock".to_string())?;
        guard.remove_pairing(id).map_err(|e| store_key(&e))
    }

    fn import_authorized_snapshot(
        &self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
        bytes: &[u8],
    ) -> Result<bool, SyncError> {
        let changed = {
            let mut guard = self
                .store
                .lock()
                .map_err(|_| SyncError::Store("store_lock".into()))?;
            guard
                .import_authorized_snapshot(remote_id, k_pair, bytes)
                .map_err(store_err_to_sync)?
        };
        if changed {
            if let Some(on_import) = &self.on_import {
                on_import(Some(remote_id));
            }
        }
        Ok(changed)
    }

    fn mark_synced_authorized(
        &self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
    ) -> Result<(), SyncError> {
        let timestamp = chrono::Utc::now().format("%Y-%m-%d %H:%M").to_string();
        {
            let mut guard = self
                .store
                .lock()
                .map_err(|_| SyncError::Store("store_lock".into()))?;
            guard
                .mark_synced_authorized(remote_id, k_pair, &timestamp)
                .map_err(store_err_to_sync)?;
        }
        if let Some(on_synced) = &self.on_synced {
            on_synced(remote_id);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// View-facing state
// ---------------------------------------------------------------------------

/// Status the runtime publishes for the Devices panel. Unreachable peers are
/// represented by [`SyncStatus::LastSynced`] (rendered as "Last synced …"),
/// never as an error; only a failed endpoint start reports a stable error key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncStatus {
    /// Sync is switched off.
    Off,
    /// Nothing to show (no paired devices yet, or paused).
    Idle,
    /// An exchange with the named peer is in flight.
    Syncing { peer: String },
    /// Last successful sync (or the last successful sync before a retry).
    LastSynced { at: Option<String> },
    /// The permanent node could not start; retried in the background.
    StartFailed { key: &'static str },
}

/// State of the one-time pairing screen. Codes are shown only while the
/// screen is open, wrapped in [`Zeroizing`], and never written to disk or logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingUiState {
    Idle,
    PreparingCode,
    ShowCode {
        code: Zeroizing<String>,
        expires_at_unix: u64,
        remaining_secs: u64,
    },
    Connecting,
    Success { name: String },
    Expired,
    Failed { key: &'static str },
}

// ---------------------------------------------------------------------------
// Commands, events and handle
// ---------------------------------------------------------------------------

enum Command {
    SetPaused(bool),
    SetSyncEnabled(bool),
    StartShowCode,
    SubmitCode(Zeroizing<String>),
    CancelPairing,
    SyncNow,
    PeerRemoved(EndpointId),
    ResetIdentity,
    Shutdown,
}

struct PeerSyncResult {
    id: EndpointId,
    ok: bool,
    key: &'static str,
}

enum Event {
    NodeStarted {
        generation: u64,
        identity_id: Option<EndpointId>,
        result: Result<Arc<SyncNode>, SyncError>,
    },
    HostReady {
        attempt: u64,
        code: Zeroizing<String>,
        expires_at_unix: u64,
    },
    HostDone {
        attempt: u64,
        result: Result<menstrual_sync::PairedPeer, PairingError>,
    },
    GuestDone {
        attempt: u64,
        result: Result<menstrual_sync::PairedPeer, PairingError>,
    },
    SyncDone {
        generation: u64,
        results: Vec<PeerSyncResult>,
    },
    RemoteImport {
        from: EndpointId,
    },
    PeerSynced,
}

#[derive(Default)]
struct CancelSlot {
    attempt: u64,
    tx: Option<watch::Sender<bool>>,
}

/// Synchronous handle the UI thread uses to control the background runtime.
pub struct SyncHandle {
    cmd_tx: UnboundedSender<Command>,
    paused: Arc<AtomicBool>,
    cancel_slot: Arc<StdMutex<CancelSlot>>,
    _thread: std::thread::JoinHandle<()>,
}

impl SyncHandle {
    /// Pause/resume all network work (lock screen and demo mode).
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if paused {
            self.cancel_pairing();
        }
        let _ = self.cmd_tx.send(Command::SetPaused(paused));
    }

    /// Persist/toggle the automatic sync switch.
    pub fn set_sync_enabled(&self, enabled: bool) {
        let _ = self.cmd_tx.send(Command::SetSyncEnabled(enabled));
    }

    /// Open "Show code": start a fresh one-time host endpoint/code.
    pub fn start_show_code(&self) {
        let _ = self.cmd_tx.send(Command::StartShowCode);
    }

    /// Enter code or a scanned/typed QR payload on the "Enter code" side.
    pub fn submit_code(&self, input: &str) {
        let _ = self
            .cmd_tx
            .send(Command::SubmitCode(Zeroizing::new(input.to_string())));
    }

    /// Close/cancel the pairing screen. Stops the host/guest immediately.
    pub fn cancel_pairing(&self) {
        if let Ok(mut slot) = self.cancel_slot.lock() {
            if let Some(tx) = slot.tx.take() {
                let _ = tx.send(true);
            }
        }
        let _ = self.cmd_tx.send(Command::CancelPairing);
    }

    /// Sync with every confirmed paired device now (ignores and resets retry
    /// backoff).
    pub fn sync_now(&self) {
        let _ = self.cmd_tx.send(Command::SyncNow);
    }

    /// Notify the runtime that a paired device was removed from the store so
    /// it drops retries and stops the node if no paired devices remain.
    pub fn notify_device_removed(&self, id: EndpointId) {
        let _ = self.cmd_tx.send(Command::PeerRemoved(id));
    }

    /// Stop the running node, cancel pairing and running syncs after
    /// "Delete all data" replaced the device key; a future pairing will start
    /// a fresh node with the new key.
    pub fn reset_after_delete_all(&self) {
        if let Ok(mut slot) = self.cancel_slot.lock() {
            if let Some(tx) = slot.tx.take() {
                let _ = tx.send(true);
            }
        }
        let _ = self.cmd_tx.send(Command::ResetIdentity);
    }

    /// Shut the runtime down.
    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(Command::Shutdown);
    }
}

impl Drop for SyncHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Read the freshly rebuilt day list under the store lock.
fn read_view_days(store: &StdMutex<Store>) -> Vec<DayLog> {
    match store.lock() {
        Ok(g) => g.all_days().unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

fn view_gate_of(store: &StdMutex<Store>) -> Arc<StdMutex<ViewGate>> {
    match store.lock() {
        Ok(g) => g.view_gate_handle(),
        Err(_) => Arc::new(StdMutex::new(ViewGate::new(true))),
    }
}

fn refresh_days_signal(
    store: &StdMutex<Store>,
    gate: &Arc<StdMutex<ViewGate>>,
    days: &mut SyncSignal<Vec<DayLog>>,
) {
    let fresh = read_view_days(store);
    let gate = match gate.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if gate.is_locked() {
        return;
    }
    *days.write() = fresh;
}

/// Start the sync runtime on a dedicated background thread.
pub fn spawn(
    store: Arc<StdMutex<Store>>,
    status: SyncSignal<SyncStatus>,
    days: SyncSignal<Vec<DayLog>>,
    peers_version: SyncSignal<u64>,
    pairing_signal: SyncSignal<PairingUiState>,
    initial_paused: bool,
    initial_sync_enabled: bool,
) -> SyncHandle {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<Command>();
    let (event_tx, event_rx) = mpsc::unbounded_channel::<Event>();
    let paused = Arc::new(AtomicBool::new(initial_paused));
    let cancel_slot = Arc::new(StdMutex::new(CancelSlot::default()));

    let thread_paused = paused.clone();
    let thread_cancel_slot = cancel_slot.clone();
    let thread = std::thread::Builder::new()
        .name("suvea-sync".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("Süvea: could not build the sync runtime");
            runtime.block_on(async move {
                let gate = view_gate_of(&store);
                let on_import_store = store.clone();
                let on_import_gate = gate.clone();
                let on_import_days = days;
                let import_tx = event_tx.clone();
                let synced_tx = event_tx.clone();
                let node_store: Arc<StoreSync> = Arc::new(StoreSync::with_callbacks(
                    store.clone(),
                    move |from| {
                        let mut d = on_import_days;
                        refresh_days_signal(&on_import_store, &on_import_gate, &mut d);
                        if let Some(peer_id) = from {
                            let _ = import_tx.send(Event::RemoteImport { from: peer_id });
                        }
                    },
                    move |_peer_id| {
                        let _ = synced_tx.send(Event::PeerSynced);
                    },
                ));
                let mut rt = Runtime::new(
                    node_store,
                    status,
                    peers_version,
                    pairing_signal,
                    cmd_rx,
                    event_tx,
                    event_rx,
                    thread_paused,
                    thread_cancel_slot,
                    initial_paused,
                    initial_sync_enabled,
                );
                rt.run().await;
            });
        })
        .expect("Süvea: could not start the sync thread");

    SyncHandle {
        cmd_tx,
        paused,
        cancel_slot,
        _thread: thread,
    }
}

// ---------------------------------------------------------------------------
// Runtime state machine
// ---------------------------------------------------------------------------

struct Runtime {
    store: Arc<StoreSync>,
    status: SyncSignal<SyncStatus>,
    status_value: SyncStatus,
    peers_version: SyncSignal<u64>,
    pairing_signal: SyncSignal<PairingUiState>,
    pairing_state: PairingUiState,
    cmd_rx: mpsc::UnboundedReceiver<Command>,
    tx: UnboundedSender<Event>,
    rx: mpsc::UnboundedReceiver<Event>,
    paused_flag: Arc<AtomicBool>,
    cancel_slot: Arc<StdMutex<CancelSlot>>,
    paused: bool,
    sync_enabled: bool,
    manual_sync: bool,
    node: Option<Arc<SyncNode>>,
    node_identity_id: Option<EndpointId>,
    node_generation: u64,
    starting_generation: Option<u64>,
    start_retry_at: Option<Instant>,
    sync_round_running: bool,
    round_task: Option<tokio::task::JoinHandle<()>>,
    pairing_attempt: u64,
    pairing_expires_at: Option<u64>,
    last_change_counter: u64,
    scheduler: SyncScheduler,
}

impl Runtime {
    #[allow(clippy::too_many_arguments)]
    fn new(
        store: Arc<StoreSync>,
        status: SyncSignal<SyncStatus>,
        peers_version: SyncSignal<u64>,
        pairing_signal: SyncSignal<PairingUiState>,
        cmd_rx: mpsc::UnboundedReceiver<Command>,
        tx: UnboundedSender<Event>,
        rx: mpsc::UnboundedReceiver<Event>,
        paused_flag: Arc<AtomicBool>,
        cancel_slot: Arc<StdMutex<CancelSlot>>,
        paused: bool,
        sync_enabled: bool,
    ) -> Self {
        let last_change_counter = store.change_counter();
        Self {
            store,
            status,
            status_value: SyncStatus::Idle,
            peers_version,
            pairing_signal,
            pairing_state: PairingUiState::Idle,
            cmd_rx,
            tx,
            rx,
            paused_flag,
            cancel_slot,
            paused,
            sync_enabled,
            manual_sync: false,
            node: None,
            node_identity_id: None,
            node_generation: 0,
            starting_generation: None,
            start_retry_at: None,
            sync_round_running: false,
            round_task: None,
            pairing_attempt: 0,
            pairing_expires_at: None,
            last_change_counter,
            scheduler: SyncScheduler::new(),
        }
    }

    fn publish_status(&mut self, status: SyncStatus) {
        if self.status_value != status {
            self.status_value = status.clone();
            *self.status.write() = status;
        }
    }

    fn publish_pairing(&mut self, state: PairingUiState) {
        if self.pairing_state != state {
            self.pairing_state = state.clone();
            *self.pairing_signal.write() = state;
        }
    }

    fn bump_peers(&mut self) {
        let mut g = self.peers_version.write();
        *g = g.wrapping_add(1);
    }

    fn pairing_active(&self) -> bool {
        matches!(
            self.pairing_state,
            PairingUiState::PreparingCode
                | PairingUiState::ShowCode { .. }
                | PairingUiState::Connecting
        )
    }

    fn cancel_watch(&mut self) {
        if let Ok(mut slot) = self.cancel_slot.lock() {
            if let Some(tx) = slot.tx.take() {
                let _ = tx.send(true);
            }
        }
    }

    fn clear_pairing(&mut self) {
        self.cancel_watch();
        self.pairing_attempt = self.pairing_attempt.wrapping_add(1);
        self.pairing_expires_at = None;
        if let Ok(mut slot) = self.cancel_slot.lock() {
            slot.tx = None;
        }
        self.publish_pairing(PairingUiState::Idle);
    }

    fn new_cancel_channel(&mut self) -> (u64, watch::Receiver<bool>) {
        self.cancel_watch();
        self.pairing_attempt = self.pairing_attempt.wrapping_add(1);
        let attempt = self.pairing_attempt;
        let (tx, rx) = watch::channel(false);
        if let Ok(mut slot) = self.cancel_slot.lock() {
            slot.attempt = attempt;
            slot.tx = Some(tx);
        }
        (attempt, rx)
    }

    fn clear_cancel_channel(&mut self, attempt: u64) {
        if let Ok(mut slot) = self.cancel_slot.lock() {
            if slot.attempt == attempt {
                slot.tx = None;
            }
        }
    }

    async fn run(&mut self) {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        self.reconcile_node();
        loop {
            tokio::select! {
                cmd = self.cmd_rx.recv() => match cmd {
                    Some(cmd) => {
                        if !self.handle_command(cmd) {
                            break;
                        }
                    }
                    None => break,
                },
                ev = self.rx.recv() => {
                    if let Some(ev) = ev {
                        self.handle_event(ev);
                    }
                }
                _ = ticker.tick() => {
                    self.on_tick();
                }
            }
        }
        self.shutdown().await;
    }

    async fn shutdown(&mut self) {
        self.cancel_watch();
        if let Ok(mut slot) = self.cancel_slot.lock() {
            slot.tx = None;
        }
        if let Some(task) = self.round_task.take() {
            task.abort();
        }
        if let Some(node) = self.node.take() {
            node.shutdown().await;
        }
        self.node_identity_id = None;
        self.starting_generation = None;
    }

    /// Returns false when the runtime should stop.
    fn handle_command(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::Shutdown => return false,
            Command::SetPaused(paused) => {
                if self.paused != paused {
                    self.paused = paused;
                    self.paused_flag.store(paused, Ordering::SeqCst);
                    if paused {
                        self.clear_pairing();
                    } else {
                        self.start_retry_at = None;
                    }
                    self.reconcile_node();
                    if !paused && self.node.is_some() {
                        let peers = self.store.confirmed_peer_ids();
                        self.scheduler.on_node_ready(&peers, Instant::now());
                    }
                }
            }
            Command::SetSyncEnabled(enabled) => {
                if self.sync_enabled != enabled {
                    self.sync_enabled = enabled;
                    if !enabled {
                        self.manual_sync = false;
                    }
                    self.reconcile_node();
                    if enabled && self.node.is_some() {
                        let peers = self.store.confirmed_peer_ids();
                        self.scheduler.on_node_ready(&peers, Instant::now());
                    }
                    self.publish_idle_if_stopped();
                }
            }
            Command::StartShowCode => {
                if self.paused {
                    return true;
                }
                self.cancel_watch();
                self.pairing_expires_at = None;
                self.publish_pairing(PairingUiState::PreparingCode);
                let (attempt, cancel_rx) = self.new_cancel_channel();
                let store: Arc<dyn SyncStore> = self.store.clone();
                let tx = self.tx.clone();
                let options = default_pairing_options();
                tokio::spawn(async move {
                    let start = {
                        let mut cancel_start = cancel_rx.clone();
                        tokio::select! {
                            r = PairingHost::start(store, options) => r,
                            _ = wait_cancelled(&mut cancel_start) => Err(PairingError::Cancelled),
                        }
                    };
                    match start {
                        Ok(host) => {
                            let code = Zeroizing::new(host.code().to_string());
                            let expires_at_unix = host.expires_at_unix();
                            if tx
                                .send(Event::HostReady {
                                    attempt,
                                    code,
                                    expires_at_unix,
                                })
                                .is_err()
                            {
                                return;
                            }
                            let result = host.wait(cancel_rx).await;
                            let _ = tx.send(Event::HostDone { attempt, result });
                        }
                        Err(e) => {
                            let _ = tx.send(Event::HostDone {
                                attempt,
                                result: Err(e),
                            });
                        }
                    }
                });
                self.reconcile_node();
            }
            Command::SubmitCode(input) => {
                if self.paused {
                    return true;
                }
                self.cancel_watch();
                match parse_pair_input(&input) {
                    Err(e) => {
                        self.pairing_attempt = self.pairing_attempt.wrapping_add(1);
                        if let Ok(mut slot) = self.cancel_slot.lock() {
                            slot.tx = None;
                        }
                        self.pairing_expires_at = None;
                        self.publish_pairing(PairingUiState::Failed { key: e.key() });
                        self.reconcile_node();
                    }
                    Ok(code) => {
                        self.pairing_expires_at = None;
                        self.publish_pairing(PairingUiState::Connecting);
                        let (attempt, cancel_rx) = self.new_cancel_channel();
                        let store: Arc<dyn SyncStore> = self.store.clone();
                        let tx = self.tx.clone();
                        let options = default_pairing_options();
                        tokio::spawn(async move {
                            let result = enter_code(store, &code, options, cancel_rx).await;
                            let _ = tx.send(Event::GuestDone { attempt, result });
                        });
                        self.reconcile_node();
                    }
                }
            }
            Command::CancelPairing => {
                self.clear_pairing();
                self.reconcile_node();
            }
            Command::SyncNow => {
                let peers = self.store.confirmed_peer_ids();
                if self.paused || peers.is_empty() {
                    self.publish_idle_if_stopped();
                    return true;
                }
                if !self.sync_enabled {
                    self.manual_sync = true;
                }
                self.scheduler.schedule_sync_now(&peers, Instant::now());
                if self.node.is_some() {
                    self.maybe_trigger_sync();
                } else {
                    self.reconcile_node();
                }
            }
            Command::PeerRemoved(id) => {
                self.scheduler.remove_peer(id);
                self.bump_peers();
                tracing::info!("paired device removed");
                self.reconcile_node();
                self.publish_idle_if_stopped();
            }
            Command::ResetIdentity => {
                self.clear_pairing();
                self.stop_node();
                self.scheduler.clear();
                self.start_retry_at = None;
                self.last_change_counter = self.store.change_counter();
                self.bump_peers();
                self.reconcile_node();
                self.publish_idle_if_stopped();
            }
        }
        true
    }

    fn publish_idle_if_stopped(&mut self) {
        if self.node.is_none() && self.starting_generation.is_none() && !self.paused {
            if !self.sync_enabled {
                self.publish_status(SyncStatus::Off);
            } else {
                self.publish_status(SyncStatus::Idle);
            }
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::NodeStarted {
                generation,
                identity_id,
                result,
            } => {
                if self.starting_generation != Some(generation) {
                    if let Ok(node) = result {
                        tokio::spawn(async move {
                            node.shutdown().await;
                        });
                    }
                    return;
                }
                self.starting_generation = None;
                match result {
                    Ok(node) => {
                        // Guard against a delete-all that changed the key while
                        // the node was binding.
                        if node_identity_stale(identity_id, self.store.current_identity_id()) {
                            tokio::spawn(async move {
                                node.shutdown().await;
                            });
                            self.reconcile_node();
                            return;
                        }
                        self.node = Some(node);
                        self.node_identity_id = identity_id;
                        self.start_retry_at = None;
                        let peers = self.store.confirmed_peer_ids();
                        if !peers.is_empty() {
                            let at = self.store.latest_last_sync();
                            self.publish_status(SyncStatus::LastSynced { at });
                            if self.manual_sync {
                                self.scheduler.schedule_sync_now(&peers, Instant::now());
                            } else {
                                self.scheduler.on_node_ready(&peers, Instant::now());
                            }
                            self.maybe_trigger_sync();
                        } else {
                            self.publish_status(SyncStatus::Idle);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error_key = e.key(), "sync endpoint start failed");
                        self.publish_status(SyncStatus::StartFailed { key: e.key() });
                        self.start_retry_at = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
            }
            Event::HostReady {
                attempt,
                code,
                expires_at_unix,
            } => {
                if attempt != self.pairing_attempt
                    || !matches!(self.pairing_state, PairingUiState::PreparingCode)
                {
                    return;
                }
                self.pairing_expires_at = Some(expires_at_unix);
                let remaining_secs = expires_at_unix.saturating_sub(now_unix_secs());
                self.publish_pairing(PairingUiState::ShowCode {
                    code,
                    expires_at_unix,
                    remaining_secs,
                });
            }
            Event::HostDone { attempt, result } => {
                if attempt != self.pairing_attempt {
                    return;
                }
                self.clear_cancel_channel(attempt);
                self.finish_pairing(result);
            }
            Event::GuestDone { attempt, result } => {
                if attempt != self.pairing_attempt {
                    return;
                }
                self.clear_cancel_channel(attempt);
                self.finish_pairing(result);
            }
            Event::SyncDone {
                generation,
                results,
            } => {
                if generation != self.node_generation || !self.sync_round_running {
                    return;
                }
                self.sync_round_running = false;
                self.round_task = None;
                let now = Instant::now();
                let confirmed = self.store.confirmed_peer_ids();
                let mut any_failure = false;
                let mut outcomes = Vec::with_capacity(results.len());
                for r in results {
                    if !r.ok {
                        any_failure = true;
                        if r.key != "refused" {
                            // Only a stable key is logged; never ids/names/data.
                            tracing::debug!(error_key = r.key, "sync attempt failed");
                        }
                    }
                    outcomes.push((r.id, r.ok));
                }
                self.scheduler.on_round_done(&outcomes, &confirmed, now);
                self.bump_peers();
                let at = if any_failure {
                    self.failed_peer_last_sync()
                } else {
                    self.store.latest_last_sync()
                };
                self.publish_status(SyncStatus::LastSynced { at });
                if !self.sync_enabled {
                    self.manual_sync = false;
                    self.reconcile_node();
                    self.publish_idle_if_stopped();
                }
            }
            Event::RemoteImport { from } => {
                let confirmed = self.store.confirmed_peer_ids();
                self.scheduler
                    .on_remote_import(from, &confirmed, Instant::now());
            }
            Event::PeerSynced => {
                self.bump_peers();
                if !self.sync_round_running && self.node.is_some() {
                    let at = self.store.latest_last_sync();
                    self.publish_status(SyncStatus::LastSynced { at });
                }
            }
        }
    }

    fn failed_peer_last_sync(&self) -> Option<String> {
        let infos = self.store.paired_infos();
        infos
            .iter()
            .filter(|p| p.confirmed && self.scheduler.is_retrying(&p.id))
            .filter_map(|p| p.last_sync.clone())
            .max()
            .or_else(|| self.store.latest_last_sync())
    }

    fn finish_pairing(&mut self, result: Result<menstrual_sync::PairedPeer, PairingError>) {
        self.pairing_expires_at = None;
        match result {
            Ok(peer) => {
                self.bump_peers();
                self.publish_pairing(PairingUiState::Success { name: peer.name });
                // First sync with the new device happens right after pairing.
                self.scheduler
                    .schedule_peer(peer.id, Instant::now() + Duration::from_millis(300));
                self.reconcile_node();
                tracing::info!("pairing completed");
            }
            Err(PairingError::Expired) => {
                self.publish_pairing(PairingUiState::Expired);
                self.reconcile_node();
            }
            Err(PairingError::Cancelled) => {
                self.publish_pairing(PairingUiState::Idle);
                self.reconcile_node();
            }
            Err(e) => {
                self.publish_pairing(PairingUiState::Failed { key: e.key() });
                self.reconcile_node();
                tracing::info!(error_key = e.key(), "pairing did not complete");
            }
        }
    }

    fn reconcile_node(&mut self) {
        if node_identity_stale(self.node_identity_id, self.store.current_identity_id()) {
            self.stop_node();
        }
        let has_pairs = self.store.has_any_pairings();
        let pairing_active = self.pairing_active();
        let should = should_run_node(
            self.paused,
            self.sync_enabled,
            self.manual_sync,
            has_pairs,
            pairing_active,
        );
        if !should {
            if self.node.is_some() || self.starting_generation.is_some() {
                self.stop_node();
            }
            if !self.sync_enabled && !self.manual_sync {
                self.publish_status(SyncStatus::Off);
            } else {
                self.publish_status(SyncStatus::Idle);
            }
            return;
        }
        if self.node.is_none() && self.starting_generation.is_none() {
            let now = Instant::now();
            if self.start_retry_at.map_or(true, |at| now >= at) {
                self.start_node();
            }
        }
    }

    fn start_node(&mut self) {
        self.node_generation = self.node_generation.wrapping_add(1);
        let generation = self.node_generation;
        self.starting_generation = Some(generation);
        let store: Arc<dyn SyncStore> = self.store.clone();
        let paused = self.paused_flag.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = SyncNode::start(store, paused).await.map(Arc::new);
            let identity_id = result.as_ref().ok().map(|n| n.peer_id());
            let _ = tx.send(Event::NodeStarted {
                generation,
                identity_id,
                result,
            });
        });
    }

    fn stop_node(&mut self) {
        self.node_generation = self.node_generation.wrapping_add(1);
        self.starting_generation = None;
        if let Some(task) = self.round_task.take() {
            task.abort();
        }
        self.sync_round_running = false;
        if let Some(node) = self.node.take() {
            tokio::spawn(async move {
                node.shutdown().await;
            });
        }
        self.node_identity_id = None;
        self.scheduler.on_node_stopped();
        if !self.sync_enabled {
            self.manual_sync = false;
        }
    }

    fn on_tick(&mut self) {
        // Update the pairing countdown while a code is shown.
        if let PairingUiState::ShowCode {
            code,
            expires_at_unix,
            remaining_secs,
        } = self.pairing_state.clone()
        {
            let remaining = expires_at_unix.saturating_sub(now_unix_secs());
            if remaining != remaining_secs {
                self.publish_pairing(PairingUiState::ShowCode {
                    code,
                    expires_at_unix,
                    remaining_secs: remaining,
                });
            }
        }

        // Always notice local changes even while the node is stopped,
        // starting, or running a round so no edit is ever lost.
        let counter = self.store.change_counter();
        if counter != self.last_change_counter {
            self.last_change_counter = counter;
            let confirmed = self.store.confirmed_peer_ids();
            let node_ready = self.node.is_some() && !self.paused && self.sync_enabled;
            self.scheduler
                .on_local_change(&confirmed, Instant::now(), node_ready);
        }

        self.reconcile_node();
        self.maybe_trigger_sync();
    }

    fn maybe_trigger_sync(&mut self) {
        if self.paused || self.node.is_none() || self.sync_round_running {
            return;
        }
        if !self.sync_enabled && !self.manual_sync {
            return;
        }
        let infos = self.store.paired_infos();
        let confirmed: Vec<EndpointId> = infos
            .iter()
            .filter(|p| p.confirmed)
            .map(|p| p.id)
            .collect();
        if confirmed.is_empty() {
            return;
        }
        let due = self.scheduler.take_due(&confirmed, Instant::now());
        if due.is_empty() {
            return;
        }
        let names: HashMap<EndpointId, String> = infos
            .into_iter()
            .filter(|p| p.confirmed)
            .map(|p| (p.id, p.name))
            .collect();
        let jobs: Vec<(EndpointId, String)> = due
            .into_iter()
            .map(|id| (id, names.get(&id).cloned().unwrap_or_default()))
            .collect();
        self.trigger_sync(jobs);
    }

    fn trigger_sync(&mut self, jobs: Vec<(EndpointId, String)>) {
        if self.sync_round_running || self.paused || jobs.is_empty() {
            return;
        }
        let Some(node) = self.node.clone() else {
            return;
        };
        let first_name = jobs[0].1.clone();
        self.publish_status(SyncStatus::Syncing { peer: first_name });
        self.sync_round_running = true;
        let generation = self.node_generation;
        let tx = self.tx.clone();
        let handle = tokio::spawn(async move {
            let mut results = Vec::with_capacity(jobs.len());
            for (id, _name) in jobs {
                // `exchange_with` calls `mark_synced_authorized` on both
                // sides inside the protocol once the exchange completes.
                let (ok, key) = match node.exchange_with(EndpointAddr::from(id)).await {
                    Ok(_) => (true, "ok"),
                    Err(e) => (false, e.key()),
                };
                results.push(PeerSyncResult { id, ok, key });
            }
            let _ = tx.send(Event::SyncDone {
                generation,
                results,
            });
        });
        self.round_task = Some(handle);
    }
}

async fn wait_cancelled(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    loop {
        if rx.changed().await.is_err() || *rx.borrow() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceState;
    use crate::store::Store;
    use std::time::{SystemTime, UNIX_EPOCH};

    use menstrual_sync::{
        code_input_complete, endpoint_id_from_secret, format_code_input, generate_code, presets,
        qr_payload, PairedDeviceRecord, PairingOptions,
    };

    fn now() -> chrono::NaiveDateTime {
        chrono::Utc::now().naive_utc()
    }

    fn unique_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-sync-ui-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scheduler_stays_idle_for_an_hour_after_successful_sync() {
        let peer_a = endpoint_id_from_secret(&[1u8; 32]);
        let peer_b = endpoint_id_from_secret(&[2u8; 32]);
        let peers = [peer_a, peer_b];
        let t0 = Instant::now();
        let mut sched = SyncScheduler::new();

        // Startup schedules one round after INITIAL_SYNC_DELAY.
        sched.on_node_ready(&peers, t0);
        assert!(sched.take_due(&peers, t0).is_empty());
        let due = sched.take_due(&peers, t0 + INITIAL_SYNC_DELAY);
        assert_eq!(due, vec![peer_a, peer_b]);

        // Round succeeds: both peers become idle.
        let t_done = t0 + Duration::from_secs(1);
        sched.on_round_done(&[(peer_a, true), (peer_b, true)], &peers, t_done);

        // Idle for an entire hour (3600 ticks): zero sync rounds!
        for sec in 1..=3600 {
            let tick = t_done + Duration::from_secs(sec);
            assert!(
                sched.take_due(&peers, tick).is_empty(),
                "unexpected sync while idle at +{sec}s"
            );
        }
    }

    #[test]
    fn scheduler_preserves_local_change_during_running_round_and_while_stopped() {
        let peer_a = endpoint_id_from_secret(&[3u8; 32]);
        let peers = [peer_a];
        let t0 = Instant::now();
        let mut sched = SyncScheduler::new();

        // 1. Local change made while the node is stopped/starting is kept.
        sched.on_local_change(&peers, t0, false);
        sched.on_node_stopped();
        sched.on_node_ready(&peers, t0 + Duration::from_secs(1));
        assert!(
            sched.take_due(&peers, t0 + Duration::from_secs(2)).is_empty(),
            "waits for debounce after deferred local edit"
        );
        assert_eq!(
            sched.take_due(&peers, t0 + LOCAL_CHANGE_DEBOUNCE),
            vec![peer_a]
        );

        // 2. While that round is in flight, the user makes another local edit.
        let t_edit = t0 + Duration::from_secs(4);
        sched.on_local_change(&peers, t_edit, true);
        // The earlier round finishes cleanly: must NOT erase the newer edit!
        sched.on_round_done(&[(peer_a, true)], &peers, t_edit + Duration::from_millis(200));
        assert!(
            sched.take_due(&peers, t_edit + Duration::from_secs(2)).is_empty(),
            "debounces the newer edit"
        );
        assert_eq!(
            sched.take_due(&peers, t_edit + LOCAL_CHANGE_DEBOUNCE),
            vec![peer_a],
            "local edit made during running round must not be lost"
        );
        // Once the second round finishes, idle again.
        sched.on_round_done(
            &[(peer_a, true)],
            &peers,
            t_edit + LOCAL_CHANGE_DEBOUNCE + Duration::from_secs(1),
        );
        assert!(sched
            .take_due(&peers, t_edit + Duration::from_secs(600))
            .is_empty());
    }

    #[test]
    fn scheduler_forwards_remote_import_to_other_peers_without_bouncing_back() {
        let peer_a = endpoint_id_from_secret(&[4u8; 32]);
        let peer_c = endpoint_id_from_secret(&[5u8; 32]);
        let peers = [peer_a, peer_c];
        let t0 = Instant::now();
        let mut sched = SyncScheduler::new();

        // Device B received new entries from A -> schedules C only, never A.
        sched.on_remote_import(peer_a, &peers, t0);
        let due = sched.take_due(&peers, t0 + INITIAL_SYNC_DELAY);
        assert_eq!(due, vec![peer_c], "must forward to C without bouncing back to A");

        sched.on_round_done(&[(peer_c, true)], &peers, t0 + Duration::from_secs(1));
        // After forwarding to C (which brought nothing new back), idle forever.
        assert!(sched
            .take_due(&peers, t0 + Duration::from_secs(3600))
            .is_empty());
    }

    #[test]
    fn scheduler_retries_failed_peer_with_backoff_and_sync_now_resets_it() {
        let peer_a = endpoint_id_from_secret(&[6u8; 32]);
        let peers = [peer_a];
        let t0 = Instant::now();
        let mut sched = SyncScheduler::new();

        sched.on_node_ready(&peers, t0);
        assert_eq!(sched.take_due(&peers, t0 + INITIAL_SYNC_DELAY), vec![peer_a]);
        let t_fail1 = t0 + Duration::from_secs(1);
        sched.on_round_done(&[(peer_a, false)], &peers, t_fail1);
        assert!(sched.is_retrying(&peer_a));
        assert!(sched.take_due(&peers, t_fail1 + Duration::from_secs(4)).is_empty());
        assert_eq!(
            sched.take_due(&peers, t_fail1 + Duration::from_secs(5)),
            vec![peer_a]
        );

        let t_fail2 = t_fail1 + Duration::from_secs(6);
        sched.on_round_done(&[(peer_a, false)], &peers, t_fail2);
        assert!(sched.take_due(&peers, t_fail2 + Duration::from_secs(9)).is_empty());
        // Manual "Sync now" makes it immediately due regardless of backoff.
        sched.schedule_sync_now(&peers, t_fail2 + Duration::from_secs(2));
        assert_eq!(
            sched.take_due(&peers, t_fail2 + Duration::from_secs(2)),
            vec![peer_a]
        );
    }

    #[test]
    fn unconfirmed_pairing_does_not_count_as_paired_for_network() {
        let dir = unique_dir("unconfirmed-net");
        let store = Arc::new(StdMutex::new(Store::open(&dir).unwrap()));
        let sync = StoreSync::new(store.clone());
        assert!(!sync.has_any_pairings());

        let peer_id = endpoint_id_from_secret(&[12u8; 32]);
        store
            .lock()
            .unwrap()
            .add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Hidden".into(),
                k_pair: [7u8; 32],
                confirmed: false,
            })
            .unwrap();
        assert!(
            !sync.has_any_pairings(),
            "unconfirmed pairing must not keep the network on"
        );
        assert!(sync.confirmed_peer_ids().is_empty());

        store
            .lock()
            .unwrap()
            .set_pairing_confirmed(peer_id, true)
            .unwrap();
        assert!(sync.has_any_pairings());
        assert_eq!(sync.confirmed_peer_ids(), vec![peer_id]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_all_makes_running_node_identity_stale() {
        let dir = unique_dir("stale-id");
        let store = Arc::new(StdMutex::new(Store::open(&dir).unwrap()));
        let sync = StoreSync::new(store.clone());
        let old_id = sync.current_identity_id().unwrap();
        assert!(!node_identity_stale(Some(old_id), sync.current_identity_id()));

        store.lock().unwrap().delete_all_data().unwrap();
        let new_id = sync.current_identity_id().unwrap();
        assert_ne!(old_id, new_id);
        assert!(
            node_identity_stale(Some(old_id), Some(new_id)),
            "stale node bound to the old device key must be detected and stopped"
        );
        assert!(!node_identity_stale(Some(new_id), Some(new_id)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn endpoint_only_runs_unlocked_with_pairs_or_pairing_screen() {
        // Locked/demo (paused): never.
        assert!(!should_run_node(true, true, false, true, true));
        assert!(!should_run_node(true, true, true, true, true));
        // Unlocked, no paired device, no pairing screen: no network at all.
        assert!(!should_run_node(false, true, false, false, false));
        // Unlocked with a paired device: runs while sync is on or manual.
        assert!(should_run_node(false, true, false, true, false));
        assert!(should_run_node(false, false, true, true, false));
        // Off switch: stopped unless a manual sync was requested.
        assert!(!should_run_node(false, false, false, true, false));
        // Pairing screen open opens the pairing endpoint even with no pairs
        // while sync is on; with sync off the temporary pairing endpoint is
        // still available but the permanent node stays stopped.
        assert!(should_run_node(false, true, false, false, true));
        assert!(!should_run_node(false, false, false, false, true));
    }

    #[test]
    fn retry_delay_grows_and_caps() {
        assert_eq!(retry_delay(0), Duration::from_secs(5));
        assert_eq!(retry_delay(1), Duration::from_secs(5));
        assert_eq!(retry_delay(2), Duration::from_secs(10));
        assert_eq!(retry_delay(3), Duration::from_secs(20));
        assert_eq!(retry_delay(4), Duration::from_secs(40));
        assert_eq!(retry_delay(10), Duration::from_secs(300));
        assert_eq!(retry_delay(100), Duration::from_secs(300));
    }

    #[test]
    fn pairing_input_accepts_typed_and_qr_payloads_and_formats() {
        let code = generate_code();
        let formatted = format_code_input(&code);
        assert!(code_input_complete(&formatted));
        assert_eq!(parse_pair_input(&formatted).unwrap().len(), 12);
        let qr = qr_payload(&code);
        assert!(qr.starts_with("suvea-pair:1:"));
        assert_eq!(
            parse_pair_input(&qr).unwrap(),
            parse_pair_input(&code).unwrap()
        );
        assert!(parse_pair_input("not a code").is_err());
        assert!(parse_pair_input("ABCDEFGHJKMNü").is_err());
    }

    #[test]
    fn store_sync_roundtrip_and_exports_never_include_device_state() {
        let src_dir = unique_dir("src");
        let store = Arc::new(StdMutex::new(Store::open(&src_dir).unwrap()));
        {
            let mut g = store.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2025, 5, 1).unwrap(),
                now(),
            );
            log.notes = "private entry".into();
            g.upsert(log).unwrap();
            let peer_id = menstrual_sync::endpoint_id_from_secret(&[8u8; 32]);
            let secret_before = g.device_identity().unwrap().secret_key;
            g.add_pending_pairing(PairedDeviceRecord {
                id: peer_id,
                name: "Tablet".into(),
                k_pair: [0xAB; 32],
                confirmed: false,
            })
            .unwrap();
            let k_pair_hex = "ab".repeat(32);
            let name_before = g.device_name().unwrap();
            let _ = strict_state_marker(&name_before, &secret_before, &k_pair_hex);
        }

        let sync_store = StoreSync::new(store.clone());
        let bytes = sync_store.export_snapshot().unwrap();
        assert!(!bytes.is_empty());
        // Entries only: never the container magic or device fields.
        assert!(!bytes.starts_with(b"SVC1"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("Tablet"));
        assert!(!text.contains(&"ab".repeat(32)));
        assert!(!text.contains(
            &store
                .lock()
                .unwrap()
                .device_identity()
                .unwrap()
                .secret_key
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ));

        let dst_dir = unique_dir("dst");
        let dst = Arc::new(StdMutex::new(Store::open(&dst_dir).unwrap()));
        let dst_sync = StoreSync::new(dst.clone());
        dst_sync.import_snapshot(&bytes).unwrap();
        let days = dst.lock().unwrap().all_days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].notes, "private entry");
        assert!(dst_sync.paired_infos().is_empty(), "device state never imports");
    }

    fn strict_state_marker(name: &str, secret: &[u8; 32], k_pair_hex: &str) -> String {
        let secret_hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        format!("{name}{secret_hex}{k_pair_hex}")
    }

    #[test]
    fn import_noop_does_not_bump_local_change_counter() {
        let src = Arc::new(StdMutex::new(Store::open(unique_dir("cb-src")).unwrap()));
        let bytes = {
            let mut g = src.lock().unwrap();
            g.upsert(DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
                now(),
            ))
            .unwrap();
            g.export_snapshot().unwrap()
        };
        let dst = Arc::new(StdMutex::new(Store::open(unique_dir("cb-dst")).unwrap()));
        let sync = StoreSync::new(dst.clone());
        let before = sync.change_counter();
        sync.import_snapshot(&bytes).unwrap();
        let after = sync.change_counter();
        assert_eq!(before, after, "imports must not count as local changes");
        sync.import_snapshot(&bytes).unwrap();
        assert_eq!(sync.change_counter(), after);
        let days = dst.lock().unwrap().all_days().unwrap();
        assert_eq!(days.len(), 1);
    }

    #[test]
    fn locked_and_demo_stores_refuse_sync_operations_without_panicking() {
        let dir = unique_dir("locked");
        let store = Arc::new(StdMutex::new(Store::open(&dir).unwrap()));
        {
            let mut g = store.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(),
                now(),
            );
            log.notes = "private".into();
            g.upsert(log).unwrap();
            g.setup_lock(b"correct horse").unwrap();
            g.lock().unwrap();
        }
        let sync = StoreSync::new(store.clone());
        assert!(sync.export_snapshot().is_err());
        assert!(sync.device_identity().is_err());
        assert!(!sync.has_any_pairings());
        store.lock().unwrap().unlock(b"correct horse").unwrap();
        assert!(sync.export_snapshot().is_ok());
        store
            .lock()
            .unwrap()
            .enter_demo(&[DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
                now(),
            )], Default::default())
            .unwrap();
        assert!(sync.export_snapshot().is_err());
        store.lock().unwrap().exit_demo().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_stores_pair_and_exchange_both_ways_through_the_container() {
        use menstrual_sync::{enter_code_with_preset, PairingHost, SyncNode};

        let dir_a = unique_dir("pair-a");
        let dir_b = unique_dir("pair-b");
        let store_a = Arc::new(StdMutex::new(Store::open(&dir_a).unwrap()));
        let store_b = Arc::new(StdMutex::new(Store::open(&dir_b).unwrap()));
        {
            let mut g = store_a.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(),
                now(),
            );
            log.notes = "from A".into();
            g.upsert(log).unwrap();
            g.set_device_name("Phone A").unwrap();
        }
        {
            let mut g = store_b.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 1, 3).unwrap(),
                now(),
            );
            log.notes = "from B".into();
            g.upsert(log).unwrap();
            g.set_device_name("Phone B").unwrap();
        }
        let sync_a: Arc<StoreSync> = Arc::new(StoreSync::new(store_a.clone()));
        let sync_b: Arc<StoreSync> = Arc::new(StoreSync::new(store_b.clone()));
        let a_dyn: Arc<dyn SyncStore> = sync_a.clone();
        let b_dyn: Arc<dyn SyncStore> = sync_b.clone();
        let options = PairingOptions {
            ttl: Duration::from_secs(30),
            io_timeout: Duration::from_secs(5),
            connect_timeout: Duration::from_secs(5),
            max_failed_proofs: 5,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let host =
                PairingHost::start_with_preset(a_dyn.clone(), options.clone(), presets::Minimal)
                    .await
                    .unwrap();
            let code = host.code().to_string();
            let addr = host.endpoint_addr();
            let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
            let (_guest_tx, guest_rx) = tokio::sync::watch::channel(false);
            let host_task = tokio::spawn(async move { host.wait(cancel_rx).await });
            let guest_peer = enter_code_with_preset(
                b_dyn.clone(),
                &code,
                Some(addr),
                options,
                presets::Minimal,
                guest_rx,
            )
            .await
            .unwrap();
            let host_peer = host_task.await.unwrap().unwrap();
            assert_eq!(host_peer.id, sync_b.device_identity().unwrap().id);
            assert_eq!(guest_peer.id, sync_a.device_identity().unwrap().id);
            drop(cancel_tx);

            // Both stores persisted one confirmed pairing inside the container.
            assert_eq!(sync_a.paired_infos().len(), 1);
            assert_eq!(sync_b.paired_infos().len(), 1);
            assert!(sync_a.paired_infos()[0].confirmed);
            assert!(sync_b.paired_infos()[0].confirmed);
            let rec_a = store_a.lock().unwrap().paired_devices().unwrap();
            let rec_b = store_b.lock().unwrap().paired_devices().unwrap();
            assert_eq!(rec_a[0].k_pair, rec_b[0].k_pair);

            // Exchange through the permanent authenticated node.
            let paused = Arc::new(AtomicBool::new(false));
            let node_a =
                SyncNode::start_with_preset(a_dyn.clone(), paused.clone(), presets::Minimal)
                    .await
                    .unwrap();
            let node_b =
                SyncNode::start_with_preset(b_dyn.clone(), paused.clone(), presets::Minimal)
                    .await
                    .unwrap();
            node_a.exchange_with(node_b.endpoint_addr()).await.unwrap();
            let days_a = store_a.lock().unwrap().all_days().unwrap();
            let days_b = store_b.lock().unwrap().all_days().unwrap();
            for days in [&days_a, &days_b] {
                assert_eq!(days.len(), 2, "both days merged on both devices");
                assert!(days.iter().any(|d| d.notes == "from A"));
                assert!(days.iter().any(|d| d.notes == "from B"));
            }
            // Both initiating (A) AND accepting (B) sides record "Last synced".
            assert!(
                sync_a.paired_infos()[0].last_sync.is_some(),
                "initiator must persist last_sync"
            );
            assert!(
                sync_b.paired_infos()[0].last_sync.is_some(),
                "acceptor must persist last_sync"
            );
            node_a.shutdown().await;
            node_b.shutdown().await;
        });

        // Pairings and device identity survive a restart.
        let id_a_before = store_a.lock().unwrap().device_identity().unwrap();
        drop(sync_a);
        drop(sync_b);
        drop(store_a);
        drop(store_b);
        let reopened_a = Store::open(&dir_a).unwrap();
        let reopened_b = Store::open(&dir_b).unwrap();
        assert_eq!(reopened_a.device_identity().unwrap(), id_a_before);
        assert_eq!(reopened_a.paired_device_infos().unwrap().len(), 1);
        assert_eq!(reopened_b.paired_device_infos().unwrap().len(), 1);
        assert!(reopened_b.paired_device_infos().unwrap()[0].last_sync.is_some());
        assert_eq!(reopened_a.all_days().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn no_peer_registry_file_is_written() {
        let dir = unique_dir("no-peers-file");
        let store = Arc::new(StdMutex::new(Store::open(&dir).unwrap()));
        let sync = StoreSync::new(store.clone());
        {
            let mut g = store.lock().unwrap();
            g.upsert(DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 2, 2).unwrap(),
                now(),
            ))
            .unwrap();
        }
        sync.export_snapshot().unwrap();
        assert!(!dir.join("svea_peers.json").exists());
        let _ = DeviceState::generate("x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_callback_refreshes_days_after_releasing_store_lock() {
        let src_dir = unique_dir("cb-src");
        let src = Arc::new(StdMutex::new(Store::open(&src_dir).unwrap()));
        {
            let mut g = src.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
                now(),
            );
            log.notes = "arrived by sync".into();
            g.upsert(log).unwrap();
        }
        let bytes = StoreSync::new(src.clone()).export_snapshot().unwrap();

        let dst_dir = unique_dir("cb-dst");
        let dst = Arc::new(StdMutex::new(Store::open(&dst_dir).unwrap()));
        let seen: Arc<StdMutex<Vec<DayLog>>> = Arc::new(StdMutex::new(Vec::new()));
        let seen_cb = seen.clone();
        let dst_cb = dst.clone();
        let snapshots = StoreSync::with_on_import(dst.clone(), move || {
            let guard = dst_cb
                .try_lock()
                .expect("store lock still held while import callback ran");
            let fresh = guard.all_days().unwrap();
            drop(guard);
            *seen_cb.lock().unwrap() = fresh;
        });
        snapshots.import_snapshot(&bytes).unwrap();
        let got = seen.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].notes, "arrived by sync");
        assert!(dst.try_lock().is_ok());
        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn failed_sync_import_is_reported_and_can_be_retried() {
        let src_dir = unique_dir("import-fail-src");
        let src = Arc::new(StdMutex::new(Store::open(&src_dir).unwrap()));
        let incoming = {
            let mut g = src.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                now(),
            );
            log.notes = "from peer".into();
            g.upsert(log).unwrap();
            g.export_snapshot().unwrap()
        };

        let dst_dir = unique_dir("import-fail-dst");
        let dst = Arc::new(StdMutex::new(Store::open(&dst_dir).unwrap()));
        {
            let mut g = dst.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
                now(),
            );
            log.notes = "local".into();
            g.upsert(log).unwrap();
        }
        let before_days = dst.lock().unwrap().all_days().unwrap();
        let before_export = dst.lock().unwrap().export_snapshot().unwrap();
        let before_disk = std::fs::read(dst_dir.join("svea.loro")).unwrap();

        let blocker = dst_dir.join("svea.tmp");
        std::fs::create_dir(&blocker).unwrap();
        let snapshots = StoreSync::new(dst.clone());
        let err = snapshots.import_snapshot(&incoming).unwrap_err();
        assert!(!err.is_empty());
        {
            let g = dst.lock().unwrap();
            assert_eq!(g.all_days().unwrap(), before_days);
            assert_eq!(g.export_snapshot().unwrap(), before_export);
        }
        assert_eq!(std::fs::read(dst_dir.join("svea.loro")).unwrap(), before_disk);

        std::fs::remove_dir(&blocker).unwrap();
        snapshots.import_snapshot(&incoming).unwrap();
        let days = dst.lock().unwrap().all_days().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days.iter().any(|l| l.notes == "local"));
        assert!(days.iter().any(|l| l.notes == "from peer"));
        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn locked_view_gate_blocks_stale_refresh_and_demo_export_is_refused() {
        let dir = unique_dir("gate-race");
        let store = Arc::new(StdMutex::new(Store::open(&dir).unwrap()));
        let pass = b"correct horse";
        {
            let mut g = store.lock().unwrap();
            let mut log = DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(),
                now(),
            );
            log.notes = "private".into();
            g.upsert(log).unwrap();
            g.setup_lock(pass).unwrap();
        }
        let gate = view_gate_of(&store);
        assert!(Arc::ptr_eq(&gate, &store.lock().unwrap().view_gate_handle()));
        assert!(!gate.lock().unwrap().is_locked());
        let fresh = read_view_days(&store);
        assert_eq!(fresh.len(), 1);

        store.lock().unwrap().lock().unwrap();
        assert!(gate.lock().unwrap().is_locked());
        let mut written: Option<Vec<DayLog>> = None;
        {
            let guard = gate.lock().unwrap();
            if !guard.is_locked() {
                written = Some(fresh);
            }
        }
        assert!(written.is_none(), "stale refresh must skip after lock");
        store.lock().unwrap().unlock(pass).unwrap();
        assert!(!gate.lock().unwrap().is_locked());

        {
            let mut g = store.lock().unwrap();
            g.enter_demo(&[DayLog::new(
                chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
                now(),
            )], Default::default())
            .unwrap();
        }
        assert!(StoreSync::new(store.clone()).export_snapshot().is_err());
        store.lock().unwrap().exit_demo().unwrap();
        assert!(StoreSync::new(store.clone()).export_snapshot().is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
