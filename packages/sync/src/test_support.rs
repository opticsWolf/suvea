//! Shared in-memory [`SyncStore`] for the sync crate's tests.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use iroh::EndpointId;

use crate::code::verify_mac;
use crate::{DeviceIdentity, Error, PairedDeviceRecord, SnapshotStore, SyncStore};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailPoint {
    Pending,
    Confirm,
}

pub struct MemoryStore {
    pub state: Mutex<MemoryState>,
    pending_fail: AtomicBool,
    confirm_fail: AtomicBool,
    remove_fail: AtomicBool,
    mark_fail: AtomicBool,
    import_fail: AtomicBool,
    pub pending_saves: AtomicUsize,
    pub confirm_saves: AtomicUsize,
    on_pending: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    on_confirm: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

pub struct MemoryState {
    pub identity: DeviceIdentity,
    pub snapshot: Vec<u8>,
    pub paired: Vec<PairedDeviceRecord>,
    pub replaced_backups: HashMap<EndpointId, PairedDeviceRecord>,
    pub sync_marks: HashMap<EndpointId, usize>,
}

impl MemoryStore {
    pub fn new(name: &str, seed: u8, snapshot: impl Into<Vec<u8>>) -> Self {
        let secret = [seed; 32];
        let identity = DeviceIdentity::from_secret(secret, name);
        Self {
            state: Mutex::new(MemoryState {
                identity,
                snapshot: snapshot.into(),
                paired: Vec::new(),
                replaced_backups: HashMap::new(),
                sync_marks: HashMap::new(),
            }),
            pending_fail: AtomicBool::new(false),
            confirm_fail: AtomicBool::new(false),
            remove_fail: AtomicBool::new(false),
            mark_fail: AtomicBool::new(false),
            import_fail: AtomicBool::new(false),
            pending_saves: AtomicUsize::new(0),
            confirm_saves: AtomicUsize::new(0),
            on_pending: Mutex::new(None),
            on_confirm: Mutex::new(None),
        }
    }

    pub fn fail_import_once(&self) {
        self.import_fail.store(true, Ordering::SeqCst);
    }

    pub fn set_on_pending(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.on_pending.lock().unwrap() = Some(Box::new(f));
    }

    pub fn set_on_confirm(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.on_confirm.lock().unwrap() = Some(Box::new(f));
    }

    pub fn identity(&self) -> DeviceIdentity {
        self.state.lock().unwrap().identity.clone()
    }

    pub fn id(&self) -> EndpointId {
        self.identity().id
    }

    pub fn snapshot_bytes(&self) -> Vec<u8> {
        self.state.lock().unwrap().snapshot.clone()
    }

    pub fn set_snapshot(&self, bytes: Vec<u8>) {
        self.state.lock().unwrap().snapshot = bytes;
    }

    pub fn records(&self) -> Vec<PairedDeviceRecord> {
        self.state.lock().unwrap().paired.clone()
    }

    pub fn sync_marks(&self, id: EndpointId) -> usize {
        self.state
            .lock()
            .unwrap()
            .sync_marks
            .get(&id)
            .copied()
            .unwrap_or(0)
    }

    pub fn fail_once(&self, point: FailPoint) {
        match point {
            FailPoint::Pending => self.pending_fail.store(true, Ordering::SeqCst),
            FailPoint::Confirm => self.confirm_fail.store(true, Ordering::SeqCst),
        }
    }

    pub fn seed_pairing(&self, id: EndpointId, k_pair: [u8; 32]) {
        let mut state = self.state.lock().unwrap();
        state.paired.retain(|p| p.id != id);
        state.paired.push(PairedDeviceRecord {
            id,
            name: "Peer".into(),
            k_pair,
            confirmed: true,
        });
    }
}

impl SnapshotStore for MemoryStore {
    fn export_snapshot(&self) -> Result<Vec<u8>, String> {
        Ok(self.state.lock().unwrap().snapshot.clone())
    }

    fn import_snapshot(&self, bytes: &[u8]) -> Result<(), String> {
        if self.import_fail.swap(false, Ordering::SeqCst) {
            return Err("simulated import failure".into());
        }
        self.state.lock().unwrap().snapshot = bytes.to_vec();
        Ok(())
    }
}

impl SyncStore for MemoryStore {
    fn device_identity(&self) -> Result<DeviceIdentity, String> {
        Ok(self.identity())
    }

    fn paired_devices(&self) -> Result<Vec<PairedDeviceRecord>, String> {
        Ok(self.records())
    }

    fn add_pending_pairing(&self, peer: PairedDeviceRecord) -> Result<(), String> {
        self.pending_saves.fetch_add(1, Ordering::SeqCst);
        if self.pending_fail.swap(false, Ordering::SeqCst) {
            return Err("simulated pending save failure".into());
        }
        {
            let mut state = self.state.lock().unwrap();
            // Keep any existing confirmed entry intact; only replace a prior
            // unconfirmed entry for the same device.
            state.paired.retain(|p| !(p.id == peer.id && !p.confirmed));
            let mut pending = peer;
            pending.confirmed = false;
            state.paired.push(pending);
        }
        if let Some(cb) = self.on_pending.lock().unwrap().as_ref() {
            cb();
        }
        Ok(())
    }

    fn set_pairing_confirmed(&self, id: EndpointId, confirmed: bool) -> Result<(), String> {
        self.confirm_saves.fetch_add(1, Ordering::SeqCst);
        if confirmed && self.confirm_fail.swap(false, Ordering::SeqCst) {
            return Err("simulated confirm save failure".into());
        }
        {
            let mut state = self.state.lock().unwrap();
            if confirmed {
                let pending_idx = state
                    .paired
                    .iter()
                    .position(|p| p.id == id && !p.confirmed)
                    .ok_or_else(|| "no pending pairing".to_string())?;
                let mut promoted = state.paired.remove(pending_idx);
                promoted.confirmed = true;
                if let Some(old_idx) = state.paired.iter().position(|p| p.id == id && p.confirmed) {
                    let old = state.paired.remove(old_idx);
                    state.replaced_backups.insert(id, old);
                }
                state.paired.push(promoted);
            } else if let Some(record) = state.paired.iter_mut().find(|p| p.id == id) {
                record.confirmed = false;
            } else {
                return Err("no such pairing".into());
            }
        }
        if confirmed {
            if let Some(cb) = self.on_confirm.lock().unwrap().as_ref() {
                cb();
            }
        }
        Ok(())
    }

    fn commit_pairing(&self, id: EndpointId) {
        self.state.lock().unwrap().replaced_backups.remove(&id);
    }

    fn rollback_pairing(&self, id: EndpointId) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let had_pending = state.paired.iter().any(|p| p.id == id && !p.confirmed);
        state.paired.retain(|p| !(p.id == id && !p.confirmed));
        if !had_pending {
            // Confirm already promoted the pending entry: remove it and
            // restore any previous confirmed pairing we backed up.
            state.paired.retain(|p| p.id != id);
            if let Some(old) = state.replaced_backups.remove(&id) {
                state.paired.push(old);
            }
        } else {
            state.replaced_backups.remove(&id);
        }
        Ok(())
    }

    fn remove_pairing(&self, id: EndpointId) -> Result<(), String> {
        if self.remove_fail.swap(false, Ordering::SeqCst) {
            return Err("simulated remove failure".into());
        }
        let mut state = self.state.lock().unwrap();
        state.replaced_backups.remove(&id);
        state.paired.retain(|p| p.id != id);
        Ok(())
    }

    fn import_authorized_snapshot(
        &self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
        bytes: &[u8],
    ) -> Result<bool, Error> {
        let mut state = self.state.lock().unwrap();
        let authorized = state
            .paired
            .iter()
            .any(|p| p.id == remote_id && p.confirmed && verify_mac(k_pair, &p.k_pair));
        if !authorized {
            return Err(Error::Refused);
        }
        if self.import_fail.swap(false, Ordering::SeqCst) {
            return Err(Error::Store("simulated import failure".into()));
        }
        let changed = state.snapshot != bytes;
        state.snapshot = bytes.to_vec();
        Ok(changed)
    }

    fn mark_synced_authorized(
        &self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
    ) -> Result<(), Error> {
        if self.mark_fail.swap(false, Ordering::SeqCst) {
            return Err(Error::Store("simulated mark failure".into()));
        }
        let mut state = self.state.lock().unwrap();
        let authorized = state
            .paired
            .iter()
            .any(|p| p.id == remote_id && p.confirmed && verify_mac(k_pair, &p.k_pair));
        if !authorized {
            return Err(Error::Refused);
        }
        *state.sync_marks.entry(remote_id).or_insert(0) += 1;
        Ok(())
    }
}
