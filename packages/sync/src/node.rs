//! The [`SyncNode`] — the permanent authenticated P2P sync endpoint.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::presets::{self, Preset};
use iroh::protocol::Router;
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};

use crate::protocol::{refuse, run_exchange, ExchangeHandler, ALPN, EXCHANGE_TIMEOUT};
use crate::{Error, SyncStore};

/// A running P2P sync node: iroh endpoint + router + store.
pub struct SyncNode {
    endpoint: Endpoint,
    router: Router,
    store: Arc<dyn SyncStore>,
    paused: Arc<AtomicBool>,
}

impl SyncNode {
    /// Bind the permanent endpoint using the store's stable device key and
    /// start accepting authenticated exchanges (n0 preset: direct first,
    /// encrypted relay fallback).
    pub async fn start(store: Arc<dyn SyncStore>, paused: Arc<AtomicBool>) -> Result<Self, Error> {
        Self::start_with_preset(store, paused, presets::N0).await
    }

    /// Start with an explicit iroh [`Preset`]:
    /// - `presets::N0` — direct-first with n0 relay fallback (default);
    /// - `presets::N0DisableRelay` — strict direct/hole-punch only;
    /// - `presets::Minimal` — direct only, no address discovery; used by
    ///   in-process tests (dial via [`Self::endpoint_addr`]).
    pub async fn start_with_preset<P: Preset>(
        store: Arc<dyn SyncStore>,
        paused: Arc<AtomicBool>,
        preset: P,
    ) -> Result<Self, Error> {
        let identity = store.device_identity().map_err(Error::Store)?;
        let secret = SecretKey::from_bytes(&identity.secret_key);
        let endpoint = Endpoint::builder(preset)
            .secret_key(secret)
            .bind()
            .await
            .map_err(|e| Error::Start(e.to_string()))?;
        let handler = ExchangeHandler::new(store.clone(), paused.clone());
        let router = Router::builder(endpoint.clone())
            .accept(ALPN, handler)
            .spawn();
        Ok(Self {
            endpoint,
            router,
            store,
            paused,
        })
    }

    /// This device's permanent peer identity.
    pub fn peer_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    /// The current endpoint address (identity + currently known routes).
    /// Dialing this from a peer on the same network connects directly.
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.endpoint.addr()
    }

    /// Pause/resume the node's authorization gate. While paused, outgoing
    /// attempts are refused locally and incoming exchanges are closed without
    /// a reason.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    /// Initiate an authenticated snapshot exchange with a paired device.
    ///
    /// Refuses before opening a connection unless the remote id is paired.
    pub async fn exchange_with(
        &self,
        remote: impl Into<EndpointAddr>,
    ) -> Result<ExchangeReport, Error> {
        if self.paused.load(Ordering::SeqCst) {
            return Err(Error::Refused);
        }
        let remote_addr: EndpointAddr = remote.into();
        let remote_id = remote_addr.id;
        let paired = self.store.paired_devices().map_err(Error::Store)?;
        if !paired.iter().any(|p| p.id == remote_id && p.confirmed) {
            return Err(Error::Refused);
        }
        let conn = tokio::time::timeout(
            EXCHANGE_TIMEOUT,
            self.endpoint.connect(remote_addr, ALPN),
        )
        .await
        .map_err(|_| Error::Connect("connect timed out".into()))?
        .map_err(|e| Error::Connect(e.to_string()))?;

        let result = tokio::time::timeout(
            EXCHANGE_TIMEOUT,
            run_exchange(&self.store, &conn, true, &self.paused),
        )
        .await
        .map_err(|_| Error::Stream("exchange timed out".into()))?;

        match &result {
            Ok(_) => conn.close(0u32.into(), b""),
            Err(_) => refuse(&conn),
        }
        // Give the peer a moment to observe the close, but never hang on it.
        let _ = tokio::time::timeout(Duration::from_secs(1), conn.closed()).await;
        result
    }

    /// Shut the node down: stop accepting new connections and close the
    /// endpoint.
    pub async fn shutdown(&self) {
        let _ = self.router.shutdown().await;
    }
}

/// Outcome of a snapshot exchange.
#[derive(Debug)]
pub struct ExchangeReport {
    /// Bytes we sent to the peer.
    pub bytes_sent: usize,
    /// Bytes the peer sent us.
    pub bytes_received: usize,
}
