//! Authenticated snapshot exchange (spec §2.3, "Afterwards").
//!
//! One bidirectional stream per connection, ALPN [`ALPN`]. Before any entry
//! bytes are read or sent, both sides:
//!
//! 1. look the remote endpoint id up in the paired-device list;
//! 2. export connection keying material with `Connection::export_keying_material`;
//! 3. prove possession of `K_pair` with an HMAC bound to that keying material.
//!
//! The initiator sends a random challenge, the acceptor answers with its
//! proof, then the initiator answers with its own proof. A refusal always
//! closes the connection with the same empty reason, so an unknown, removed or
//! paused peer learns nothing about why it was closed.
//!
//! Only after both proofs verify does the initiator send its snapshot; the
//! acceptor imports it, sends its own snapshot back, and the initiator
//! imports it and acknowledges. Authorization is checked again before every
//! read/send/import, so a device removed while a connection is open is
//! refused immediately.

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::protocol::{AcceptError, ProtocolHandler};
use iroh::EndpointId;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::code::{hmac_sha256, random_32, verify_mac};
use crate::node::ExchangeReport;
use crate::{Error, PairedDeviceRecord, SyncStore};

/// ALPN protocol identifier for the authenticated Süvea exchange protocol.
/// Version 1 replaces the unauthenticated v0 protocol completely.
pub const ALPN: &[u8] = b"suvea-sync/1";

/// Upper bound for one exchange round (proof + data) on both calling and
/// accepting sides so a stalled or unreachable peer cannot hold resources.
pub const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum simultaneous incoming sync connections accepted at once. Excess
/// connections are refused silently with the uniform empty close reason.
pub const MAX_INCOMING_CONNECTIONS: usize = 8;

/// Test-only hook: delay (ms) before the acceptor reads the initiator's final
/// ack frame, forcing the timing that previously raced with initiator close.
#[cfg(test)]
static TEST_ACCEPTOR_FINAL_ACK_DELAY_MS: AtomicU64 = AtomicU64::new(0);

/// Safety cap for a single snapshot frame (64 MiB). Cycle logs are far
/// smaller; this only guards against corrupt length headers.
const MAX_FRAME_BYTES: u64 = 64 * 1024 * 1024;
/// Challenge / MAC length.
const AUTH_BYTES: usize = 32;
/// Label and context binding the keying material to this protocol version.
const KDF_LABEL: &[u8] = ALPN;
const KDF_CONTEXT: &[u8] = b"suvea-sync-auth";
const DOMAIN_ACCEPTOR: &[u8] = b"suvea-sync/1 acceptor";
const DOMAIN_INITIATOR: &[u8] = b"suvea-sync/1 initiator";

/// The uniform refusal close code/reason. Both failure modes use the exact
/// same bytes so no reason leaks.
pub(crate) const REFUSE_CODE: u32 = 0;

/// Close a connection without telling the remote why.
pub(crate) fn refuse(conn: &Connection) {
    conn.close(REFUSE_CODE.into(), b"");
}

/// Look up the remote id in the confirmed paired-device list. When `k_pair`
/// is given, the stored key must still be the same one used for
/// authentication, so a removal (or re-pair with a new key) rejects an
/// already-open connection.
fn authorized_record(
    store: &Arc<dyn SyncStore>,
    remote_id: EndpointId,
    k_pair: Option<&[u8; 32]>,
    paused: &Arc<AtomicBool>,
) -> Result<PairedDeviceRecord, Error> {
    if paused.load(Ordering::SeqCst) {
        return Err(Error::Refused);
    }
    let paired = store.paired_devices().map_err(Error::Store)?;
    let record = paired
        .into_iter()
        .find(|p| p.id == remote_id && p.confirmed)
        .ok_or(Error::Refused)?;
    if let Some(expected) = k_pair {
        if !verify_mac(expected, &record.k_pair) {
            return Err(Error::Refused);
        }
    }
    Ok(record)
}

/// Export 32 bytes of keying material bound to this TLS connection.
fn connection_keying_material(conn: &Connection) -> Result<Zeroizing<[u8; AUTH_BYTES]>, Error> {
    let mut km = Zeroizing::new([0u8; AUTH_BYTES]);
    conn.export_keying_material(&mut *km, KDF_LABEL, KDF_CONTEXT)
        .map_err(|_| Error::Refused)?;
    Ok(km)
}

fn proof_for(k_pair: &[u8; 32], domain: &[u8], km: &[u8; 32], challenge: &[u8; 32]) -> [u8; 32] {
    hmac_sha256(k_pair, &[domain, km, challenge])
}

/// Authenticate the connection and return the streams plus the remote record
/// and the key used (for later re-checks on the same connection).
async fn authenticate(
    store: &Arc<dyn SyncStore>,
    conn: &Connection,
    initiator: bool,
    paused: &Arc<AtomicBool>,
) -> Result<(SendStream, RecvStream, PairedDeviceRecord), Error> {
    let remote_id = conn.remote_id();
    let record = authorized_record(store, remote_id, None, paused)?;
    let km = connection_keying_material(conn)?;

    if initiator {
        let (send, recv) = conn.open_bi().await.map_err(Error::stream)?;
        let (mut send, mut recv) = (send, recv);
        let challenge = random_32();
        write_frame(&mut send, &challenge).await?;

        let peer_proof = read_frame_limited(&mut recv, AUTH_BYTES).await?;
        if peer_proof.len() != AUTH_BYTES {
            return Err(Error::Refused);
        }
        let expected = proof_for(&record.k_pair, DOMAIN_ACCEPTOR, &km, &challenge);
        if !verify_mac(&expected, &peer_proof) {
            return Err(Error::Refused);
        }
        // The pairing may have changed while we waited for the proof.
        let record = authorized_record(store, remote_id, Some(&record.k_pair), paused)?;
        let mine = proof_for(&record.k_pair, DOMAIN_INITIATOR, &km, &challenge);
        write_frame(&mut send, &mine).await?;
        Ok((send, recv, record))
    } else {
        let (send, recv) = conn.accept_bi().await.map_err(Error::stream)?;
        let (mut send, mut recv) = (send, recv);
        let challenge = read_frame_limited(&mut recv, AUTH_BYTES).await?;
        let challenge: [u8; AUTH_BYTES] = challenge
            .as_slice()
            .try_into()
            .map_err(|_| Error::Refused)?;
        let mine = proof_for(&record.k_pair, DOMAIN_ACCEPTOR, &km, &challenge);
        write_frame(&mut send, &mine).await?;

        let peer_proof = read_frame_limited(&mut recv, AUTH_BYTES).await?;
        if peer_proof.len() != AUTH_BYTES {
            return Err(Error::Refused);
        }
        let expected = proof_for(&record.k_pair, DOMAIN_INITIATOR, &km, &challenge);
        if !verify_mac(&expected, &peer_proof) {
            return Err(Error::Refused);
        }
        let record = authorized_record(store, remote_id, Some(&record.k_pair), paused)?;
        Ok((send, recv, record))
    }
}

/// Run the authenticated data phase. Kept separate so tests can remove a
/// device between authentication and the first data frame and observe the
/// immediate refusal on the already-open connection.
async fn exchange_authorized(
    store: &Arc<dyn SyncStore>,
    remote_id: EndpointId,
    k_pair: &[u8; 32],
    paused: &Arc<AtomicBool>,
    initiator: bool,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> Result<ExchangeReport, Error> {
    let check = || authorized_record(store, remote_id, Some(k_pair), paused);

    check()?;
    let mine = store.export_snapshot().map_err(Error::Store)?;
    check()?;
    // Both sides write their snapshot and read the peer's at the same time;
    // neither can deadlock on a full stream buffer.
    let (write_res, read_res) = tokio::join!(write_frame(send, &mine), read_frame(recv));
    write_res?;
    let theirs = read_res?;
    if paused.load(Ordering::SeqCst) {
        return Err(Error::Refused);
    }
    // Check authorization AND import under one store lock so a concurrent
    // "Remove" or "Delete all data" cannot let old entries back in.
    let _imported_new = store.import_authorized_snapshot(remote_id, k_pair, &theirs)?;
    check()?;
    // First ack (strictly sequential) confirms both sides imported cleanly
    // before either side marks the exchange as synced.
    if initiator {
        write_frame(send, &[]).await?;
        let _ = read_frame(recv).await?;
    } else {
        let _ = read_frame(recv).await?;
        write_frame(send, &[]).await?;
    }
    check()?;
    // Both initiating and accepting sides record "Last synced" atomically.
    store.mark_synced_authorized(remote_id, k_pair)?;
    // Final ack (strictly sequential) ensures the initiator never closes the
    // connection before the acceptor reads the initiator's final ack and
    // finishes its own send stream:
    //   initiator writes done -> acceptor reads done -> acceptor writes done
    //   & finishes stream -> initiator reads done & closes -> acceptor sees close.
    if initiator {
        write_frame(send, &[]).await?;
        let _ = read_frame(recv).await?;
    } else {
        #[cfg(test)]
        {
            let delay_ms = TEST_ACCEPTOR_FINAL_ACK_DELAY_MS.load(Ordering::SeqCst);
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
        }
        let _ = read_frame(recv).await?;
        write_frame(send, &[]).await?;
        let _ = send.finish();
    }
    Ok(ExchangeReport {
        bytes_sent: mine.len(),
        bytes_received: theirs.len(),
    })
}

/// Authenticate and exchange over an established connection. Used by the
/// dialer (`initiator = true`) and the accept handler.
pub(crate) async fn run_exchange(
    store: &Arc<dyn SyncStore>,
    conn: &Connection,
    initiator: bool,
    paused: &Arc<AtomicBool>,
) -> Result<ExchangeReport, Error> {
    let (mut send, mut recv, record) = authenticate(store, conn, initiator, paused).await?;
    let remote_id = record.id;
    let k_pair = Zeroizing::new(record.k_pair);
    exchange_authorized(
        store,
        remote_id,
        &k_pair,
        paused,
        initiator,
        &mut send,
        &mut recv,
    )
    .await
}

/// Write one `[u64 BE length][bytes]` frame.
pub(crate) async fn write_frame(send: &mut SendStream, bytes: &[u8]) -> Result<(), Error> {
    let mut len = [0u8; 8];
    len.copy_from_slice(&(bytes.len() as u64).to_be_bytes());
    send.write_all(&len).await.map_err(Error::stream)?;
    send.write_all(bytes).await.map_err(Error::stream)?;
    Ok(())
}

/// Read one frame: the length header, then exactly that many bytes.
pub(crate) async fn read_frame(recv: &mut RecvStream) -> Result<Vec<u8>, Error> {
    read_frame_limited(recv, MAX_FRAME_BYTES as usize).await
}

/// Read one frame with an explicit maximum payload size. The limit is
/// checked before allocating the body buffer.
async fn read_frame_limited(recv: &mut RecvStream, max: usize) -> Result<Vec<u8>, Error> {
    let mut len = [0u8; 8];
    recv.read_exact(&mut len)
        .await
        .map_err(|e| Error::BadFrame(format!("truncated frame header: {e}")))?;
    let len = u64::from_be_bytes(len);
    if len > max as u64 {
        return Err(Error::BadFrame(format!("frame too large: {len} bytes")));
    }
    let mut buf = vec![0u8; len as usize];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| Error::BadFrame(format!("truncated frame body: {e}")))?;
    Ok(buf)
}

/// Handles an incoming authenticated exchange connection.
#[derive(Clone)]
pub struct ExchangeHandler {
    pub(crate) store: Arc<dyn SyncStore>,
    pub(crate) paused: Arc<AtomicBool>,
    pub(crate) incoming_limit: Arc<Semaphore>,
    pub(crate) timeout: Duration,
}

impl ExchangeHandler {
    pub(crate) fn new(store: Arc<dyn SyncStore>, paused: Arc<AtomicBool>) -> Self {
        Self::with_limits(store, paused, MAX_INCOMING_CONNECTIONS, EXCHANGE_TIMEOUT)
    }

    pub(crate) fn with_limits(
        store: Arc<dyn SyncStore>,
        paused: Arc<AtomicBool>,
        max_incoming: usize,
        timeout: Duration,
    ) -> Self {
        Self {
            store,
            paused,
            incoming_limit: Arc::new(Semaphore::new(max_incoming)),
            timeout,
        }
    }
}

impl std::fmt::Debug for ExchangeHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExchangeHandler").finish_non_exhaustive()
    }
}

impl ProtocolHandler for ExchangeHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let Ok(_permit) = self.incoming_limit.clone().try_acquire_owned() else {
            refuse(&connection);
            return Ok(());
        };
        // Unknown, removed, paused, timed-out, and over-limit peers are all
        // closed the same way without leaking a reason.
        let result = tokio::time::timeout(
            self.timeout,
            run_exchange(&self.store, &connection, false, &self.paused),
        )
        .await;
        match result {
            Ok(Ok(_)) => {
                // The initiator closes after reading our final ack; bound the
                // wait so a stalled peer cannot pin a connection slot.
                let _ = tokio::time::timeout(Duration::from_secs(2), connection.closed()).await;
            }
            Ok(Err(_)) | Err(_) => {
                refuse(&connection);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStore;
    use crate::SyncStore;
    use iroh::endpoint::presets;
    use iroh::Endpoint;

    #[tokio::test(flavor = "multi_thread")]
    async fn frame_length_limit_is_enforced_before_allocating() {
        let server_ep = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let addr = server_ep.addr();
        let server = tokio::spawn(async move {
            let incoming = server_ep.accept().await.unwrap();
            let conn = incoming.accept().unwrap().await.unwrap();
            let (_s1, mut r1) = conn.accept_bi().await.unwrap();
            let res_max = read_frame(&mut r1).await;
            let (_s2, mut r2) = conn.accept_bi().await.unwrap();
            let res_plus_one = read_frame(&mut r2).await;
            conn.close(0u32.into(), b"");
            server_ep.close().await;
            (res_max, res_plus_one)
        });

        let client_ep = Endpoint::builder(presets::Minimal).bind().await.unwrap();
        let conn = client_ep.connect(addr, ALPN).await.unwrap();
        // Send an absurd u64::MAX length header with no body: must reject
        // immediately before attempting to allocate.
        let (mut s1, _r1) = conn.open_bi().await.unwrap();
        s1.write_all(&u64::MAX.to_be_bytes()).await.unwrap();
        let _ = s1.finish();
        // Send MAX_FRAME_BYTES + 1: must also reject as BadFrame.
        let (mut s2, _r2) = conn.open_bi().await.unwrap();
        s2.write_all(&(MAX_FRAME_BYTES + 1).to_be_bytes()).await.unwrap();
        let _ = s2.finish();

        let (res_max, res_plus_one) =
            tokio::time::timeout(std::time::Duration::from_secs(10), server)
                .await
                .expect("reader did not hang")
                .unwrap();
        assert!(
            matches!(res_max, Err(Error::BadFrame(_))),
            "u64::MAX header must fail as BadFrame: {res_max:?}"
        );
        assert!(
            matches!(res_plus_one, Err(Error::BadFrame(_))),
            "MAX_FRAME_BYTES+1 header must fail as BadFrame: {res_plus_one:?}"
        );
        conn.close(0u32.into(), b"");
        client_ep.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn device_removed_after_authentication_is_refused_on_open_connection() {
        let store_a = Arc::new(MemoryStore::new("A", 1, b"a".to_vec()));
        let store_b = Arc::new(MemoryStore::new("B", 2, b"b".to_vec()));
        let k = [8u8; 32];
        store_a.seed_pairing(store_b.id(), k);
        store_b.seed_pairing(store_a.id(), k);
        let a_id = store_a.id();

        let sa: Arc<dyn SyncStore> = store_a.clone();
        let sb: Arc<dyn SyncStore> = store_b.clone();
        let paused = Arc::new(AtomicBool::new(false));

        let ep_b = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_b.identity().secret_key))
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let addr_b = ep_b.addr();
        let sb_task = sb.clone();
        let paused_b = paused.clone();
        let store_b_task = store_b.clone();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let incoming = ep_b.accept().await.expect("incoming");
            let conn = incoming.accept().unwrap().await.unwrap();
            let (mut send, mut recv, _record) = authenticate(&sb_task, &conn, false, &paused_b)
                .await
                .expect("acceptor authenticates");
            // Wait until the initiator also finished authenticating on this
            // same open connection, then remove the device.
            let _ = ready_rx.await;
            store_b_task.remove_pairing(a_id).unwrap();
            let res = exchange_authorized(
                &sb_task, a_id, &k, &paused_b, false, &mut send, &mut recv,
            )
            .await;
            (store_b_task.snapshot_bytes(), res)
        });

        let ep_a = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_a.identity().secret_key))
            .bind()
            .await
            .unwrap();
        let conn_a = ep_a.connect(addr_b, ALPN).await.unwrap();
        let client = authenticate(&sa, &conn_a, true, &paused).await;
        assert!(client.is_ok(), "authentication itself succeeds before removal");
        let _ = ready_tx.send(());
        let (b_snapshot, server_res) = server.await.unwrap();
        assert!(
            matches!(server_res, Err(Error::Refused)),
            "removed device must be refused on the open connection: {server_res:?}"
        );
        assert_eq!(b_snapshot, b"b", "no entry was imported after removal");
        ep_a.close().await;
        conn_a.close(0u32.into(), b"");
    }

    #[test]
    fn proof_domains_differ_between_roles() {
        let key = [7u8; 32];
        let km = [9u8; 32];
        let challenge = [11u8; 32];
        let initiator = proof_for(&key, DOMAIN_INITIATOR, &km, &challenge);
        let acceptor = proof_for(&key, DOMAIN_ACCEPTOR, &km, &challenge);
        assert_ne!(initiator, acceptor);
        assert!(verify_mac(&initiator, &initiator));
        assert!(!verify_mac(&initiator, &acceptor));
        // Different connection keying material changes the proof.
        let other_km = proof_for(&key, DOMAIN_INITIATOR, &[10u8; 32], &challenge);
        assert_ne!(initiator, other_km);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn incoming_exchange_times_out_in_proof_and_data_phases() {
        use iroh::protocol::Router;

        let store_a = Arc::new(MemoryStore::new("A", 21, b"a".to_vec()));
        let store_b = Arc::new(MemoryStore::new("B", 22, b"b".to_vec()));
        let k = [13u8; 32];
        store_a.seed_pairing(store_b.id(), k);
        store_b.seed_pairing(store_a.id(), k);

        let sa: Arc<dyn SyncStore> = store_a.clone();
        let sb: Arc<dyn SyncStore> = store_b.clone();
        let paused = Arc::new(AtomicBool::new(false));
        let short_timeout = Duration::from_millis(250);

        let ep_b = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_b.identity().secret_key))
            .bind()
            .await
            .unwrap();
        let addr_b = ep_b.addr();
        let handler = ExchangeHandler::with_limits(
            sb,
            paused.clone(),
            MAX_INCOMING_CONNECTIONS,
            short_timeout,
        );
        let router = Router::builder(ep_b.clone()).accept(ALPN, handler).spawn();

        let ep_a = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_a.identity().secret_key))
            .bind()
            .await
            .unwrap();

        // 1. Stall during the proof phase (connect and send nothing): acceptor
        //    must close the connection promptly when its timeout fires.
        let conn1 = ep_a.connect(addr_b.clone(), ALPN).await.unwrap();
        let (_s1, _r1) = conn1.open_bi().await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), conn1.closed())
            .await
            .expect("acceptor must time out stalled proof phase");

        // 2. Complete authentication proof, then stall during the data phase
        //    (never send snapshot frame): acceptor must close on timeout.
        let conn2 = ep_a.connect(addr_b, ALPN).await.unwrap();
        let (_send2, _recv2, _) = authenticate(&sa, &conn2, true, &paused)
            .await
            .expect("auth succeeds before data stall");
        tokio::time::timeout(Duration::from_secs(3), conn2.closed())
            .await
            .expect("acceptor must time out stalled data phase");

        ep_a.close().await;
        let _ = router.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn incoming_connection_limit_refuses_excess_simultaneous_connections() {
        use iroh::protocol::Router;

        let store_a = Arc::new(MemoryStore::new("A", 31, b"a".to_vec()));
        let store_b = Arc::new(MemoryStore::new("B", 32, b"b".to_vec()));
        let k = [14u8; 32];
        store_a.seed_pairing(store_b.id(), k);
        store_b.seed_pairing(store_a.id(), k);

        let sa: Arc<dyn SyncStore> = store_a.clone();
        let sb: Arc<dyn SyncStore> = store_b.clone();
        let paused = Arc::new(AtomicBool::new(false));

        let ep_b = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_b.identity().secret_key))
            .bind()
            .await
            .unwrap();
        let addr_b = ep_b.addr();
        let handler = ExchangeHandler::with_limits(
            sb,
            paused.clone(),
            2, // Allow at most 2 simultaneous incoming connections.
            Duration::from_secs(5),
        );
        let router = Router::builder(ep_b.clone()).accept(ALPN, handler).spawn();

        let ep_a = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_a.identity().secret_key))
            .bind()
            .await
            .unwrap();

        // Hold both incoming slots open (authenticated, waiting on data).
        let conn1 = ep_a.connect(addr_b.clone(), ALPN).await.unwrap();
        let (_s1, _r1, _) = authenticate(&sa, &conn1, true, &paused).await.unwrap();
        let conn2 = ep_a.connect(addr_b.clone(), ALPN).await.unwrap();
        let (_s2, _r2, _) = authenticate(&sa, &conn2, true, &paused).await.unwrap();

        // A 3rd simultaneous connection exceeds the cap and is refused right away.
        let conn3 = ep_a.connect(addr_b.clone(), ALPN).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), conn3.closed())
            .await
            .expect("3rd simultaneous connection must be refused immediately");

        // Release the held slots; a new exchange now succeeds.
        conn1.close(0u32.into(), b"");
        conn2.close(0u32.into(), b"");
        tokio::time::sleep(Duration::from_millis(100)).await;

        let conn4 = ep_a.connect(addr_b, ALPN).await.unwrap();
        let report = run_exchange(&sa, &conn4, true, &paused)
            .await
            .expect("exchange succeeds once slots free up");
        assert!(report.bytes_received > 0);
        conn4.close(0u32.into(), b"");

        ep_a.close().await;
        let _ = router.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delayed_acceptor_final_ack_read_still_completes_cleanly() {
        struct ResetDelay;
        impl Drop for ResetDelay {
            fn drop(&mut self) {
                TEST_ACCEPTOR_FINAL_ACK_DELAY_MS.store(0, Ordering::SeqCst);
            }
        }
        let _reset = ResetDelay;
        TEST_ACCEPTOR_FINAL_ACK_DELAY_MS.store(250, Ordering::SeqCst);

        let store_a = Arc::new(MemoryStore::new("Initiator", 41, b"from-a".to_vec()));
        let store_b = Arc::new(MemoryStore::new("Acceptor", 42, b"from-b".to_vec()));
        let k = [15u8; 32];
        store_a.seed_pairing(store_b.id(), k);
        store_b.seed_pairing(store_a.id(), k);

        let sa: Arc<dyn SyncStore> = store_a.clone();
        let sb: Arc<dyn SyncStore> = store_b.clone();
        let paused = Arc::new(AtomicBool::new(false));

        let ep_b = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_b.identity().secret_key))
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let addr_b = ep_b.addr();
        let sb_task = sb.clone();
        let paused_b = paused.clone();
        let server = tokio::spawn(async move {
            let incoming = ep_b.accept().await.unwrap();
            let conn = incoming.accept().unwrap().await.unwrap();
            let res = run_exchange(&sb_task, &conn, false, &paused_b).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
            ep_b.close().await;
            res
        });

        let ep_a = Endpoint::builder(presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&store_a.identity().secret_key))
            .bind()
            .await
            .unwrap();
        let conn_a = ep_a.connect(addr_b, ALPN).await.unwrap();
        let client_res = run_exchange(&sa, &conn_a, true, &paused).await;
        conn_a.close(0u32.into(), b"");
        let server_res = server.await.unwrap();
        ep_a.close().await;

        assert!(client_res.is_ok(), "initiator failed: {client_res:?}");
        assert!(server_res.is_ok(), "acceptor failed under delayed final ack: {server_res:?}");
        assert_eq!(store_a.sync_marks(store_b.id()), 1);
        assert_eq!(store_b.sync_marks(store_a.id()), 1);
    }
}
