//! Pairing protocol (spec §2.3).
//!
//! Device A shows a one-time code and listens on a temporary Iroh endpoint
//! derived from that code. Device B derives the same temporary identity and
//! proof key, dials it, and proves first with an HMAC over keying material
//! exported from the TLS connection. A checks the proof (constant time),
//! answers with its own, and only then do they exchange permanent ids,
//! names and a shared random `K_pair`.
//!
//! Pairing saves are two-phase: both sides first persist a hidden pending
//! entry (keeping any existing confirmed pairing for the same device intact)
//! and exchange `PendingSaved`; then both confirm and exchange `Confirmed`.
//! The UI only shows confirmed entries. On any save failure, confirmation
//! error, or cancellation, both sides roll back their half-finished entry
//! (restoring any prior confirmed pairing). If the very last confirmation
//! frame is lost after one side already committed, the other side rolls back
//! and rejects sync (so no data leaks); the user simply pairs again with a
//! fresh code.

use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::endpoint::presets::{self, Preset};
use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointAddr, EndpointId};

use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::code::{
    derive_pairing_secrets, generate_code, hmac_sha256, normalize_code, random_32,
    verify_mac, PairingSecrets,
};
use crate::device_name::{sanitize_device_name, MAX_DEVICE_NAME_BYTES};
use crate::{DeviceIdentity, PairedDeviceRecord, PairingError, SyncStore};

/// ALPN protocol identifier for the pairing protocol.
pub const PAIR_ALPN: &[u8] = b"suvea-pair/1";
/// Pairing code lifetime (5 minutes).
pub const PAIRING_TTL: Duration = Duration::from_secs(300);
/// Per-message timeout for pairing frames.
pub const PAIRING_IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Timeout for dialing the temporary endpoint.
pub const PAIRING_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Failed proofs allowed before the code stops working.
pub const MAX_FAILED_PROOFS: u32 = 5;

/// Hard cap for any pairing message. Hello is at most ~132 bytes.
const MAX_PAIR_MSG: usize = 1024;
const HELLO_VERSION: u8 = 1;
const PROOF_BYTES: usize = 32;
const STATUS_PENDING: u8 = 1;
const STATUS_CONFIRMED: u8 = 2;
const STATUS_FAILED: u8 = 3;
const KDF_LABEL: &[u8] = PAIR_ALPN;
const KDF_CONTEXT: &[u8] = b"suvea-pair-proof";
const DOMAIN_GUEST: &[u8] = b"suvea-pair/1 guest";
const DOMAIN_HOST: &[u8] = b"suvea-pair/1 host";
const DOMAIN_K_PAIR: &[u8] = b"suvea-pair/1 key";

/// Test-only hook: delay (ms) before the host reads the guest's `Confirmed`
/// message in step 5, used to force the exact timing that caused one-sided
/// completion under simultaneous confirm.
#[cfg(test)]
static TEST_HOST_CONFIRM_READ_DELAY_MS: AtomicU64 = AtomicU64::new(0);

/// Tunable pairing limits. Production always uses [`Default`] (5 minutes,
/// 10 s per message, 5 failed proofs); tests shorten the timeouts.
#[derive(Debug, Clone)]
pub struct PairingOptions {
    pub ttl: Duration,
    pub io_timeout: Duration,
    pub connect_timeout: Duration,
    pub max_failed_proofs: u32,
}

impl Default for PairingOptions {
    fn default() -> Self {
        Self {
            ttl: PAIRING_TTL,
            io_timeout: PAIRING_IO_TIMEOUT,
            connect_timeout: PAIRING_CONNECT_TIMEOUT,
            max_failed_proofs: MAX_FAILED_PROOFS,
        }
    }
}

/// The other device after a completed pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedPeer {
    pub id: EndpointId,
    pub name: String,
}

/// RAII rollback guard for an in-flight pairing save.
///
/// Activated immediately after [`SyncStore::add_pending_pairing`] succeeds.
/// If the pairing future returns an error OR is cancelled/dropped at any
/// `.await` point before both sides confirm, `Drop` rolls back the pending or
/// newly-confirmed entry (and restores any previous confirmed pairing).
struct PairingGuard {
    store: Arc<dyn SyncStore>,
    peer_id: EndpointId,
    active: bool,
}

impl PairingGuard {
    fn new(store: Arc<dyn SyncStore>, peer_id: EndpointId) -> Self {
        Self {
            store,
            peer_id,
            active: true,
        }
    }

    fn commit(&mut self) {
        self.active = false;
        self.store.commit_pairing(self.peer_id);
    }
}

impl Drop for PairingGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = self.store.rollback_pairing(self.peer_id);
        }
    }
}

// ---------------------------------------------------------------------------
// Small bounded frame helpers
// ---------------------------------------------------------------------------

async fn write_msg(send: &mut iroh::endpoint::SendStream, bytes: &[u8]) -> Result<(), PairingError> {
    if bytes.len() > MAX_PAIR_MSG {
        return Err(PairingError::BadFrame);
    }
    let len = (bytes.len() as u32).to_be_bytes();
    send.write_all(&len).await.map_err(|_| PairingError::Timeout)?;
    send.write_all(bytes).await.map_err(|_| PairingError::Timeout)?;
    Ok(())
}

async fn read_msg(recv: &mut iroh::endpoint::RecvStream) -> Result<Vec<u8>, PairingError> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len)
        .await
        .map_err(|_| PairingError::BadFrame)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_PAIR_MSG {
        return Err(PairingError::BadFrame);
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|_| PairingError::BadFrame)?;
    Ok(buf)
}

/// Run an operation with both the per-message timeout and the code deadline.
async fn bounded<F, T>(
    deadline: tokio::time::Instant,
    io_timeout: Duration,
    fut: F,
) -> Result<T, PairingError>
where
    F: std::future::Future<Output = Result<T, PairingError>>,
{
    let now = tokio::time::Instant::now();
    if now >= deadline {
        return Err(PairingError::Expired);
    }
    let wait = io_timeout.min(deadline - now);
    match tokio::time::timeout(wait, fut).await {
        Err(_) => {
            if tokio::time::Instant::now() >= deadline {
                Err(PairingError::Expired)
            } else {
                Err(PairingError::Timeout)
            }
        }
        Ok(res) => res,
    }
}

// ---------------------------------------------------------------------------
// Proofs and hello
// ---------------------------------------------------------------------------

fn connection_km(conn: &Connection) -> Result<Zeroizing<[u8; 32]>, PairingError> {
    let mut km = Zeroizing::new([0u8; 32]);
    conn.export_keying_material(&mut *km, KDF_LABEL, KDF_CONTEXT)
        .map_err(|_| PairingError::Auth)?;
    Ok(km)
}

fn proof(proof_key: &[u8; 32], conn: &Connection, domain: &[u8]) -> Result<[u8; 32], PairingError> {
    let km = connection_km(conn)?;
    Ok(hmac_sha256(proof_key, &[domain, &*km]))
}

fn derive_k_pair(
    proof_key: &[u8; 32],
    guest_rand: &[u8; 32],
    host_rand: &[u8; 32],
) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(hmac_sha256(proof_key, &[DOMAIN_K_PAIR, guest_rand, host_rand]))
}

fn encode_hello(identity: &DeviceIdentity, rand: &[u8; 32]) -> Vec<u8> {
    let name = sanitize_device_name(&identity.name);
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(1 + 32 + 1 + bytes.len() + 32);
    out.push(HELLO_VERSION);
    out.extend_from_slice(identity.id.as_bytes());
    out.push(bytes.len() as u8);
    out.extend_from_slice(bytes);
    out.extend_from_slice(rand);
    out
}

fn decode_hello(bytes: &[u8]) -> Result<(EndpointId, String, [u8; 32]), PairingError> {
    if bytes.len() < 1 + 32 + 1 + 32 || bytes[0] != HELLO_VERSION {
        return Err(PairingError::BadFrame);
    }
    let id_bytes: [u8; 32] = bytes[1..33]
        .try_into()
        .map_err(|_| PairingError::BadFrame)?;
    let id = EndpointId::from_bytes(&id_bytes).map_err(|_| PairingError::BadFrame)?;
    let name_len = bytes[33] as usize;
    if name_len > MAX_DEVICE_NAME_BYTES {
        return Err(PairingError::BadFrame);
    }
    let name_start = 34;
    let name_end = name_start + name_len;
    if bytes.len() != name_end + 32 {
        return Err(PairingError::BadFrame);
    }
    let name = std::str::from_utf8(&bytes[name_start..name_end])
        .map_err(|_| PairingError::BadFrame)?;
    let rand: [u8; 32] = bytes[name_end..name_end + 32]
        .try_into()
        .map_err(|_| PairingError::BadFrame)?;
    Ok((id, sanitize_device_name(name), rand))
}

fn pending_record(peer: &PairedPeer, k_pair: [u8; 32]) -> PairedDeviceRecord {
    PairedDeviceRecord {
        id: peer.id,
        name: peer.name.clone(),
        k_pair,
        confirmed: false,
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Device A: show code, listen on the temporary endpoint
// ---------------------------------------------------------------------------

/// Device A's pairing listener. The temporary endpoint exists only while
/// this value (or [`PairingHost::wait`]) is alive. The one-time code is held
/// in [`Zeroizing`] and wiped on drop.
pub struct PairingHost {
    code: Zeroizing<String>,
    secrets: PairingSecrets,
    identity: DeviceIdentity,
    endpoint: Endpoint,
    store: Arc<dyn SyncStore>,
    options: PairingOptions,
    started: tokio::time::Instant,
    expires_at_unix: u64,
    failures: u32,
}

impl std::fmt::Debug for PairingHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingHost").finish_non_exhaustive()
    }
}

enum AttemptError {
    WrongProof,
    Fatal(PairingError),
}

impl PairingHost {
    /// Generate a fresh code, derive the temporary key and start listening.
    pub async fn start(
        store: Arc<dyn SyncStore>,
        options: PairingOptions,
    ) -> Result<Self, PairingError> {
        Self::start_with_preset(store, options, presets::N0).await
    }

    /// Start with an explicit Iroh preset (tests use `presets::Minimal`).
    pub async fn start_with_preset<P: Preset>(
        store: Arc<dyn SyncStore>,
        options: PairingOptions,
        preset: P,
    ) -> Result<Self, PairingError> {
        Self::start_with_code_and_preset(store, generate_code(), options, preset).await
    }

    async fn start_with_code_and_preset<P: Preset>(
        store: Arc<dyn SyncStore>,
        code: String,
        options: PairingOptions,
        preset: P,
    ) -> Result<Self, PairingError> {
        let code = Zeroizing::new(code);
        let normalized = Zeroizing::new(normalize_code(&code)?);
        let secrets = derive_pairing_secrets(&normalized)?;
        let identity = store
            .device_identity()
            .map_err(|_| PairingError::Store)?;
        let endpoint = Endpoint::builder(preset)
            .secret_key(secrets.temp_secret_key())
            .alpns(vec![PAIR_ALPN.to_vec()])
            .bind()
            .await
            .map_err(|_| PairingError::Start)?;
        let started = tokio::time::Instant::now();
        let expires_at_unix = now_unix_secs().saturating_add(options.ttl.as_secs());
        Ok(Self {
            code,
            secrets,
            identity,
            endpoint,
            store,
            options,
            started,
            expires_at_unix,
            failures: 0,
        })
    }

    /// The one-time code, formatted as `XXXX-XXXX-XXXX`.
    pub fn code(&self) -> &str {
        self.code.as_str()
    }

    /// The temporary endpoint address (tests dial this directly; production
    /// guests dial the temporary endpoint id via address discovery).
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.endpoint.addr()
    }

    /// Unix timestamp when the displayed code expires.
    pub fn expires_at_unix(&self) -> u64 {
        self.expires_at_unix
    }

    /// Wait for device B. Ends on success, expiry, cancellation, or after
    /// the configured failed-proof limit. The endpoint is dropped when this
    /// method returns, so the temporary identity disappears with the code.
    pub async fn wait(mut self, mut cancel: watch::Receiver<bool>) -> Result<PairedPeer, PairingError> {
        let deadline = self.started + self.options.ttl;
        loop {
            if *cancel.borrow() {
                return Err(PairingError::Cancelled);
            }
            if self.failures >= self.options.max_failed_proofs {
                return Err(PairingError::TooManyAttempts);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(PairingError::Expired);
            }

            let incoming = {
                let accept = self.endpoint.accept();
                tokio::pin!(accept);
                tokio::select! {
                    changed = cancel.changed() => {
                        if changed.is_err() || *cancel.borrow() {
                            return Err(PairingError::Cancelled);
                        }
                        continue;
                    }
                    res = tokio::time::timeout_at(deadline, &mut accept) => {
                        match res {
                            Err(_) => return Err(PairingError::Expired),
                            Ok(None) => return Err(PairingError::Cancelled),
                            Ok(Some(incoming)) => incoming,
                        }
                    }
                }
            };

            let conn = tokio::select! {
                changed = cancel.changed() => {
                    if changed.is_err() || *cancel.borrow() {
                        return Err(PairingError::Cancelled);
                    }
                    continue;
                }
                res = bounded(deadline, self.options.io_timeout, async {
                    let accepting = incoming.accept().map_err(|_| PairingError::Timeout)?;
                    accepting.await.map_err(|_| PairingError::Timeout)
                }) => match res {
                    Ok(conn) => conn,
                    Err(PairingError::Expired) => return Err(PairingError::Expired),
                    Err(_) => continue,
                }
            };

            let cancel_check = cancel.clone();
            let outcome = tokio::select! {
                changed = cancel.changed() => {
                    if changed.is_err() || *cancel.borrow() {
                        conn.close(0u32.into(), b"");
                        return Err(PairingError::Cancelled);
                    }
                    continue;
                }
                res = self.handle_connection(conn.clone(), deadline, &cancel_check) => res,
            };
            match outcome {
                Ok(peer) => {
                    // Strictly sequential shutdown: the host already sent its
                    // final `STATUS_CONFIRMED` and finished its send stream.
                    // Wait for the guest to read it, commit, and close the
                    // connection (bounded so a broken peer cannot stall us).
                    let wait = self.options.io_timeout.min(Duration::from_secs(2));
                    let _ = tokio::time::timeout(wait, conn.closed()).await;
                    conn.close(0u32.into(), b"");
                    return Ok(peer);
                }
                Err(AttemptError::WrongProof) => {
                    conn.close(0u32.into(), b"");
                    self.failures += 1;
                    if self.failures >= self.options.max_failed_proofs {
                        return Err(PairingError::TooManyAttempts);
                    }
                }
                Err(AttemptError::Fatal(err)) => {
                    // Give the peer a moment to read the final status/hello
                    // frame we sent before the connection is torn down.
                    let _ = tokio::time::timeout(
                        Duration::from_millis(500),
                        conn.closed(),
                    )
                    .await;
                    conn.close(0u32.into(), b"");
                    return Err(err);
                }
            }
        }
    }

    async fn handle_connection(
        &self,
        conn: Connection,
        deadline: tokio::time::Instant,
        cancel: &watch::Receiver<bool>,
    ) -> Result<PairedPeer, AttemptError> {
        let io = self.options.io_timeout;
        let fatal = AttemptError::Fatal;

        // 1. Guest proves first. Any failure before proof verification counts
        //    as a failed proof attempt.
        let (mut send, mut recv) = bounded(deadline, io, async {
            conn.accept_bi().await.map_err(|_| PairingError::Timeout)
        })
        .await
        .map_err(|_| AttemptError::WrongProof)?;

        let guest_proof = bounded(deadline, io, read_msg(&mut recv))
            .await
            .map_err(|_| AttemptError::WrongProof)?;
        let expected_guest = proof(self.secrets.proof_key(), &conn, DOMAIN_GUEST)
            .map_err(|_| AttemptError::WrongProof)?;
        if guest_proof.len() != PROOF_BYTES || !verify_mac(&expected_guest, &guest_proof) {
            return Err(AttemptError::WrongProof);
        }

        // 2. Host answers with its own proof.
        let host_proof = proof(self.secrets.proof_key(), &conn, DOMAIN_HOST)
            .map_err(AttemptError::Fatal)?;
        bounded(deadline, io, write_msg(&mut send, &host_proof))
            .await
            .map_err(fatal)?;

        // 3. Exchange permanent ids, names and random nonces.
        let guest_hello_bytes = bounded(deadline, io, read_msg(&mut recv))
            .await
            .map_err(fatal)?;
        let (guest_id, guest_name, guest_rand) =
            decode_hello(&guest_hello_bytes).map_err(fatal)?;
        let host_rand = random_32();
        let host_hello = encode_hello(&self.identity, &host_rand);
        bounded(deadline, io, write_msg(&mut send, &host_hello))
            .await
            .map_err(fatal)?;

        if guest_id == self.identity.id {
            return Err(fatal(PairingError::SelfPairing));
        }
        let peer = PairedPeer {
            id: guest_id,
            name: guest_name,
        };
        let k_pair = derive_k_pair(self.secrets.proof_key(), &guest_rand, &host_rand);

        // 4. Pending save on both sides (strictly sequential: host saves and
        //    announces first, then guest saves and replies). The guard rolls
        //    back on every error or cancellation/future-drop until committed.
        if *cancel.borrow() {
            return Err(fatal(PairingError::Cancelled));
        }
        let pending = pending_record(&peer, *k_pair);
        if self.store.add_pending_pairing(pending).is_err() {
            let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
            return Err(fatal(PairingError::SaveFailed));
        }
        let mut guard = PairingGuard::new(self.store.clone(), peer.id);
        if *cancel.borrow() {
            let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
            return Err(fatal(PairingError::Cancelled));
        }
        if bounded(deadline, io, write_msg(&mut send, &[STATUS_PENDING]))
            .await
            .is_err()
        {
            return Err(fatal(PairingError::Timeout));
        }
        let peer_status = bounded(deadline, io, read_msg(&mut recv))
            .await
            .map_err(fatal)?;
        if peer_status.as_slice() != [STATUS_PENDING] {
            return Err(fatal(if peer_status.as_slice() == [STATUS_FAILED] {
                PairingError::SaveFailed
            } else {
                PairingError::BadFrame
            }));
        }

        // 5. Promote to confirmed strictly sequentially so the guest can never
        //    close the connection before the host reads its `Confirmed`:
        //    (a) host reads guest's `Confirmed`;
        //    (b) host confirms locally and commits;
        //    (c) host writes its final `Confirmed` and finishes the send stream;
        //    (d) guest commits only after reading host's `Confirmed` and closes;
        //    (e) host waits for the guest's close in `PairingHost::wait`.
        #[cfg(test)]
        {
            let delay_ms = TEST_HOST_CONFIRM_READ_DELAY_MS.load(Ordering::SeqCst);
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
        }
        let guest_confirm = bounded(deadline, io, read_msg(&mut recv))
            .await
            .map_err(fatal)?;
        if guest_confirm.as_slice() != [STATUS_CONFIRMED] {
            return Err(fatal(if guest_confirm.as_slice() == [STATUS_FAILED] {
                PairingError::SaveFailed
            } else {
                PairingError::BadFrame
            }));
        }
        if *cancel.borrow() {
            let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
            return Err(fatal(PairingError::Cancelled));
        }
        if self.store.set_pairing_confirmed(peer.id, true).is_err() {
            let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
            return Err(fatal(PairingError::SaveFailed));
        }
        if *cancel.borrow() {
            let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
            return Err(fatal(PairingError::Cancelled));
        }
        bounded(deadline, io, write_msg(&mut send, &[STATUS_CONFIRMED]))
            .await
            .map_err(fatal)?;
        let _ = send.finish();
        guard.commit();
        Ok(peer)
    }
}

// ---------------------------------------------------------------------------
// Device B: enter (or scan) the code, dial the temporary identity
// ---------------------------------------------------------------------------

/// Device B: enter the code shown on device A and complete pairing.
pub async fn enter_code(
    store: Arc<dyn SyncStore>,
    input: &str,
    options: PairingOptions,
    cancel: watch::Receiver<bool>,
) -> Result<PairedPeer, PairingError> {
    enter_code_with_preset(store, input, None, options, presets::N0, cancel).await
}

/// Enter the code with an explicit preset and optional direct host address
/// (in-process tests pass `presets::Minimal` and the host's address).
pub async fn enter_code_with_preset<P: Preset>(
    store: Arc<dyn SyncStore>,
    input: &str,
    host_addr: Option<EndpointAddr>,
    options: PairingOptions,
    preset: P,
    mut cancel: watch::Receiver<bool>,
) -> Result<PairedPeer, PairingError> {
    if *cancel.borrow() {
        return Err(PairingError::Cancelled);
    }
    let normalized = Zeroizing::new(normalize_code(input)?);
    let secrets = derive_pairing_secrets(&normalized)?;
    if *cancel.borrow() {
        return Err(PairingError::Cancelled);
    }
    let identity = store
        .device_identity()
        .map_err(|_| PairingError::Store)?;
    let endpoint = Endpoint::builder(preset)
        .bind()
        .await
        .map_err(|_| PairingError::Start)?;
    let deadline = tokio::time::Instant::now() + options.ttl;
    let cancel_check = cancel.clone();
    let result = tokio::select! {
        r = guest_handshake(
            &endpoint,
            &secrets,
            &identity,
            host_addr,
            &store,
            &options,
            deadline,
            &cancel_check,
        ) => r,
        _ = wait_cancelled(&mut cancel) => Err(PairingError::Cancelled),
    };
    // Closing a never-connected endpoint must not stall the UI or tests.
    let _ = tokio::time::timeout(Duration::from_millis(500), endpoint.close()).await;
    result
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

async fn guest_handshake(
    endpoint: &Endpoint,
    secrets: &PairingSecrets,
    identity: &DeviceIdentity,
    host_addr: Option<EndpointAddr>,
    store: &Arc<dyn SyncStore>,
    options: &PairingOptions,
    deadline: tokio::time::Instant,
    cancel: &watch::Receiver<bool>,
) -> Result<PairedPeer, PairingError> {
    let target = host_addr.unwrap_or_else(|| EndpointAddr::from(secrets.temp_id()));

    let conn = bounded(deadline, options.connect_timeout, async {
        endpoint
            .connect(target, PAIR_ALPN)
            .await
            .map_err(|_| PairingError::Connect)
    })
    .await?;

    let handshake = guest_protocol(&conn, secrets, identity, store, options, deadline, cancel).await;
    if handshake.is_err() {
        // If we just sent a status frame (e.g. Failed or our hello before a
        // self-pair refusal), let the host read it before closing.
        let _ = tokio::time::timeout(Duration::from_millis(300), conn.closed()).await;
    }
    conn.close(0u32.into(), b"");
    handshake
}

async fn guest_protocol(
    conn: &Connection,
    secrets: &PairingSecrets,
    identity: &DeviceIdentity,
    store: &Arc<dyn SyncStore>,
    options: &PairingOptions,
    deadline: tokio::time::Instant,
    cancel: &watch::Receiver<bool>,
) -> Result<PairedPeer, PairingError> {
    let io = options.io_timeout;
    let (mut send, mut recv) = bounded(deadline, io, async {
        conn.open_bi().await.map_err(|_| PairingError::Timeout)
    })
    .await?;

    // B proves first.
    let guest_proof = proof(secrets.proof_key(), conn, DOMAIN_GUEST)?;
    bounded(deadline, io, write_msg(&mut send, &guest_proof)).await?;
    let host_proof = bounded(deadline, io, read_msg(&mut recv)).await?;
    let expected_host = proof(secrets.proof_key(), conn, DOMAIN_HOST)?;
    if host_proof.len() != PROOF_BYTES || !verify_mac(&expected_host, &host_proof) {
        return Err(PairingError::Auth);
    }

    // Exchange permanent ids, names and nonces.
    let guest_rand = random_32();
    let guest_hello = encode_hello(identity, &guest_rand);
    bounded(deadline, io, write_msg(&mut send, &guest_hello)).await?;
    let host_hello_bytes = bounded(deadline, io, read_msg(&mut recv)).await?;
    let (host_id, host_name, host_rand) = decode_hello(&host_hello_bytes)?;
    if host_id == identity.id {
        return Err(PairingError::SelfPairing);
    }
    let peer = PairedPeer {
        id: host_id,
        name: host_name,
    };
    let k_pair = derive_k_pair(secrets.proof_key(), &guest_rand, &host_rand);

    // 4. Pending save (strictly sequential: wait for host's `STATUS_PENDING`
    //    first, then save pending locally and answer). The guard rolls back on
    //    any error or future drop/cancel until committed.
    if *cancel.borrow() {
        return Err(PairingError::Cancelled);
    }
    let host_status = bounded(deadline, io, read_msg(&mut recv)).await?;
    if host_status.as_slice() != [STATUS_PENDING] {
        return Err(if host_status.as_slice() == [STATUS_FAILED] {
            PairingError::SaveFailed
        } else {
            PairingError::BadFrame
        });
    }
    let pending = pending_record(&peer, *k_pair);
    if store.add_pending_pairing(pending).is_err() {
        let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
        return Err(PairingError::SaveFailed);
    }
    let mut guard = PairingGuard::new(store.clone(), peer.id);
    if *cancel.borrow() {
        let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
        return Err(PairingError::Cancelled);
    }
    bounded(deadline, io, write_msg(&mut send, &[STATUS_PENDING])).await?;

    // 5. Confirm strictly sequentially: guest confirms locally and sends
    //    `STATUS_CONFIRMED`, then waits for the host's final `STATUS_CONFIRMED`
    //    before committing and closing the connection.
    if *cancel.borrow() {
        let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
        return Err(PairingError::Cancelled);
    }
    if store.set_pairing_confirmed(peer.id, true).is_err() {
        let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
        return Err(PairingError::SaveFailed);
    }
    if *cancel.borrow() {
        let _ = bounded(deadline, io, write_msg(&mut send, &[STATUS_FAILED])).await;
        return Err(PairingError::Cancelled);
    }
    bounded(deadline, io, write_msg(&mut send, &[STATUS_CONFIRMED])).await?;
    let confirm = bounded(deadline, io, read_msg(&mut recv)).await?;
    if confirm.as_slice() == [STATUS_CONFIRMED] {
        guard.commit();
        Ok(peer)
    } else {
        Err(if confirm.as_slice() == [STATUS_FAILED] {
            PairingError::SaveFailed
        } else {
            PairingError::BadFrame
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use iroh::endpoint::presets;
    use iroh::Endpoint;
    use tokio::sync::watch;

    use super::*;
    use crate::test_support::{FailPoint, MemoryStore};

    static PAIR_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        PAIR_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn fast_options() -> PairingOptions {
        PairingOptions {
            ttl: Duration::from_secs(30),
            io_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(10),
            max_failed_proofs: 5,
        }
    }

    struct HostHandle {
        code: String,
        addr: EndpointAddr,
        cancel: watch::Sender<bool>,
        task: tokio::task::JoinHandle<Result<PairedPeer, PairingError>>,
    }

    async fn start_host(store: Arc<MemoryStore>, options: PairingOptions) -> HostHandle {
        let host = PairingHost::start_with_preset(store, options, presets::Minimal)
            .await
            .expect("host starts");
        let code = host.code().to_string();
        let addr = host.endpoint_addr();
        let (cancel, rx) = watch::channel(false);
        let task = tokio::spawn(async move { host.wait(rx).await });
        HostHandle {
            code,
            addr,
            cancel,
            task,
        }
    }

    async fn guest_with_cancel(
        store: Arc<MemoryStore>,
        host: &HostHandle,
        input: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<PairedPeer, PairingError> {
        let store: Arc<dyn SyncStore> = store;
        tokio::time::timeout(
            Duration::from_secs(15),
            enter_code_with_preset(
                store,
                input,
                Some(host.addr.clone()),
                fast_options(),
                presets::Minimal,
                cancel,
            ),
        )
        .await
        .expect("guest does not hang")
    }

    async fn guest(
        store: Arc<MemoryStore>,
        host: &HostHandle,
        input: &str,
    ) -> Result<PairedPeer, PairingError> {
        let (_tx, rx) = watch::channel(false);
        guest_with_cancel(store, host, input, rx).await
    }

    async fn finish_host(host: HostHandle) -> Result<PairedPeer, PairingError> {
        tokio::time::timeout(Duration::from_secs(15), host.task)
            .await
            .expect("host does not hang")
            .expect("host task did not panic")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn two_devices_pair_and_both_keep_matching_confirmed_keys() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host Phone", 1, b"host".to_vec()));
        let guest_store = Arc::new(MemoryStore::new("Guest Tablet", 2, b"guest".to_vec()));
        let host = start_host(host_store.clone(), fast_options()).await;
        // Enter the code typed in lowercase with spaces instead of dashes.
        let typed = host.code.to_lowercase().replace('-', " ");
        let guest_peer = guest(guest_store.clone(), &host, &typed).await.unwrap();
        let host_peer = finish_host(host).await.unwrap();

        assert_eq!(host_peer.id, guest_store.id());
        assert_eq!(host_peer.name, "Guest Tablet");
        assert_eq!(guest_peer.id, host_store.id());
        assert_eq!(guest_peer.name, "Host Phone");

        let host_records = host_store.records();
        let guest_records = guest_store.records();
        assert_eq!(host_records.len(), 1);
        assert_eq!(guest_records.len(), 1);
        assert!(host_records[0].confirmed, "host pairing is confirmed");
        assert!(guest_records[0].confirmed, "guest pairing is confirmed");
        assert_eq!(host_records[0].id, guest_store.id());
        assert_eq!(guest_records[0].id, host_store.id());
        assert_eq!(host_records[0].name, "Guest Tablet");
        assert_eq!(guest_records[0].name, "Host Phone");
        assert_eq!(
            host_records[0].k_pair, guest_records[0].k_pair,
            "both sides derive the same fresh K_pair"
        );
        assert_ne!(host_records[0].k_pair, [0u8; 32]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn expired_code_is_refused() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host", 10, b"h".to_vec()));
        let guest_store = Arc::new(MemoryStore::new("Guest", 11, b"g".to_vec()));
        let options = PairingOptions {
            ttl: Duration::from_millis(180),
            io_timeout: Duration::from_millis(200),
            connect_timeout: Duration::from_millis(300),
            max_failed_proofs: 5,
        };
        let host = start_host(host_store.clone(), options).await;
        let code = host.code.clone();
        let addr = host.addr.clone();
        tokio::time::sleep(Duration::from_millis(260)).await;
        let expired = finish_host(host).await;
        assert_eq!(expired, Err(PairingError::Expired));
        assert!(host_store.records().is_empty());

        // The temporary endpoint is gone, so the same code cannot be used now.
        let guest_store: Arc<dyn SyncStore> = guest_store.clone();
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let res = tokio::time::timeout(
            Duration::from_secs(5),
            enter_code_with_preset(
                guest_store,
                &code,
                Some(addr),
                PairingOptions {
                    ttl: Duration::from_millis(300),
                    ..fast_options()
                },
                presets::Minimal,
                cancel_rx,
            ),
        )
        .await
        .expect("guest bounded by ttl");
        assert!(res.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancelled_pairing_stops_the_code() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host", 20, b"h".to_vec()));
        let guest_store = Arc::new(MemoryStore::new("Guest", 21, b"g".to_vec()));
        let host = start_host(host_store.clone(), fast_options()).await;
        let code = host.code.clone();
        let addr = host.addr.clone();
        host.cancel.send(true).unwrap();
        let out = finish_host(host).await;
        assert_eq!(out, Err(PairingError::Cancelled));
        assert!(host_store.records().is_empty());

        // A later attempt with the cancelled code fails to connect.
        let store: Arc<dyn SyncStore> = guest_store.clone();
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let res = tokio::time::timeout(
            Duration::from_secs(15),
            enter_code_with_preset(
                store,
                &code,
                Some(addr),
                PairingOptions {
                    ttl: Duration::from_millis(500),
                    io_timeout: Duration::from_millis(300),
                    connect_timeout: Duration::from_millis(300),
                    max_failed_proofs: 5,
                },
                presets::Minimal,
                cancel_rx,
            ),
        )
        .await
        .expect("guest bounded");
        assert!(res.is_err(), "cancelled code must not pair: {res:?}");
        assert!(guest_store.records().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn five_wrong_proofs_end_the_code() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host", 30, b"h".to_vec()));
        let options = PairingOptions {
            ttl: Duration::from_secs(8),
            io_timeout: Duration::from_millis(500),
            connect_timeout: Duration::from_millis(500),
            max_failed_proofs: 5,
        };
        let host = start_host(host_store.clone(), options).await;
        let attacker = Endpoint::builder(presets::Minimal)
            .bind()
            .await
            .expect("attacker endpoint");

        for attempt in 0..4 {
            let conn = attacker
                .connect(host.addr.clone(), PAIR_ALPN)
                .await
                .expect("host accepts connection");
            let (mut send, _recv) = conn.open_bi().await.unwrap();
            write_msg(&mut send, &random_32()).await.unwrap();
            let _ = tokio::time::timeout(Duration::from_millis(500), conn.closed()).await;
            // Still listening after 1..4 wrong proofs.
            assert!(
                !host.task.is_finished(),
                "host ended after {} wrong proofs",
                attempt + 1
            );
        }
        // Fifth wrong proof ends the code.
        let conn = attacker
            .connect(host.addr.clone(), PAIR_ALPN)
            .await
            .expect("host accepts 5th connection");
        let (mut send, _recv) = conn.open_bi().await.unwrap();
        write_msg(&mut send, &random_32()).await.unwrap();
        let out = finish_host(host).await;
        assert_eq!(out, Err(PairingError::TooManyAttempts));
        assert!(host_store.records().is_empty());
        attacker.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn proof_replayed_on_another_connection_is_refused() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host", 40, b"h".to_vec()));
        let guest_store = Arc::new(MemoryStore::new("Guest", 41, b"g".to_vec()));
        let host = start_host(host_store.clone(), fast_options()).await;
        let secrets = derive_pairing_secrets(&host.code).unwrap();

        // Capture a valid guest proof computed over a DIFFERENT connection.
        let capture_server = Endpoint::builder(presets::Minimal)
            .alpns(vec![PAIR_ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let capture_addr = capture_server.addr();
        let accept_task = tokio::spawn(async move {
            let incoming = capture_server.accept().await.unwrap();
            let conn = incoming.accept().unwrap().await.unwrap();
            // Keep the server endpoint alive until the client finishes.
            tokio::time::sleep(Duration::from_millis(150)).await;
            drop(conn);
            capture_server.close().await;
        });
        let source = Endpoint::builder(presets::Minimal).bind().await.unwrap();
        let conn = source.connect(capture_addr, PAIR_ALPN).await.unwrap();
        let captured = proof(secrets.proof_key(), &conn, DOMAIN_GUEST).unwrap();
        drop(conn);
        source.close().await;
        let _ = tokio::time::timeout(Duration::from_secs(1), accept_task).await;

        // Replay the captured bytes on a fresh connection to the real host.
        let attacker = Endpoint::builder(presets::Minimal).bind().await.unwrap();
        let conn = attacker.connect(host.addr.clone(), PAIR_ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        write_msg(&mut send, &captured).await.unwrap();
        // The host must not answer with its proof, and the connection fails.
        let answer = tokio::time::timeout(Duration::from_millis(400), read_msg(&mut recv)).await;
        assert!(
            !matches!(answer, Ok(Ok(ref bytes)) if bytes.len() == PROOF_BYTES),
            "host answered a replayed proof: {answer:?}"
        );
        drop(conn);
        attacker.close().await;

        // The code still works for a legitimate guest after the replay attempt.
        let guest_peer = guest(guest_store.clone(), &host, &host.code).await.unwrap();
        let host_peer = finish_host(host).await.unwrap();
        assert_eq!(guest_peer.id, host_store.id());
        assert_eq!(host_peer.id, guest_store.id());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_save_on_either_side_leaves_no_pairing() {
        let _serial = serial();
        // Host fails while saving pending.
        {
            let host_store = Arc::new(MemoryStore::new("Host", 50, b"h".to_vec()));
            let guest_store = Arc::new(MemoryStore::new("Guest", 51, b"g".to_vec()));
            let host = start_host(host_store.clone(), fast_options()).await;
            host_store.fail_once(FailPoint::Pending);
            let guest_res = guest(guest_store.clone(), &host, &host.code).await;
            let host_res = finish_host(host).await;
            assert!(guest_res.is_err(), "guest must not succeed: {guest_res:?}");
            assert_eq!(host_res, Err(PairingError::SaveFailed));
            assert!(host_store.records().is_empty(), "host kept a pairing after save failed");
            assert!(guest_store.records().is_empty(), "guest kept a pairing after host save failed");
        }
        // Guest fails while saving pending.
        {
            let host_store = Arc::new(MemoryStore::new("Host", 52, b"h".to_vec()));
            let guest_store = Arc::new(MemoryStore::new("Guest", 53, b"g".to_vec()));
            let host = start_host(host_store.clone(), fast_options()).await;
            guest_store.fail_once(FailPoint::Pending);
            let guest_res = guest(guest_store.clone(), &host, &host.code).await;
            let host_res = finish_host(host).await;
            assert_eq!(guest_res, Err(PairingError::SaveFailed));
            assert!(host_res.is_err(), "host must not report success: {host_res:?}");
            assert!(host_store.records().is_empty(), "host kept a pairing after guest save failed");
            assert!(guest_store.records().is_empty(), "guest kept a pairing after save failed");
        }
        // Host fails while confirming.
        {
            let host_store = Arc::new(MemoryStore::new("Host", 54, b"h".to_vec()));
            let guest_store = Arc::new(MemoryStore::new("Guest", 55, b"g".to_vec()));
            let host = start_host(host_store.clone(), fast_options()).await;
            host_store.fail_once(FailPoint::Confirm);
            let guest_res = guest(guest_store.clone(), &host, &host.code).await;
            let host_res = finish_host(host).await;
            assert!(guest_res.is_err(), "guest must not succeed: {guest_res:?}");
            assert_eq!(host_res, Err(PairingError::SaveFailed));
            assert!(host_store.records().is_empty(), "host confirmed entry survived");
            assert!(guest_store.records().is_empty(), "guest confirmed entry survived host failure");
        }
        // Guest fails while confirming.
        {
            let host_store = Arc::new(MemoryStore::new("Host", 56, b"h".to_vec()));
            let guest_store = Arc::new(MemoryStore::new("Guest", 57, b"g".to_vec()));
            let host = start_host(host_store.clone(), fast_options()).await;
            guest_store.fail_once(FailPoint::Confirm);
            let guest_res = guest(guest_store.clone(), &host, &host.code).await;
            let host_res = finish_host(host).await;
            assert_eq!(guest_res, Err(PairingError::SaveFailed));
            assert!(host_res.is_err(), "host must not report success: {host_res:?}");
            assert!(host_store.records().is_empty(), "host kept a pairing after guest confirm failed");
            assert!(
                guest_store.records().iter().all(|r| !r.confirmed),
                "guest must not keep a confirmed pairing: {:?}",
                guest_store.records()
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pairing_with_yourself_is_refused_clearly() {
        let _serial = serial();
        let store = Arc::new(MemoryStore::new("Same Phone", 60, b"s".to_vec()));
        let host = start_host(store.clone(), fast_options()).await;
        let guest_res = guest(store.clone(), &host, &host.code).await;
        let host_res = finish_host(host).await;
        assert_eq!(guest_res, Err(PairingError::SelfPairing));
        assert_eq!(host_res, Err(PairingError::SelfPairing));
        assert!(store.records().is_empty(), "self pairing must save nothing");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn code_can_only_be_used_once() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host", 70, b"h".to_vec()));
        let guest1_store = Arc::new(MemoryStore::new("Guest One", 71, b"g1".to_vec()));
        let guest2_store = Arc::new(MemoryStore::new("Guest Two", 72, b"g2".to_vec()));
        let host = start_host(host_store.clone(), fast_options()).await;
        let code = host.code.clone();
        let addr = host.addr.clone();
        let first = guest(guest1_store.clone(), &host, &code).await.unwrap();
        let host_peer = finish_host(host).await.unwrap();
        assert_eq!(first.id, host_store.id());
        assert_eq!(host_peer.id, guest1_store.id());
        assert_eq!(host_store.records().len(), 1);
        assert_eq!(guest1_store.records().len(), 1);

        let store: Arc<dyn SyncStore> = guest2_store.clone();
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let second = tokio::time::timeout(
            Duration::from_secs(5),
            enter_code_with_preset(
                store,
                &code,
                Some(addr),
                PairingOptions {
                    ttl: Duration::from_millis(500),
                    io_timeout: Duration::from_millis(300),
                    connect_timeout: Duration::from_millis(300),
                    max_failed_proofs: 5,
                },
                presets::Minimal,
                cancel_rx,
            ),
        )
        .await
        .expect("second attempt bounded");
        assert!(second.is_err(), "used code must not pair again: {second:?}");
        assert!(guest2_store.records().is_empty());
        assert_eq!(host_store.records().len(), 1, "host keeps only the first pairing");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancelling_mid_pairing_rolls_back_pending_and_confirmed_saves() {
        let _serial = serial();
        // Cancel host immediately after its pending save runs.
        {
            let host_store = Arc::new(MemoryStore::new("Host", 80, b"h".to_vec()));
            let guest_store = Arc::new(MemoryStore::new("Guest", 81, b"g".to_vec()));
            let host = start_host(host_store.clone(), fast_options()).await;
            let cancel = host.cancel.clone();
            host_store.set_on_pending(move || {
                let _ = cancel.send(true);
            });
            let guest_res = guest(guest_store.clone(), &host, &host.code).await;
            let host_res = finish_host(host).await;
            assert_eq!(host_res, Err(PairingError::Cancelled));
            assert!(guest_res.is_err(), "guest must fail when host cancels mid-save");
            assert!(host_store.records().is_empty(), "host left a pairing behind on cancel");
            assert!(guest_store.records().is_empty(), "guest left a pairing behind on host cancel");
        }
        // Cancel guest immediately after its confirm save runs.
        {
            let host_store = Arc::new(MemoryStore::new("Host", 82, b"h".to_vec()));
            let guest_store = Arc::new(MemoryStore::new("Guest", 83, b"g".to_vec()));
            let host = start_host(host_store.clone(), fast_options()).await;
            let (cancel_tx, cancel_rx) = watch::channel(false);
            guest_store.set_on_confirm(move || {
                let _ = cancel_tx.send(true);
            });
            let guest_res = guest_with_cancel(guest_store.clone(), &host, &host.code, cancel_rx).await;
            let host_res = finish_host(host).await;
            assert_eq!(guest_res, Err(PairingError::Cancelled));
            assert!(host_res.is_err(), "host must not succeed when guest cancels before sending confirm");
            assert!(guest_store.records().is_empty(), "guest left a confirmed entry behind on cancel");
            assert!(host_store.records().is_empty(), "host left an entry behind on guest cancel");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_repair_preserves_existing_working_pairing() {
        let _serial = serial();
        let host_store = Arc::new(MemoryStore::new("Host", 90, b"h".to_vec()));
        let guest_store = Arc::new(MemoryStore::new("Guest", 91, b"g".to_vec()));
        let old_k = [0x42u8; 32];
        host_store.seed_pairing(guest_store.id(), old_k);
        guest_store.seed_pairing(host_store.id(), old_k);

        // Fail during confirm save on guest: both sides must restore old_k.
        {
            let host = start_host(host_store.clone(), fast_options()).await;
            guest_store.fail_once(FailPoint::Confirm);
            let guest_res = guest(guest_store.clone(), &host, &host.code).await;
            let host_res = finish_host(host).await;
            assert_eq!(guest_res, Err(PairingError::SaveFailed));
            assert!(host_res.is_err());

            let h = host_store.records();
            let g = guest_store.records();
            assert_eq!(h.len(), 1);
            assert_eq!(g.len(), 1);
            assert!(h[0].confirmed && h[0].k_pair == old_k, "host lost working pairing");
            assert!(g[0].confirmed && g[0].k_pair == old_k, "guest lost working pairing");
        }

        // Cancel mid-repair on host: both sides must still keep old_k.
        {
            let host = start_host(host_store.clone(), fast_options()).await;
            let cancel = host.cancel.clone();
            host_store.set_on_pending(move || {
                let _ = cancel.send(true);
            });
            let _ = guest(guest_store.clone(), &host, &host.code).await;
            assert_eq!(finish_host(host).await, Err(PairingError::Cancelled));

            let h = host_store.records();
            let g = guest_store.records();
            assert_eq!(h.len(), 1);
            assert_eq!(g.len(), 1);
            assert!(h[0].confirmed && h[0].k_pair == old_k, "host lost working pairing on cancel");
            assert!(g[0].confirmed && g[0].k_pair == old_k, "guest lost working pairing on cancel");
        }

        // Now complete a real re-pair: old_k is replaced with a fresh key.
        let host_store2 = Arc::new(MemoryStore::new("Host", 90, b"h".to_vec()));
        let guest_store2 = Arc::new(MemoryStore::new("Guest", 91, b"g".to_vec()));
        host_store2.seed_pairing(guest_store2.id(), old_k);
        guest_store2.seed_pairing(host_store2.id(), old_k);
        let host = start_host(host_store2.clone(), fast_options()).await;
        guest(guest_store2.clone(), &host, &host.code).await.unwrap();
        finish_host(host).await.unwrap();
        let h = host_store2.records();
        let g = guest_store2.records();
        assert_eq!(h.len(), 1);
        assert_eq!(g.len(), 1);
        assert!(h[0].confirmed && g[0].confirmed);
        assert_eq!(h[0].k_pair, g[0].k_pair);
        assert_ne!(h[0].k_pair, old_k);
    }

    #[test]
    fn malformed_hello_and_oversized_messages_are_rejected() {
        assert!(decode_hello(&[]).is_err());
        assert!(decode_hello(&[1u8; 10]).is_err());
        // Wrong version.
        let mut hello = vec![2u8; 1 + 32 + 1 + 4 + 32];
        hello[0] = 2;
        assert!(decode_hello(&hello).is_err());
        // Name length larger than the cap.
        let mut too_long = vec![0u8; 1 + 32 + 1 + 64 + 32];
        too_long[0] = HELLO_VERSION;
        too_long[33] = 255;
        assert!(decode_hello(&too_long).is_err());
        assert!(MAX_PAIR_MSG <= 1024);
    }

    #[test]
    fn names_from_other_devices_are_cleaned() {
        let id = crate::endpoint_id_from_secret(&[7u8; 32]);
        let hello = |name: &str| {
            let mut out = vec![HELLO_VERSION];
            out.extend_from_slice(id.as_bytes());
            out.push(name.len() as u8);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&[9u8; 32]);
            decode_hello(&out).unwrap().1
        };
        assert_eq!(hello("📱 Handy"), "📱 Handy");
        assert_eq!(hello("\u{202E}a\nb"), "a b");
        assert_eq!(hello("\u{200B}"), "Süvea");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delayed_host_confirm_read_does_not_end_one_sided() {
        let _serial = serial();
        struct ResetDelay;
        impl Drop for ResetDelay {
            fn drop(&mut self) {
                TEST_HOST_CONFIRM_READ_DELAY_MS.store(0, Ordering::SeqCst);
            }
        }
        let _reset = ResetDelay;
        // Force the host to lag 250ms behind before reading the guest's
        // `STATUS_CONFIRMED`. Under simultaneous confirm the guest closed
        // first and the host rolled back; strictly sequential confirm keeps
        // the guest waiting for the host's final message so both commit.
        TEST_HOST_CONFIRM_READ_DELAY_MS.store(250, Ordering::SeqCst);

        let host_store = Arc::new(MemoryStore::new("Slow Host", 95, b"h".to_vec()));
        let guest_store = Arc::new(MemoryStore::new("Fast Guest", 96, b"g".to_vec()));
        let host = start_host(host_store.clone(), fast_options()).await;
        let guest_peer = guest(guest_store.clone(), &host, &host.code)
            .await
            .expect("guest commits cleanly");
        let host_peer = finish_host(host).await.expect("host commits cleanly");

        assert_eq!(guest_peer.id, host_store.id());
        assert_eq!(host_peer.id, guest_store.id());
        let h = host_store.records();
        let g = guest_store.records();
        assert_eq!(h.len(), 1);
        assert_eq!(g.len(), 1);
        assert!(h[0].confirmed && g[0].confirmed);
        assert_eq!(h[0].k_pair, g[0].k_pair);
    }
}
