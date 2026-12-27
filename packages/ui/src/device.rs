//! Versioned data container for `svea.loro`.
//!
//! The file holds the entries snapshot **and** the device state
//! (permanent Iroh secret key, device name, paired devices with their
//! `K_pair` and last-sync stamps) in one payload, so a single atomic write
//! covers both and the lock encryption covers both. Device state is never
//! part of `export_snapshot()` or of anything sent to another device.
//!
//! Layout (little-endian):
//!
//! ```text
//! magic "SVC1" | version u8 | state_len u32 | state JSON | entries snapshot
//! ```

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use menstrual_sync::{
    endpoint_id_from_secret, sanitize_device_name, DeviceIdentity, EndpointId,
    PairedDeviceRecord, SecretKey,
};

pub const CONTAINER_MAGIC: &[u8; 4] = b"SVC1";
pub const CONTAINER_VERSION: u8 = 1;
const HEADER_LEN: usize = 4 + 1 + 4;
/// Upper bound for the JSON device-state block (a safety limit against a
/// damaged length field, not a user-facing quota).
const MAX_STATE_BYTES: usize = 1024 * 1024;

/// One paired device as persisted inside the snapshot container.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPairing {
    /// Permanent endpoint id in hex.
    pub id: String,
    pub name: String,
    /// Per-pair secret `K_pair` in hex.
    pub k_pair: String,
    /// UTC timestamp `YYYY-MM-DD HH:MM` of the last successful exchange.
    pub last_sync: Option<String>,
    /// False while the pairing still awaits its final confirmation.
    pub confirmed: bool,
}

impl std::fmt::Debug for StoredPairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredPairing")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("last_sync", &self.last_sync)
            .field("confirmed", &self.confirmed)
            .field("k_pair", &"[REDACTED]")
            .finish()
    }
}

impl Drop for StoredPairing {
    fn drop(&mut self) {
        self.k_pair.zeroize();
    }
}

/// Device state stored next to the entries in `svea.loro`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceState {
    /// Permanent Iroh secret key in hex.
    pub secret_key: String,
    /// User-editable name of this device.
    pub name: String,
    pub paired: Vec<StoredPairing>,
}

impl std::fmt::Debug for DeviceState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceState")
            .field("name", &self.name)
            .field("paired", &self.paired)
            .field("secret_key", &"[REDACTED]")
            .finish()
    }
}

impl Drop for DeviceState {
    fn drop(&mut self) {
        self.secret_key.zeroize();
    }
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

fn from_hex<const N: usize>(text: &str) -> Result<[u8; N], &'static str> {
    let bytes = text.as_bytes();
    if bytes.len() != N * 2 {
        return Err("invalid hex length");
    }
    let nibble = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let mut out = [0u8; N];
    for i in 0..N {
        let hi = nibble(bytes[i * 2]).ok_or("invalid hex digit")?;
        let lo = nibble(bytes[i * 2 + 1]).ok_or("invalid hex digit")?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

impl StoredPairing {
    pub fn from_record(record: &PairedDeviceRecord) -> Self {
        Self {
            id: record.id.to_string(),
            name: sanitize_device_name(&record.name),
            k_pair: to_hex(&record.k_pair),
            last_sync: None,
            confirmed: record.confirmed,
        }
    }

    pub fn to_record(&self) -> Result<PairedDeviceRecord, &'static str> {
        let id: EndpointId = self
            .id
            .parse()
            .map_err(|_| "invalid paired device id")?;
        let k_pair = from_hex::<32>(&self.k_pair)?;
        Ok(PairedDeviceRecord {
            id,
            name: self.name.clone(),
            k_pair,
            confirmed: self.confirmed,
        })
    }
}

impl DeviceState {
    /// Generate a brand-new permanent device key.
    pub fn generate(name: &str) -> Self {
        let secret = SecretKey::generate();
        let mut bytes = secret.to_bytes();
        let secret_key = to_hex(&bytes);
        bytes.zeroize();
        Self {
            secret_key,
            name: sanitize_device_name(name),
            paired: Vec::new(),
        }
    }

    pub fn secret_bytes(&self) -> Result<Zeroizing<[u8; 32]>, &'static str> {
        Ok(Zeroizing::new(from_hex::<32>(&self.secret_key)?))
    }

    /// Validate every field so a damaged file fails before touching a store.
    pub fn validate(&self) -> Result<(), &'static str> {
        let secret = self.secret_bytes()?;
        // Deriving the id also proves the key is a valid Iroh secret key.
        let _ = endpoint_id_from_secret(&secret);
        for p in &self.paired {
            p.to_record()?;
        }
        Ok(())
    }

    pub fn identity(&self) -> Result<DeviceIdentity, &'static str> {
        let secret = self.secret_bytes()?;
        Ok(DeviceIdentity {
            secret_key: *secret,
            id: endpoint_id_from_secret(&secret),
            name: self.name.clone(),
        })
    }

    pub fn paired_records(&self) -> Result<Vec<PairedDeviceRecord>, &'static str> {
        self.paired.iter().map(StoredPairing::to_record).collect()
    }
}

/// Wrap the device state and entries bytes into the container.
pub fn encode_container(
    state: &DeviceState,
    entry_bytes: &[u8],
) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    state.validate()?;
    let json =
        Zeroizing::new(serde_json::to_vec(state).map_err(|_| "device state encode failed")?);
    if json.len() > MAX_STATE_BYTES || json.len() > u32::MAX as usize {
        return Err("device state too large");
    }
    let mut out = Vec::with_capacity(HEADER_LEN + json.len() + entry_bytes.len());
    out.extend_from_slice(CONTAINER_MAGIC);
    out.push(CONTAINER_VERSION);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(entry_bytes);
    Ok(Zeroizing::new(out))
}

/// Parse a container payload. Returns the device state and the entries
/// snapshot bytes for the CRDT layer.
pub fn decode_container(bytes: &[u8]) -> Result<(DeviceState, Vec<u8>), &'static str> {
    if bytes.len() < HEADER_LEN {
        return Err("container is truncated");
    }
    if &bytes[..4] != CONTAINER_MAGIC {
        return Err("not a Süvea container");
    }
    if bytes[4] != CONTAINER_VERSION {
        return Err("unsupported container version");
    }
    let state_len = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]) as usize;
    if state_len == 0 || state_len > MAX_STATE_BYTES {
        return Err("invalid device state length");
    }
    let state_end = HEADER_LEN
        .checked_add(state_len)
        .ok_or("invalid device state length")?;
    if state_end > bytes.len() {
        return Err("container is truncated");
    }
    let state: DeviceState = serde_json::from_slice(&bytes[HEADER_LEN..state_end])
        .map_err(|_| "device state is damaged")?;
    state.validate()?;
    Ok((state, bytes[state_end..].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_round_trips_state_and_entries() {
        let mut state = DeviceState::generate("Phone");
        let peer_key = [7u8; 32];
        let peer_id = endpoint_id_from_secret(&peer_key);
        let record = PairedDeviceRecord {
            id: peer_id,
            name: "Tablet".into(),
            k_pair: [9u8; 32],
            confirmed: true,
        };
        let mut stored = StoredPairing::from_record(&record);
        stored.last_sync = Some("2026-01-02 03:04".into());
        state.paired.push(stored.clone());

        let entries = b"entry-bytes";
        let bytes = encode_container(&state, entries).unwrap();
        assert!(bytes.starts_with(b"SVC1"));
        let (decoded, raw) = decode_container(&bytes).unwrap();
        assert_eq!(decoded, state);
        assert_eq!(raw, entries);
        assert_eq!(decoded.paired[0].to_record().unwrap(), record);
        assert_eq!(
            decoded.paired[0].last_sync.as_deref(),
            Some("2026-01-02 03:04")
        );
        assert!(decoded.identity().is_ok());
    }

    #[test]
    fn rejects_old_raw_bytes_bad_magic_version_and_truncation() {
        let state = DeviceState::generate("Phone");
        let good = encode_container(&state, b"entries").unwrap();

        // Bytes without the container are not accepted (no pre-release formats).
        assert!(decode_container(b"other raw bytes").is_err());

        let mut bad_version = good.to_vec();
        bad_version[4] = 99;
        assert!(decode_container(&bad_version).is_err());

        assert!(decode_container(&good[..4]).is_err());
        assert!(decode_container(&good[..HEADER_LEN + 1]).is_err());

        let mut huge_len = good.to_vec();
        huge_len[5..9].copy_from_slice(&(MAX_STATE_BYTES as u32 + 1).to_le_bytes());
        assert!(decode_container(&huge_len).is_err());

        let mut zero_len = good.to_vec();
        zero_len[5..9].copy_from_slice(&0u32.to_le_bytes());
        assert!(decode_container(&zero_len).is_err());

        // Damaged JSON state inside an otherwise valid header.
        let mut damaged = good.to_vec();
        damaged[HEADER_LEN] = b'!';
        assert!(decode_container(&damaged).is_err());
    }

    #[test]
    fn rejects_invalid_key_or_pairing_fields() {
        let mut state = DeviceState::generate("Phone");
        state.secret_key = "zz".repeat(32);
        assert!(encode_container(&state, b"").is_err());

        let mut state = DeviceState::generate("Phone");
        let peer_id = endpoint_id_from_secret(&[3u8; 32]);
        state.paired.push(StoredPairing {
            id: peer_id.to_string(),
            name: "Peer".into(),
            k_pair: "short".into(),
            last_sync: None,
            confirmed: true,
        });
        assert!(encode_container(&state, b"").is_err());

        let mut state = DeviceState::generate("Phone");
        state.paired.push(StoredPairing {
            id: "not-an-id".into(),
            name: "Peer".into(),
            k_pair: "00".repeat(32),
            last_sync: None,
            confirmed: false,
        });
        assert!(encode_container(&state, b"").is_err());
    }

    #[test]
    fn generated_device_keys_are_distinct_and_ids_match() {
        let a = DeviceState::generate("A");
        let b = DeviceState::generate("B");
        assert_ne!(a.secret_key, b.secret_key);
        let secret = a.secret_bytes().unwrap();
        assert_eq!(a.identity().unwrap().id, endpoint_id_from_secret(&secret));
    }

    #[test]
    fn debug_redacts_secrets_from_device_state_and_pairings() {
        let mut state = DeviceState::generate("Phone");
        let secret_hex = state.secret_key.clone();
        let peer_id = endpoint_id_from_secret(&[5u8; 32]);
        let stored = StoredPairing::from_record(&PairedDeviceRecord {
            id: peer_id,
            name: "Tablet".into(),
            k_pair: [0xEFu8; 32],
            confirmed: true,
        });
        let k_pair_hex = stored.k_pair.clone();
        state.paired.push(stored.clone());

        let state_dbg = format!("{state:?}");
        let pair_dbg = format!("{stored:?}");
        assert!(state_dbg.contains("[REDACTED]"));
        assert!(pair_dbg.contains("[REDACTED]"));
        assert!(
            !state_dbg.contains(&secret_hex),
            "DeviceState Debug leaked secret_key: {state_dbg}"
        );
        assert!(
            !state_dbg.contains(&k_pair_hex),
            "DeviceState Debug leaked k_pair: {state_dbg}"
        );
        assert!(
            !pair_dbg.contains(&k_pair_hex),
            "StoredPairing Debug leaked k_pair: {pair_dbg}"
        );
    }
}
