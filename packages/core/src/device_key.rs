//! Encryption without a passphrase: the `MEK` sealed by the phone's own key
//! storage. See `docs/09-security.md` §3.
//!
//! `devicekey.json` holds the `MEK` in a form only this phone can open. It
//! exists only while no passphrase is set. Setting one creates a new `MEK` and
//! removes this file, so the phone alone can no longer open the entries.
//!
//! The rule that matters most here: a new key is only ever created when there
//! is nothing yet that an older key protects. Every other problem is an error
//! the user can retry, never a silent fresh start and never plain text.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rand::rngs::SysRng;
use rand::TryRng;
use secrecy::{ExposeSecret, SecretBox};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::security::{generate_mek, mek_eq, write_atomic, Mek, SecurityError, MEK_LEN};

/// File name inside the data directory.
pub const DEVICE_KEY_FILE: &str = "devicekey.json";
const DEVICE_KEY_VERSION: u32 = 1;

/// The phone's secure key storage (Android Keystore, iOS keychain).
///
/// Each `id` names one key. Ids are never reused, so an old data file that was
/// kept aside stays readable after a fresh start.
pub trait DeviceKeyStore: Send + Sync {
    /// Create the key `id` and protect `secret` with it. The result is stored
    /// in a file and must be useless on any other device.
    fn protect(&self, id: &str, secret: &[u8]) -> Result<Vec<u8>, SecurityError>;
    /// Get back the secret passed to [`protect`](Self::protect).
    fn recover(&self, id: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityError>;
    /// Delete the key `id`. Best effort: a missing key is fine.
    fn delete(&self, id: &str);
}

#[derive(Serialize, Deserialize)]
struct DeviceKeyFile {
    version: u32,
    id: String,
    sealed: Vec<u8>,
}

/// The reminder check opens the data folder from its own thread. Without this
/// both could create a key at the same time and one would be lost.
static CREATE_GATE: Mutex<()> = Mutex::new(());

fn file_path(dir: &Path) -> PathBuf {
    dir.join(DEVICE_KEY_FILE)
}

fn read_file(dir: &Path) -> Result<Option<DeviceKeyFile>, SecurityError> {
    let bytes = match std::fs::read(file_path(dir)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(SecurityError::Storage),
    };
    let file: DeviceKeyFile =
        serde_json::from_slice(&bytes).map_err(|_| SecurityError::Storage)?;
    if file.version != DEVICE_KEY_VERSION {
        return Err(SecurityError::Storage);
    }
    Ok(Some(file))
}

fn recover_mek(keys: &dyn DeviceKeyStore, file: &DeviceKeyFile) -> Result<Mek, SecurityError> {
    let bytes = keys.recover(&file.id, &file.sealed)?;
    if bytes.len() != MEK_LEN {
        return Err(SecurityError::WrongKey);
    }
    Ok(SecretBox::init_with_mut(|key: &mut [u8; MEK_LEN]| {
        key.copy_from_slice(&bytes)
    }))
}

/// Get the `MEK` for `dir`, creating it on the first start.
///
/// `has_entries` is asked while holding the gate: when it returns true, a
/// missing key is an error, because a new key could not open those entries.
pub fn load_or_create(
    dir: &Path,
    keys: &dyn DeviceKeyStore,
    has_entries: impl FnOnce() -> bool,
) -> Result<Mek, SecurityError> {
    let _gate = CREATE_GATE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(file) = read_file(dir)? {
        return recover_mek(keys, &file);
    }
    if has_entries() {
        return Err(SecurityError::Storage);
    }

    let mut raw_id = [0u8; 8];
    SysRng.try_fill_bytes(&mut raw_id).expect("OS RNG failed");
    let id: String = raw_id.iter().map(|b| format!("{b:02x}")).collect();
    let mek = generate_mek();
    let sealed = keys.protect(&id, mek.expose_secret())?;
    let file = DeviceKeyFile {
        version: DEVICE_KEY_VERSION,
        id,
        sealed,
    };
    // Prove that what is on disk opens again before anything depends on it.
    let written = serde_json::to_vec_pretty(&file)
        .map_err(|_| SecurityError::Storage)
        .and_then(|json| write_atomic(file_path(dir), &json).map_err(|_| SecurityError::Storage))
        .and_then(|()| read_file(dir)?.ok_or(SecurityError::Storage))
        .and_then(|stored| recover_mek(keys, &stored));
    match written {
        Ok(stored) if mek_eq(&stored, &mek) => Ok(mek),
        other => {
            let _ = std::fs::remove_file(file_path(dir));
            keys.delete(&file.id);
            Err(other.err().unwrap_or(SecurityError::WrongKey))
        }
    }
}

/// Remove the device key once a passphrase protects the entries under a new
/// `MEK`. Best effort: a leftover opens nothing that is still in use.
pub fn forget(dir: &Path, keys: &dyn DeviceKeyStore) {
    let _gate = CREATE_GATE.lock().unwrap_or_else(|p| p.into_inner());
    if let Ok(Some(file)) = read_file(dir) {
        keys.delete(&file.id);
    }
    let _ = std::fs::remove_file(file_path(dir));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeKeys {
        items: Mutex<HashMap<String, Vec<u8>>>,
        /// Returns wrong bytes, like a faulty key storage.
        faulty: bool,
    }

    impl DeviceKeyStore for FakeKeys {
        fn protect(&self, id: &str, secret: &[u8]) -> Result<Vec<u8>, SecurityError> {
            self.items.lock().unwrap().insert(id.into(), secret.to_vec());
            Ok(b"sealed".to_vec())
        }
        fn recover(&self, id: &str, _: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityError> {
            if self.faulty {
                return Ok(Zeroizing::new(vec![0; MEK_LEN]));
            }
            let items = self.items.lock().unwrap();
            items
                .get(id)
                .map(|s| Zeroizing::new(s.clone()))
                .ok_or(SecurityError::WrongKey)
        }
        fn delete(&self, id: &str) {
            self.items.lock().unwrap().remove(id);
        }
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "suvea-devicekey-{name}-{}-{}",
            std::process::id(),
            SysRng.try_next_u64().expect("OS RNG failed")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn same_key_comes_back_and_never_sits_in_the_file() {
        let dir = test_dir("same");
        let keys = FakeKeys::default();
        let first = load_or_create(&dir, &keys, || false).unwrap();
        let again = load_or_create(&dir, &keys, || true).unwrap();
        assert!(mek_eq(&first, &again));

        let file = read_file(&dir).unwrap().unwrap();
        assert_eq!(file.sealed, b"sealed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn never_replaces_a_key_that_entries_may_need() {
        let dir = test_dir("keep");
        let keys = FakeKeys::default();
        // Entries without a key file.
        assert!(load_or_create(&dir, &keys, || true).is_err());
        assert!(!file_path(&dir).exists());

        // The key storage fails: the file must stay exactly as it was.
        load_or_create(&dir, &keys, || false).unwrap();
        let before = std::fs::read(file_path(&dir)).unwrap();
        let empty = FakeKeys::default();
        assert!(load_or_create(&dir, &empty, || false).is_err());
        assert_eq!(std::fs::read(file_path(&dir)).unwrap(), before);

        // A damaged file is an error too.
        std::fs::write(file_path(&dir), b"{oops").unwrap();
        assert!(load_or_create(&dir, &keys, || false).is_err());
        assert_eq!(std::fs::read(file_path(&dir)).unwrap(), b"{oops");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn faulty_storage_is_noticed_before_the_key_is_used() {
        let dir = test_dir("faulty");
        let keys = FakeKeys {
            faulty: true,
            ..Default::default()
        };
        assert!(load_or_create(&dir, &keys, || false).is_err());
        assert!(!file_path(&dir).exists());
        assert!(keys.items.lock().unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forget_removes_file_and_key() {
        let dir = test_dir("forget");
        let keys = FakeKeys::default();
        load_or_create(&dir, &keys, || false).unwrap();
        forget(&dir, &keys);
        assert!(!file_path(&dir).exists());
        assert!(keys.items.lock().unwrap().is_empty());
        forget(&dir, &keys);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
