//! Iroh P2P transport for Süvea snapshot sync and device pairing.
//!
//! This crate is the network layer only: it moves *snapshot bytes* between
//! two paired devices over iroh (peer-to-peer QUIC) and implements the
//! one-time-code pairing protocol. It does **not** decide how snapshots merge
//! — that is the entries document in `menstrual_core::sync`, reached through the
//! tiny [`SnapshotStore`] trait so this crate stays independent of the app's
//! data layer.
//!
//! Pairing is authenticated by a one-time code (Argon2id → temporary Iroh
//! key + proof key) and connection-bound HMAC proofs; exchange is
//! authenticated per connection with `K_pair` before any entry bytes move.
//! See `docs/09-security.md` §2.3.
//!
//! # Connectivity
//!
//! The permanent node is started with the n0 preset: a **direct**
//! (hole-punched) connection is always attempted first. The n0 public relay
//! servers are used only as an encrypted fallback when both peers can't reach
//! each other directly — relays forward ciphertext and never see the data,
//! and are not a data backend (nothing is stored there). Use
//! `iroh::endpoint::presets::Minimal` for in-process tests.

pub mod code;
pub mod device_name;
pub mod node;
pub mod pairing;
pub mod protocol;

pub use code::{
    code_input_complete, derive_pairing_secrets, endpoint_id_from_secret, format_code,
    format_code_input, generate_code, normalize_code, parse_qr_payload, qr_payload,
    PairingSecrets, QR_PREFIX,
};
pub use device_name::{sanitize_device_name, MAX_DEVICE_NAME_BYTES};
pub use iroh::endpoint::presets;
pub use iroh::{EndpointAddr, EndpointId, RelayUrl, SecretKey};
pub use node::{ExchangeReport, SyncNode};
pub use pairing::{
    enter_code, enter_code_with_preset, PairingHost, PairingOptions, PairedPeer, MAX_FAILED_PROOFS,
    PAIRING_CONNECT_TIMEOUT,
    PAIRING_IO_TIMEOUT, PAIRING_TTL,
};
pub use protocol::ALPN;

#[cfg(test)]
pub(crate) mod test_support;

/// The minimal interface the transport needs from the application data
/// store for snapshot exchange.
pub trait SnapshotStore: Send + Sync + 'static {
    /// The full current CRDT snapshot — the bytes to ship to a peer.
    fn export_snapshot(&self) -> Result<Vec<u8>, String>;

    /// Merge peer snapshot bytes into the local CRDT and persist.
    fn import_snapshot(&self, bytes: &[u8]) -> Result<(), String>;
}

/// The permanent device identity stored in the snapshot container.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    /// Permanent Iroh secret key bytes.
    pub secret_key: [u8; 32],
    /// The endpoint id derived from `secret_key`.
    pub id: EndpointId,
    /// This device's user-editable name.
    pub name: String,
}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("secret_key", &"[REDACTED]")
            .finish()
    }
}

impl Drop for DeviceIdentity {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.secret_key.zeroize();
    }
}

impl DeviceIdentity {
    /// Build an identity from a 32-byte secret key and a display name.
    pub fn from_secret(secret_key: [u8; 32], name: &str) -> Self {
        Self {
            secret_key,
            id: endpoint_id_from_secret(&secret_key),
            name: sanitize_device_name(name),
        }
    }
}

/// One paired device record as seen by the sync layer.
#[derive(Clone, PartialEq, Eq)]
pub struct PairedDeviceRecord {
    pub id: EndpointId,
    pub name: String,
    /// Per-pair secret used for the connection-bound exchange proofs.
    pub k_pair: [u8; 32],
    /// False while a pairing is still waiting for its final confirmation.
    /// Pending entries are never shown as paired in the UI.
    pub confirmed: bool,
}

impl std::fmt::Debug for PairedDeviceRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairedDeviceRecord")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("confirmed", &self.confirmed)
            .field("k_pair", &"[REDACTED]")
            .finish()
    }
}

impl Drop for PairedDeviceRecord {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.k_pair.zeroize();
    }
}

/// Store operations the pairing/exchange protocols need, in addition to
/// [`SnapshotStore`]. The app store keeps the device state inside its
/// snapshot container so one atomic write covers entries and pairings.
pub trait SyncStore: SnapshotStore + Send + Sync + 'static {
    /// The permanent device identity (secret key, id, name).
    fn device_identity(&self) -> Result<DeviceIdentity, String>;
    /// All persisted pairing records, including pending ones.
    fn paired_devices(&self) -> Result<Vec<PairedDeviceRecord>, String>;
    /// Persist a pending (not yet shown) pairing entry without removing any
    /// existing confirmed entry for the same device.
    fn add_pending_pairing(&self, peer: PairedDeviceRecord) -> Result<(), String>;
    /// Promote the pending pairing for `id` to confirmed, replacing any old
    /// confirmed entry for `id` (which stays recoverable via
    /// [`rollback_pairing`](Self::rollback_pairing) until
    /// [`commit_pairing`](Self::commit_pairing) runs).
    fn set_pairing_confirmed(&self, id: EndpointId, confirmed: bool) -> Result<(), String>;
    /// Commit a confirmed pairing (drops any rollback backup for `id`).
    fn commit_pairing(&self, id: EndpointId) {
        let _ = id;
    }
    /// Roll back an in-flight pairing (pending or uncommitted-confirmed):
    /// removes the half-finished entry and restores any previous confirmed
    /// pairing for `id`.
    fn rollback_pairing(&self, id: EndpointId) -> Result<(), String>;
    /// Delete a pairing entry entirely.
    fn remove_pairing(&self, id: EndpointId) -> Result<(), String>;
    /// Atomically verify that `remote_id` is still confirmed with `k_pair`
    /// and import `bytes` under the same store lock. Returns `Ok(true)` if
    /// new updates arrived, `Ok(false)` if nothing changed, or
    /// `Err(Error::Refused)` if the pairing was removed/changed/deleted.
    fn import_authorized_snapshot(
        &self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
        bytes: &[u8],
    ) -> Result<bool, Error>;
    /// Record a successful exchange timestamp for `remote_id` only if it is
    /// still confirmed with `k_pair` under the same store lock.
    fn mark_synced_authorized(
        &self,
        remote_id: EndpointId,
        k_pair: &[u8; 32],
    ) -> Result<(), Error>;
}

/// Errors from starting, connecting, or exchanging.
#[derive(Debug)]
pub enum Error {
    /// Endpoint setup failed.
    Start(String),
    /// The connection to the remote peer failed.
    Connect(String),
    /// Stream-level I/O failed.
    Stream(String),
    /// The application store failed.
    Store(String),
    /// A malformed frame from the peer (truncated or oversized).
    BadFrame(String),
    /// The remote is not paired, the proof failed, or the node is paused.
    /// The exchange connection is closed without a reason hint.
    Refused,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Start(s) => write!(f, "endpoint start: {s}"),
            Error::Connect(s) => write!(f, "connect: {s}"),
            Error::Stream(s) => write!(f, "stream: {s}"),
            Error::Store(s) => write!(f, "store: {s}"),
            Error::BadFrame(s) => write!(f, "bad frame: {s}"),
            Error::Refused => write!(f, "refused"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Wrap any displayable error as a stream-level failure.
    pub fn stream<E: std::fmt::Display>(e: E) -> Self {
        Error::Stream(e.to_string())
    }

    /// A stable, translatable error **key** for this error.
    pub fn key(&self) -> &'static str {
        match self {
            Error::Start(_) => "start",
            Error::Connect(_) => "connect",
            Error::Stream(_) => "stream",
            Error::Store(_) => "store",
            Error::BadFrame(_) => "bad_frame",
            Error::Refused => "refused",
        }
    }
}

/// Errors from pairing. Each maps to a stable locale key
/// (`sync.pair.error.<key>` in the UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingError {
    /// The typed/scanned code is not 12 valid Crockford characters.
    InvalidCode,
    /// The code expired (5 minutes).
    Expired,
    /// Five wrong proofs were presented; the code stopped working.
    TooManyAttempts,
    /// The pairing screen was closed / app locked or backgrounded.
    Cancelled,
    /// Both devices are the same device.
    SelfPairing,
    /// A proof did not verify (wrong code, replay, or tampered connection).
    Auth,
    /// A local save while saving the pairing failed.
    SaveFailed,
    /// A pairing message was malformed or oversized.
    BadFrame,
    /// Could not connect to the temporary pairing endpoint.
    Connect,
    /// A pairing message timed out.
    Timeout,
    /// The temporary or client endpoint could not start.
    Start,
    /// The local store refused or failed.
    Store,
    Internal(&'static str),
}

impl PairingError {
    /// Stable, translatable key for the UI (`sync.pair.error.<key>`).
    pub fn key(&self) -> &'static str {
        match self {
            PairingError::InvalidCode => "invalid_code",
            PairingError::Expired => "expired",
            PairingError::TooManyAttempts => "too_many_attempts",
            PairingError::Cancelled => "cancelled",
            PairingError::SelfPairing => "self_pair",
            PairingError::Auth => "auth",
            PairingError::SaveFailed => "save_failed",
            PairingError::BadFrame => "bad_frame",
            PairingError::Connect => "connect",
            PairingError::Timeout => "timeout",
            PairingError::Start => "start",
            PairingError::Store => "store",
            PairingError::Internal(_) => "internal",
        }
    }
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "pairing: {}", self.key())
    }
}

impl std::error::Error for PairingError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStore;
    use iroh::endpoint::presets;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    async fn start_node(store: Arc<MemoryStore>) -> (SyncNode, Arc<AtomicBool>) {
        let paused = Arc::new(AtomicBool::new(false));
        let node = tokio::time::timeout(
            Duration::from_secs(20),
            SyncNode::start_with_preset(store, paused.clone(), presets::Minimal),
        )
        .await
        .expect("endpoint bind timed out")
        .expect("node starts");
        (node, paused)
    }

    fn pair_both(a: &MemoryStore, b: &MemoryStore, k_pair: [u8; 32]) {
        a.seed_pairing(b.id(), k_pair);
        b.seed_pairing(a.id(), k_pair);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn exchange_moves_snapshots_both_ways_between_paired_devices() {
        let a = Arc::new(MemoryStore::new("A", 1, b"snapshot-a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 2, b"snapshot-b".to_vec()));
        pair_both(&a, &b, [9u8; 32]);
        let (node_a, _) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;

        let report = tokio::time::timeout(
            Duration::from_secs(20),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("exchange timed out")
        .expect("paired exchange succeeds");
        assert_eq!(report.bytes_sent, b"snapshot-a".len());
        assert_eq!(report.bytes_received, b"snapshot-b".len());
        assert_eq!(a.snapshot_bytes(), b"snapshot-b");
        assert_eq!(b.snapshot_bytes(), b"snapshot-a");
        // Both the initiator AND the accepting side record "last synced".
        assert_eq!(a.sync_marks(b.id()), 1, "initiator must record last synced");
        assert_eq!(b.sync_marks(a.id()), 1, "acceptor must record last synced");

        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unpaired_device_is_refused_at_home_and_at_the_peer() {
        // Local refusal: A has nobody paired and never dials.
        let a = Arc::new(MemoryStore::new("A", 3, b"a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 4, b"b".to_vec()));
        let (node_a, _) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;
        let err = node_a.exchange_with(node_b.endpoint_addr()).await;
        assert!(matches!(err, Err(Error::Refused)), "unpaired dial refused locally: {err:?}");
        assert_eq!(a.snapshot_bytes(), b"a");
        assert_eq!(b.snapshot_bytes(), b"b");

        // Remote refusal: A knows B, but B does not know A. B closes without
        // giving a reason and imports nothing.
        a.seed_pairing(b.id(), [7u8; 32]);
        let err = tokio::time::timeout(
            Duration::from_secs(10),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        assert!(err.is_err(), "an unpaired peer must be refused: {err:?}");
        assert_eq!(a.snapshot_bytes(), b"a", "unpaired exchange changed A");
        assert_eq!(b.snapshot_bytes(), b"b", "unpaired exchange changed B");

        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wrong_k_pair_is_refused() {
        let a = Arc::new(MemoryStore::new("A", 5, b"a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 6, b"b".to_vec()));
        // Both list each other, but with different K_pair values.
        a.seed_pairing(b.id(), [1u8; 32]);
        b.seed_pairing(a.id(), [2u8; 32]);
        let (node_a, _) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;
        let err = tokio::time::timeout(
            Duration::from_secs(10),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        assert!(err.is_err(), "wrong K_pair must be refused: {err:?}");
        assert_eq!(a.snapshot_bytes(), b"a");
        assert_eq!(b.snapshot_bytes(), b"b");
        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn removed_device_is_refused() {
        let a = Arc::new(MemoryStore::new("A", 7, b"a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 8, b"b".to_vec()));
        pair_both(&a, &b, [3u8; 32]);
        let (node_a, _) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;
        // Remove A on B's side.
        b.remove_pairing(a.id()).unwrap();
        let err = tokio::time::timeout(
            Duration::from_secs(10),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        assert!(err.is_err(), "removed device must be refused: {err:?}");
        assert_eq!(a.snapshot_bytes(), b"a");
        assert_eq!(b.snapshot_bytes(), b"b");
        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn paused_node_refuses_outgoing_and_incoming_exchanges() {
        let a = Arc::new(MemoryStore::new("A", 9, b"a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 10, b"b".to_vec()));
        pair_both(&a, &b, [4u8; 32]);
        let (node_a, paused_a) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;
        paused_a.store(true, Ordering::SeqCst);

        // Outgoing from paused A is refused locally.
        assert!(matches!(
            node_a.exchange_with(node_b.endpoint_addr()).await,
            Err(Error::Refused)
        ));
        // Incoming to paused A is closed and B gets nothing.
        let err = tokio::time::timeout(
            Duration::from_secs(10),
            node_b.exchange_with(node_a.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        assert!(err.is_err(), "paused node accepted an exchange: {err:?}");
        assert_eq!(a.snapshot_bytes(), b"a");
        assert_eq!(b.snapshot_bytes(), b"b");
        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_import_is_not_reported_synced_and_is_retried_later() {
        let a = Arc::new(MemoryStore::new("A", 11, b"from-a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 12, b"from-b".to_vec()));
        pair_both(&a, &b, [5u8; 32]);
        let (node_a, _) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;

        b.fail_import_once();
        let first = tokio::time::timeout(
            Duration::from_secs(10),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        assert!(first.is_err(), "failed import must not report success");
        assert_eq!(b.snapshot_bytes(), b"from-b", "B changed despite failed import");

        a.set_snapshot(b"from-a-retry".to_vec());
        let second = tokio::time::timeout(
            Duration::from_secs(10),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        second.expect("retry succeeds");
        assert_eq!(b.snapshot_bytes(), b"from-a-retry");
        assert_eq!(a.snapshot_bytes(), b"from-b");

        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unconfirmed_pairing_is_refused_for_exchange() {
        // Only confirmed pairings may authenticate a snapshot exchange; a
        // hidden pending entry must never be accepted.
        let a = Arc::new(MemoryStore::new("A", 13, b"a".to_vec()));
        let b = Arc::new(MemoryStore::new("B", 14, b"b".to_vec()));
        let k = [6u8; 32];
        a.seed_pairing(b.id(), k);
        b.add_pending_pairing(PairedDeviceRecord {
            id: a.id(),
            name: "A".into(),
            k_pair: k,
            confirmed: false,
        })
        .unwrap();
        let (node_a, _) = start_node(a.clone()).await;
        let (node_b, _) = start_node(b.clone()).await;
        let res = tokio::time::timeout(
            Duration::from_secs(10),
            node_a.exchange_with(node_b.endpoint_addr()),
        )
        .await
        .expect("bounded exchange");
        assert!(res.is_err(), "unconfirmed pairing must be refused: {res:?}");
        assert_eq!(a.snapshot_bytes(), b"a");
        assert_eq!(b.snapshot_bytes(), b"b");
        assert_eq!(b.sync_marks(a.id()), 0);
        node_a.shutdown().await;
        node_b.shutdown().await;
    }

    #[test]
    fn debug_output_redacts_device_and_pairing_keys() {
        let secret = [0xABu8; 32];
        let identity = DeviceIdentity::from_secret(secret, "Phone");
        let id_dbg = format!("{identity:?}");
        assert!(id_dbg.contains("[REDACTED]"));
        assert!(!id_dbg.contains("171"), "secret byte leaked in Debug: {id_dbg}");
        assert!(!id_dbg.contains("abab"), "secret hex leaked in Debug: {id_dbg}");

        let record = PairedDeviceRecord {
            id: identity.id,
            name: "Tablet".into(),
            k_pair: [0xCDu8; 32],
            confirmed: true,
        };
        let rec_dbg = format!("{record:?}");
        assert!(rec_dbg.contains("[REDACTED]"));
        assert!(!rec_dbg.contains("205"), "k_pair byte leaked in Debug: {rec_dbg}");
        assert!(!rec_dbg.contains("cdcd"), "k_pair hex leaked in Debug: {rec_dbg}");
    }

    #[test]
    fn error_keys_are_stable() {
        assert_eq!(Error::Start("x".into()).key(), "start");
        assert_eq!(Error::Connect("x".into()).key(), "connect");
        assert_eq!(Error::Stream("x".into()).key(), "stream");
        assert_eq!(Error::Store("x".into()).key(), "store");
        assert_eq!(Error::BadFrame("x".into()).key(), "bad_frame");
        assert_eq!(Error::Refused.key(), "refused");
        assert_eq!(PairingError::InvalidCode.key(), "invalid_code");
        assert_eq!(PairingError::Expired.key(), "expired");
        assert_eq!(PairingError::TooManyAttempts.key(), "too_many_attempts");
        assert_eq!(PairingError::Cancelled.key(), "cancelled");
        assert_eq!(PairingError::SelfPairing.key(), "self_pair");
        assert_eq!(PairingError::Auth.key(), "auth");
        assert_eq!(PairingError::SaveFailed.key(), "save_failed");
    }

    #[test]
    fn identity_id_matches_secret_key() {
        let secret = [42u8; 32];
        let identity = DeviceIdentity::from_secret(secret, "  My Phone  ");
        assert_eq!(identity.name, "My Phone");
        assert_eq!(identity.id, endpoint_id_from_secret(&secret));
    }
}
