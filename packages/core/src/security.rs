//! M1 key hierarchy and encryption-at-rest for Süvea. See `docs/09-security.md`.
//!
//! - Random 256-bit **MEK** ([`Mek`]) from `SysRng` — the *only* snapshot/DB key.
//!   The passphrase never touches the database directly.
//! - **Dual wrap**: [`PinWrap`] (`W_pin`: Argon2id(PIN) → AES-256-GCM) plus
//!   [`BiometricWrapStore`] (`W_bio`: a platform keystore). **Either** path
//!   unwraps the MEK, giving biometric convenience and a PIN fallback.
//! - [`KeyMeta`] is `keymeta.json`: salt + Argon2id params + `W_pin` + version.
//!   It lives *outside* the encrypted store — the store can't be opened without
//!   the MEK, so the salt can't live inside it.
//! - [`SnapshotCipher`] encrypts the entries snapshot under the MEK. This is the
//!   primary at-rest boundary: the bytes Iroh ships are ciphertext.
//!
//! **No FFI key transfer.** Suvea is a single Rust codebase, so the MEK never
//! crosses a C-ABI boundary. Zeroization discipline applies to the staging
//! bytes the platform shim hands to `core` and to any [`Session`] on lock.

use argon2::{Algorithm, Argon2, Params, Version};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::Aes256Gcm;
use rand::rngs::SysRng;
use secrecy::ExposeSecret;
use rand::TryRng;
use secrecy::SecretBox;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

/// MEK length in bytes (256-bit).
pub const MEK_LEN: usize = 32;
/// Argon2id salt length in bytes.
pub const SALT_LEN: usize = 16;
/// AES-256-GCM nonce length in bytes.
pub const NONCE_LEN: usize = 12;
/// Current `keymeta.json` format version.
pub const KEY_META_VERSION: u32 = 1;
/// Minimum length for a new/changed passphrase, counted in Unicode characters.
pub const MIN_PASSPHRASE_CHARS: usize = 6;
/// Hard cap for the persisted retry delay (15 minutes).
pub const MAX_RETRY_DELAY_SECS: u64 = 15 * 60;
/// Cap the persisted failure counter so it cannot overflow or grow forever.
pub const MAX_FAIL_COUNT: u32 = 20;
/// Magic prefix identifying an encrypted snapshot (`SVE1`).
pub const SNAPSHOT_MAGIC: &[u8; 4] = b"SVE1";
/// Minimum accepted Argon2id memory cost (4 MiB in KiB).
pub const MIN_ARGON2_MEMORY_KIB: u32 = 4 * 1024;
/// Maximum accepted Argon2id memory cost (256 MiB in KiB).
pub const MAX_ARGON2_MEMORY_KIB: u32 = 256 * 1024;
/// Minimum accepted Argon2id time cost (iterations).
pub const MIN_ARGON2_TIME: u32 = 1;
/// Maximum accepted Argon2id time cost (iterations).
pub const MAX_ARGON2_TIME: u32 = 20;
/// Minimum accepted Argon2id parallelism (lanes).
pub const MIN_ARGON2_PARALLELISM: u16 = 1;
/// Maximum accepted Argon2id parallelism (lanes).
pub const MAX_ARGON2_PARALLELISM: u16 = 16;

/// 256-bit Master Encryption Key. [`SecretBox`] redacts `Debug`/`Display` and
/// zeroizes on drop. Never `Clone`, never `Serialize`.
pub type Mek = SecretBox<[u8; MEK_LEN]>;

/// Generate a fresh random MEK from the OS CSPRNG directly inside heap
/// memory owned by [`SecretBox`], avoiding any unzeroized stack copy.
pub fn generate_mek() -> Mek {
    SecretBox::init_with_mut(|key: &mut [u8; MEK_LEN]| {
        SysRng.try_fill_bytes(key).expect("OS RNG failed")
    })
}

/// Constant-time equality check between two [`Mek`] values without exposing
/// raw key bytes outside `menstrual_core`.
pub fn mek_eq(a: &Mek, b: &Mek) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.expose_secret().iter().zip(b.expose_secret().iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Validate Argon2id parameters from `keymeta.json` against sensible lower and
/// upper limits before Argon2id allocates any memory.
pub fn validate_argon2_config(cfg: &Argon2Config) -> Result<(), SecurityError> {
    if !(MIN_ARGON2_MEMORY_KIB..=MAX_ARGON2_MEMORY_KIB).contains(&cfg.memory_cost)
        || !(MIN_ARGON2_TIME..=MAX_ARGON2_TIME).contains(&cfg.time_cost)
        || !(MIN_ARGON2_PARALLELISM..=MAX_ARGON2_PARALLELISM).contains(&cfg.parallelism)
    {
        return Err(SecurityError::InvalidParams);
    }
    let min_for_lanes = 8u32.saturating_mul(cfg.parallelism as u32);
    if cfg.memory_cost < min_for_lanes {
        return Err(SecurityError::InvalidParams);
    }
    Ok(())
}

/// Argon2id parameters (stored in `keymeta.json`; read back on every unlock).
///
/// `memory_cost` is in KiB. The spec ships `m=32 MiB, t=3, p=1` on low-end
/// targets and `m=64 MiB, t=3, p=4` on flagships — but **stores whatever was
/// used** and never hardcodes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Argon2Config {
    pub memory_cost: u32,
    pub time_cost: u32,
    pub parallelism: u16,
}

impl Default for Argon2Config {
    fn default() -> Self {
        Self {
            memory_cost: 32 * 1024, // 32 MiB
            time_cost: 3,
            parallelism: 1,
        }
    }
}

/// Errors from all lock / key operations.
///
/// Callers must not distinguish "wrong PIN" from "corrupt `W_pin` blob" in
/// user-facing text (spec §6 Flow C); [`SecurityError::WrongPin`] covers both,
/// so a timing/branch asymmetry can't leak which failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityError {
    /// The supplied PIN did not decrypt `W_pin` (wrong PIN or corrupt blob).
    WrongPin,
    /// The MEK did not decrypt the snapshot/cache (wrong key or tampered data).
    WrongKey,
    /// Biometrics could not be used on this device or were invalidated
    /// (e.g. re-enrolled). The user should route to the PIN path.
    BiometricsUnavailable,
    /// No biometric backend is linked for this platform yet.
    BackendNotConfigured,
    /// Argon2id parameters are out of the valid range.
    InvalidParams,
    /// `keymeta.json` could not be read, written, or parsed. Fail closed:
    /// callers must not unlock without intact metadata.
    Storage,
    /// A new or changed passphrase is shorter than the minimum.
    PassphraseTooShort,
    /// Too many failed passphrase attempts: wait this many seconds first.
    RetryAfter(u64),
}

impl std::fmt::Display for SecurityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecurityError::WrongPin => write!(f, "wrong pin"),
            SecurityError::WrongKey => write!(f, "wrong key"),
            SecurityError::BiometricsUnavailable => write!(f, "biometrics unavailable"),
            SecurityError::BackendNotConfigured => write!(f, "biometric backend not configured"),
            SecurityError::InvalidParams => write!(f, "invalid argon2 parameters"),
            SecurityError::Storage => write!(f, "key storage unavailable"),
            SecurityError::PassphraseTooShort => write!(f, "passphrase too short"),
            SecurityError::RetryAfter(secs) => write!(f, "try again in {secs} seconds"),
        }
    }
}

impl std::error::Error for SecurityError {}

/// The `W_pin` blob: `(nonce ‖ AES-256-GCM_KEK(MEK) ‖ tag)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinWrap {
    /// Random per-wrap nonce.
    pub nonce: [u8; NONCE_LEN],
    /// AES-256-GCM ciphertext + tag over the MEK.
    pub ciphertext: Vec<u8>,
}

/// Platform biometric authenticator kind, when the OS tells us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiometricKind {
    FaceId,
    TouchId,
    Fingerprint,
    Face,
    Generic,
}

/// Whether biometric unlock can be used on this phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiometricAvailability {
    /// Strong biometrics are present and enrolled.
    Available(BiometricKind),
    /// Biometric hardware is present, but nothing is enrolled on the phone yet.
    NotEnrolled(BiometricKind),
    /// No strong biometric hardware or OS support on this device.
    Unavailable,
}

/// Errors returned by the platform biometric keystore during wrap/unwrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiometricError {
    /// The user cancelled or dismissed the prompt.
    Cancelled,
    /// Biometrics changed on the phone (new enrollment invalidated the key).
    Invalidated,
    /// The biometric key or keychain item is no longer present.
    KeyMissing,
    /// Too many failed biometric attempts (temporary or permanent OS lockout).
    Lockout,
    /// No biometrics are enrolled on the phone.
    NotEnrolled,
    /// Biometric hardware or OS support is unavailable.
    Unavailable,
    /// Any other platform failure.
    Failed,
}

impl std::fmt::Display for BiometricError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BiometricError::Cancelled => write!(f, "biometric prompt cancelled"),
            BiometricError::Invalidated => write!(f, "biometric key invalidated"),
            BiometricError::KeyMissing => write!(f, "biometric key missing"),
            BiometricError::Lockout => write!(f, "biometrics locked out"),
            BiometricError::NotEnrolled => write!(f, "no biometrics enrolled"),
            BiometricError::Unavailable => write!(f, "biometrics unavailable"),
            BiometricError::Failed => write!(f, "biometric operation failed"),
        }
    }
}

impl std::error::Error for BiometricError {}

/// Localized strings shown inside the OS biometric prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiometricPromptText {
    pub title: String,
    pub subtitle: String,
    pub cancel: String,
}

/// Biometric wrap metadata persisted inside `keymeta.json` when biometric
/// unlock is enabled.
///
/// Each `id` is a random hex identifier that is never reused across
/// re-enrollment or key rotation. On Android, `sealed` holds `IV (12B) ‖
/// AES-256-GCM ciphertext + tag`; on iOS, the keychain stores the `MEK`
/// directly so `sealed` is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiometricRecord {
    pub id: String,
    pub sealed: Vec<u8>,
}

/// Generate a fresh random identifier for a biometric key/item.
pub fn generate_biometric_id() -> String {
    let mut raw = [0u8; 8];
    SysRng.try_fill_bytes(&mut raw).expect("OS RNG failed");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// Clone a [`Mek`] directly into a new heap-allocated [`SecretBox`] without
/// creating an unzeroized stack copy. Used to pass the key to an off-thread
/// biometric wrap without holding the store mutex while the prompt is open.
pub fn clone_mek(mek: &Mek) -> Mek {
    SecretBox::init_with_mut(|dst: &mut [u8; MEK_LEN]| {
        dst.copy_from_slice(mek.expose_secret());
    })
}

/// Construct a [`Mek`] directly inside heap-allocated [`SecretBox`] storage
/// from a 32-byte slice (e.g. decrypted bytes returned by a platform keystore).
pub fn mek_from_slice(bytes: &[u8]) -> Result<Mek, SecurityError> {
    if bytes.len() != MEK_LEN {
        return Err(SecurityError::WrongKey);
    }
    Ok(SecretBox::init_with_mut(|dst: &mut [u8; MEK_LEN]| {
        dst.copy_from_slice(bytes);
    }))
}

/// Scope-bound access to the raw bytes of a [`Mek`] for platform keystore
/// wrapping without requiring callers outside `menstrual_core` to depend on
/// `secrecy`.
pub fn with_mek_bytes<R>(mek: &Mek, f: impl FnOnce(&[u8; MEK_LEN]) -> R) -> R {
    f(mek.expose_secret())
}

/// Platform biometric key storage (Android Keystore + `BiometricPrompt`
/// `CryptoObject`, iOS Keychain `biometryCurrentSet`).
///
/// Implementations must release the key only after strong biometric
/// authentication and must never fall back to device PIN/passcode or weak
/// biometrics.
pub trait BiometricKeyStore: Send + Sync {
    /// Query whether strong biometrics are available and what kind the phone
    /// has.
    fn availability(&self) -> BiometricAvailability;

    /// Protect `mek` under a newly created biometric-bound key named `id`,
    /// requiring one successful biometric prompt. Returns the bytes to store
    /// in [`BiometricRecord::sealed`].
    fn wrap(
        &self,
        id: &str,
        mek: &Mek,
        prompt: &BiometricPromptText,
    ) -> Result<Vec<u8>, BiometricError>;

    /// Prompt the user for biometrics and recover the `MEK` stored under `id`.
    fn unwrap(
        &self,
        id: &str,
        sealed: &[u8],
        prompt: &BiometricPromptText,
    ) -> Result<Mek, BiometricError>;

    /// Delete the biometric key/item `id`. Best effort: missing keys are fine.
    fn delete(&self, id: &str);
}

/// `keymeta.json` contents. Holds `W_pin ‖ salt ‖ {m, t, p, version}` and
/// optional biometric wrap metadata (`bio`, `None` when off or on desktop).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyMeta {
    pub version: u32,
    pub salt: [u8; SALT_LEN],
    pub argon2: Argon2Config,
    pub pin: PinWrap,
    /// Consecutive failed passphrase attempts (persisted retry delay).
    pub fail_count: u32,
    /// Unix seconds before which another passphrase attempt is refused.
    pub next_allowed_at: u64,
    /// Optional biometric wrap metadata (phones only, off by default).
    #[serde(default)]
    pub bio: Option<BiometricRecord>,
}

/// Platform shim for the biometric keystore (`W_bio`).
///
/// Implemented per platform in M3 (iOS keychain ACL item, Android keystore
/// `AES-GCM` key). Core ships a test double ([`BioTestDouble`]) so the
/// dual-unwrap logic can be verified without a device.
pub trait BiometricWrapStore {
    /// Unwrap the MEK from the platform keystore.
    ///
    /// Return [`SecurityError::BiometricsUnavailable`] if the item is missing or
    /// was invalidated by a biometric re-enrollment — the caller routes to PIN.
    fn unwrap(&self) -> Result<Mek, SecurityError>;
    /// Wrap a freshly generated MEK into the platform keystore (setup, rotation,
    /// self-heal re-enrollment).
    fn wrap(&self, mek: &Mek) -> Result<(), SecurityError>;
}

/// Derive the 32-byte key-encryption key `Argon2id(PIN, salt, m, t, p)`.
///
/// Validates [`Argon2Config`] against [`validate_argon2_config`] before Argon2
/// allocates any memory, and returns the key wrapped in [`Zeroizing`].
fn derive_kek(
    pin: &[u8],
    salt: &[u8; SALT_LEN],
    cfg: &Argon2Config,
) -> Result<Zeroizing<[u8; MEK_LEN]>, SecurityError> {
    validate_argon2_config(cfg)?;
    let params = Params::new(cfg.memory_cost, cfg.time_cost, cfg.parallelism as u32, None)
        .map_err(|_| SecurityError::InvalidParams)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; MEK_LEN]);
    argon
        .hash_password_into(pin, salt, &mut *key)
        .map_err(|_| SecurityError::InvalidParams)?;
    Ok(key)
}

/// Wrap the MEK under `W_pin`: derive the KEK from the PIN and AES-256-GCM it.
fn wrap_pin(
    mek: &Mek,
    pin: &[u8],
    salt: &[u8; SALT_LEN],
    cfg: &Argon2Config,
) -> Result<KeyMeta, SecurityError> {
    let kek = derive_kek(pin, salt, cfg)?;
    let nonce = random_nonce();
    let cipher = Aes256Gcm::new_from_slice(&*kek).map_err(|_| SecurityError::InvalidParams)?;
    let ciphertext = cipher
        .encrypt(&nonce.into(), &mek.expose_secret()[..])
        .map_err(|_| SecurityError::InvalidParams)?;
    Ok(KeyMeta {
        version: KEY_META_VERSION,
        salt: *salt,
        argon2: *cfg,
        pin: PinWrap { nonce, ciphertext },
        fail_count: 0,
        next_allowed_at: 0,
        bio: None,
    })
}

/// Unwrap the MEK from a `W_pin` blob using the supplied PIN.
///
/// Returns [`SecurityError::WrongPin`] on a tag failure (wrong PIN or tampered
/// blob) — indistinguishable from the caller on purpose.
pub fn unwrap_pin(meta: &KeyMeta, pin: &[u8]) -> Result<Mek, SecurityError> {
    let kek = derive_kek(pin, &meta.salt, &meta.argon2)?;
    let cipher = Aes256Gcm::new_from_slice(&*kek).map_err(|_| SecurityError::InvalidParams)?;
    let bytes = Zeroizing::new(
        cipher
            .decrypt(&meta.pin.nonce.into(), meta.pin.ciphertext.as_slice())
            .map_err(|_| SecurityError::WrongPin)?,
    );
    if bytes.len() != MEK_LEN {
        return Err(SecurityError::WrongPin);
    }
    Ok(SecretBox::init_with_mut(|arr: &mut [u8; MEK_LEN]| arr.copy_from_slice(&bytes)))
}

/// Wraps + unwraps the MEK through the two independent paths and combines them.
///
/// Either [`BiometricWrapStore`] or `W_pin` alone is sufficient to unlock.
pub struct KeyManager {
    meta: KeyMeta,
    bio: Box<dyn BiometricWrapStore>,
}

impl KeyManager {
    /// Build a key manager from an existing [`KeyMeta`] and the platform
    /// biometric backend.
    pub fn new(meta: KeyMeta, bio: Box<dyn BiometricWrapStore>) -> Self {
        Self { meta, bio }
    }

    /// Unwrap the MEK, trying biometrics first and falling back to the PIN.
    ///
    /// A biometric failure (missing / invalidated) routes to the PIN path; a
    /// PIN failure returns [`SecurityError::WrongPin`].
    pub fn unlock(&self, pin: &[u8]) -> Result<Mek, SecurityError> {
        match self.bio.unwrap() {
            Ok(mek) => Ok(mek),
            Err(SecurityError::BiometricsUnavailable) | Err(SecurityError::BackendNotConfigured) => {
                unwrap_pin(&self.meta, pin)
            }
            // Any other biometric error (e.g. WrongKey from a corrupt blob) also
            // falls through to the PIN path so neither leaks which failed.
            Err(_) => unwrap_pin(&self.meta, pin),
        }
    }

    /// The stored `keymeta.json` contents (to persist after rotation).
    pub fn meta(&self) -> &KeyMeta {
        &self.meta
    }

    /// Rotate the MEK (suspected exposure / periodic policy).
    ///
    /// Re-encrypts `W_pin` under the **same** KEK (the PIN is unchanged) and
    /// re-wraps `W_bio` with the new MEK. Re-running Argon2id here is a small,
    /// intentional simplification over caching the KEK in RAM while unlocked —
    /// the observable result (the same PIN still works) is identical.
    pub fn rotate_mek(
        &mut self,
        pin: &[u8],
        new_mek: &Mek,
    ) -> Result<(), SecurityError> {
        // Re-wrap W_pin under the (unchanged) KEK for the new MEK.
        let mut meta = self.meta.clone();
        let salt = meta.salt;
        let cfg = meta.argon2;
        meta.pin = wrap_pin(new_mek, pin, &salt, &cfg)?.pin;
        // Re-wrap W_bio with the new MEK.
        self.bio.wrap(new_mek)?;
        self.meta = meta;
        Ok(())
    }
}

/// `keymeta.json` file name inside the data directory (next to `svea.loro`).
pub const KEYMETA_FILE: &str = "keymeta.json";
/// Identical second copy of `keymeta.json` so a single damaged file does not
/// lock the user out. Always replaced together with `keymeta.json` so it can
/// never bring back an older passphrase.
pub const KEYMETA_COPY_FILE: &str = "keymeta.json.bak";
/// Previous `keymeta.json`, kept only while a key rotation or passphrase
/// change is in flight and removed once the new key/snapshot pair is committed.
pub const KEYMETA_BACKUP_FILE: &str = "keymeta.json.old";

/// Count a passphrase in Unicode characters (not UTF-8 bytes). Invalid UTF-8
/// falls back to the byte length.
pub fn passphrase_char_count(passphrase: &[u8]) -> usize {
    std::str::from_utf8(passphrase)
        .map(|s| s.chars().count())
        .unwrap_or(passphrase.len())
}

/// Validate a new/changed passphrase length.
pub fn validate_new_passphrase(passphrase: &[u8]) -> Result<(), SecurityError> {
    if passphrase_char_count(passphrase) < MIN_PASSPHRASE_CHARS {
        Err(SecurityError::PassphraseTooShort)
    } else {
        Ok(())
    }
}

/// Delay after `fail_count` consecutive failed attempts: 1s, 2s, 4s, ...
/// capped at 15 minutes.
pub fn retry_delay_secs(fail_count: u32) -> u64 {
    if fail_count == 0 {
        return 0;
    }
    let exponent = (fail_count - 1).min(10);
    (1u64 << exponent).min(MAX_RETRY_DELAY_SECS)
}

/// Seconds still to wait before the next attempt. A stored deadline far
/// beyond the maximum delay can only come from the clock being set backwards;
/// treat it as expired instead of locking the user out until the clock catches
/// up.
pub fn retry_wait_remaining(next_allowed_at: u64, now_secs: u64) -> u64 {
    if next_allowed_at <= now_secs {
        return 0;
    }
    let remaining = next_allowed_at - now_secs;
    if remaining > MAX_RETRY_DELAY_SECS {
        0
    } else {
        remaining
    }
}

/// Current Unix time in seconds for retry-delay bookkeeping.
pub fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// PIN-only first-time setup (spec Flow A without a biometric backend):
/// generate a fresh MEK + salt and wrap it under `W_pin`. Returns the
/// [`KeyMeta`] to persist (see [`KeyMeta::save`]) plus the live MEK.
pub fn setup_pin(pin: &[u8], cfg: &Argon2Config) -> Result<(KeyMeta, Mek), SecurityError> {
    let mek = generate_mek();
    let salt = random_salt();
    let meta = wrap_pin(&mek, pin, &salt, cfg)?;
    Ok((meta, mek))
}

/// Change the passphrase: verify the old one, then re-wrap the same MEK
/// under a fresh salt (Argon2 params and any biometric wrap metadata are
/// preserved because the MEK stays the same). The snapshot never needs
/// re-encryption — only `W_pin` changes. Returns the new [`KeyMeta`] to
/// [`save`](KeyMeta::save); the old blob is untouched on `WrongPin`.
pub fn change_pin(
    meta: &KeyMeta,
    old_pin: &[u8],
    new_pin: &[u8],
) -> Result<KeyMeta, SecurityError> {
    let mek = unwrap_pin(meta, old_pin)?;
    let salt = random_salt();
    let mut changed = wrap_pin(&mek, new_pin, &salt, &meta.argon2)?;
    changed.bio = meta.bio.clone();
    Ok(changed)
}

/// Rotate the MEK under the same passphrase (PIN-only path): verify the old
/// wrap, generate a fresh MEK, and wrap it under a fresh salt (Argon2 params
/// preserved). The caller must re-encrypt the snapshot with the new MEK and
/// persist the new [`KeyMeta`]; the old blob is untouched on `WrongPin`.
pub fn rotate_mek_pin(
    meta: &KeyMeta,
    pin: &[u8],
) -> Result<(KeyMeta, Mek), SecurityError> {
    unwrap_pin(meta, pin)?;
    let new_mek = generate_mek();
    let salt = random_salt();
    let new_meta = wrap_pin(&new_mek, pin, &salt, &meta.argon2)?;
    Ok((new_meta, new_mek))
}

impl KeyMeta {
    fn path(dir: &Path) -> PathBuf {
        dir.join(KEYMETA_FILE)
    }

    fn copy_path(dir: &Path) -> PathBuf {
        dir.join(KEYMETA_COPY_FILE)
    }

    /// Parse `keymeta.json` bytes and validate Argon2id parameter bounds
    /// before any memory is allocated.
    pub fn from_bytes(bytes: &[u8]) -> Result<KeyMeta, SecurityError> {
        let meta: KeyMeta = serde_json::from_slice(bytes).map_err(|_| SecurityError::Storage)?;
        validate_argon2_config(&meta.argon2)?;
        Ok(meta)
    }

    /// Seconds before another passphrase attempt is allowed at `now_secs`.
    pub fn retry_remaining(&self, now_secs: u64) -> u64 {
        retry_wait_remaining(self.next_allowed_at, now_secs)
    }

    /// Record one failed passphrase attempt and persist the next allowed time.
    pub fn record_failed_attempt(&mut self, now_secs: u64) {
        self.fail_count = self.fail_count.saturating_add(1).min(MAX_FAIL_COUNT);
        self.next_allowed_at = now_secs.saturating_add(retry_delay_secs(self.fail_count));
    }

    /// Reset retry state after a successful passphrase verification.
    pub fn clear_failed_attempts(&mut self) {
        self.fail_count = 0;
        self.next_allowed_at = 0;
    }

    /// Persist metadata-only updates (retry state) atomically to both
    /// `keymeta.json` and `keymeta.json.bak` without creating `keymeta.json.old`.
    pub fn save_state(&self, dir: &Path) -> Result<(), SecurityError> {
        validate_argon2_config(&self.argon2)?;
        let json = serde_json::to_string_pretty(self).map_err(|_| SecurityError::Storage)?;
        write_atomic(Self::path(dir), json.as_bytes()).map_err(|_| SecurityError::Storage)?;
        write_atomic(Self::copy_path(dir), json.as_bytes()).map_err(|_| SecurityError::Storage)?;
        Ok(())
    }

    /// Persist `keymeta.json` and its identical sibling `keymeta.json.bak`
    /// atomically. If an older `keymeta.json` exists and no `keymeta.json.old`
    /// backup is present yet, keep the previous file as `keymeta.json.old` for
    /// crash recovery; callers remove `.old` once the new key is verified and
    /// committed.
    pub fn save(&self, dir: &Path) -> Result<(), SecurityError> {
        validate_argon2_config(&self.argon2)?;
        let json = serde_json::to_string_pretty(self).map_err(|_| SecurityError::Storage)?;
        let path = Self::path(dir);
        let backup = dir.join(KEYMETA_BACKUP_FILE);
        if path.exists() && !backup.exists() {
            let old = std::fs::read(&path).map_err(|_| SecurityError::Storage)?;
            write_atomic(&backup, &old).map_err(|_| SecurityError::Storage)?;
        }
        write_atomic(&path, json.as_bytes()).map_err(|_| SecurityError::Storage)?;
        write_atomic(Self::copy_path(dir), json.as_bytes()).map_err(|_| SecurityError::Storage)?;
        Ok(())
    }

    /// Persist only `<dir>/keymeta.json` (preserving any existing copy as
    /// `keymeta.json.old`) without updating `keymeta.json.bak` yet. Callers
    /// that verify the new file before overwriting `.bak` call
    /// [`save_copy`](Self::save_copy) immediately after verification.
    pub fn save_main_only(&self, dir: &Path) -> Result<(), SecurityError> {
        validate_argon2_config(&self.argon2)?;
        let json = serde_json::to_string_pretty(self).map_err(|_| SecurityError::Storage)?;
        let path = Self::path(dir);
        let backup = dir.join(KEYMETA_BACKUP_FILE);
        if path.exists() && !backup.exists() {
            let old = std::fs::read(&path).map_err(|_| SecurityError::Storage)?;
            write_atomic(&backup, &old).map_err(|_| SecurityError::Storage)?;
        }
        write_atomic(&path, json.as_bytes()).map_err(|_| SecurityError::Storage)?;
        Ok(())
    }

    /// Write the identical second copy `<dir>/keymeta.json.bak` atomically.
    pub fn save_copy(&self, dir: &Path) -> Result<(), SecurityError> {
        validate_argon2_config(&self.argon2)?;
        let json = serde_json::to_string_pretty(self).map_err(|_| SecurityError::Storage)?;
        write_atomic(Self::copy_path(dir), json.as_bytes()).map_err(|_| SecurityError::Storage)?;
        Ok(())
    }

    /// Load strictly from `<dir>/keymeta.json` without falling back to `.bak`.
    /// Used for read-back verification after writing `keymeta.json`.
    pub fn load_main(dir: &Path) -> Result<KeyMeta, SecurityError> {
        let bytes = std::fs::read(Self::path(dir)).map_err(|_| SecurityError::Storage)?;
        Self::from_bytes(&bytes)
    }

    /// Load strictly from `<dir>/keymeta.json.bak`.
    pub fn load_copy(dir: &Path) -> Result<KeyMeta, SecurityError> {
        let bytes = std::fs::read(Self::copy_path(dir)).map_err(|_| SecurityError::Storage)?;
        Self::from_bytes(&bytes)
    }

    /// Load from `<dir>/keymeta.json`, falling back to `<dir>/keymeta.json.bak`
    /// if the main file is missing or damaged. `Ok(None)` when neither file
    /// exists (no lock is set up). If both files are damaged or out of range,
    /// fail closed (`InvalidParams` / `Storage`).
    pub fn load(dir: &Path) -> Result<Option<KeyMeta>, SecurityError> {
        let main_path = Self::path(dir);
        let copy_path = Self::copy_path(dir);
        let main_exists = main_path.exists();
        let copy_exists = copy_path.exists();
        if !main_exists && !copy_exists {
            return Ok(None);
        }
        let main_err = if main_exists {
            match std::fs::read(&main_path)
                .map_err(|_| SecurityError::Storage)
                .and_then(|b| Self::from_bytes(&b))
            {
                Ok(meta) => return Ok(Some(meta)),
                Err(e) => Some(e),
            }
        } else {
            None
        };
        if copy_exists {
            match std::fs::read(&copy_path)
                .map_err(|_| SecurityError::Storage)
                .and_then(|b| Self::from_bytes(&b))
            {
                Ok(meta) => return Ok(Some(meta)),
                Err(copy_err) => {
                    return Err(match (main_err, copy_err) {
                        (Some(SecurityError::InvalidParams), _)
                        | (_, SecurityError::InvalidParams) => SecurityError::InvalidParams,
                        (Some(e), _) => e,
                        (None, e) => e,
                    });
                }
            }
        }
        Err(main_err.unwrap_or(SecurityError::Storage))
    }
}

/// First-time setup (spec Flow A): wrap a freshly generated MEK in both paths
/// and return the `keymeta.json` to persist.
pub fn setup_wraps(
    mek: &Mek,
    pin: &[u8],
    salt: &[u8; SALT_LEN],
    cfg: &Argon2Config,
    bio: &dyn BiometricWrapStore,
) -> Result<KeyMeta, SecurityError> {
    let meta = wrap_pin(mek, pin, salt, cfg)?;
    bio.wrap(mek)?;
    Ok(meta)
}

/// An encrypted snapshot blob: `SVE1 ‖ version ‖ nonce ‖ ciphertext`.
///
/// Also serves as the snapshot-cipher namespace: [`SnapshotCipher::encrypt`],
/// [`SnapshotCipher::decrypt`] and [`SnapshotCipher::is_encrypted`] are the
/// primary entry points; the parsed fields live on this struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotCipher {
    pub version: u32,
    pub nonce: [u8; NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

impl SnapshotCipher {
    /// Serialize to the on-disk / on-the-wire byte form.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + 4 + NONCE_LEN + self.ciphertext.len());
        out.extend_from_slice(SNAPSHOT_MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.ciphertext);
        out
    }

    /// Parse the on-disk byte form. Returns `Err` if the magic doesn't match.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SecurityError> {
        if bytes.len() < 4 + 4 + NONCE_LEN || &bytes[0..4] != SNAPSHOT_MAGIC {
            return Err(SecurityError::WrongKey);
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let nonce: [u8; NONCE_LEN] = bytes[8..8 + NONCE_LEN].try_into().unwrap();
        let ciphertext = bytes[8 + NONCE_LEN..].to_vec();
        Ok(Self {
            version,
            nonce,
            ciphertext,
        })
    }

    /// True if `bytes` begins with [`SNAPSHOT_MAGIC`] (i.e. is encrypted by us).
    pub fn is_encrypted(bytes: &[u8]) -> bool {
        bytes.len() >= 4 && &bytes[0..4] == SNAPSHOT_MAGIC
    }

    /// Encrypt `plaintext` (raw entries snapshot bytes) under the MEK.
    pub fn encrypt(mek: &Mek, plaintext: &[u8]) -> Result<Vec<u8>, SecurityError> {
        let nonce = random_nonce();
        let cipher = Aes256Gcm::new_from_slice(mek.expose_secret()).map_err(|_| SecurityError::WrongKey)?;
        let ciphertext = cipher
            .encrypt(&nonce.into(), plaintext)
            .map_err(|_| SecurityError::WrongKey)?;
        let mut out = Vec::with_capacity(4 + 4 + NONCE_LEN + ciphertext.len());
        out.extend_from_slice(SNAPSHOT_MAGIC);
        out.extend_from_slice(&KEY_META_VERSION.to_le_bytes());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypt snapshot bytes produced by [`SnapshotCipher::encrypt`].
    ///
    /// Returns [`SecurityError::WrongKey`] on a tag failure (wrong MEK or a
    /// bit-flip in the file). Plaintext is wrapped in [`Zeroizing`] so it is
    /// wiped on drop.
    pub fn decrypt(mek: &Mek, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityError> {
        let enc = SnapshotCipher::from_bytes(bytes)?;
        let cipher = Aes256Gcm::new_from_slice(mek.expose_secret()).map_err(|_| SecurityError::WrongKey)?;
        let plaintext = cipher
            .decrypt(&enc.nonce.into(), enc.ciphertext.as_slice())
            .map_err(|_| SecurityError::WrongKey)?;
        Ok(Zeroizing::new(plaintext))
    }
}

/// A decoy namespace (spec §6/§7): an independent MEK, its own `W_pin` wrapper,
/// and a decoy snapshot — pre-seeded at setup so a decoy record is forensically
/// identical in metadata to the real store.
///
/// The decoy MEK is random and never protects real data; rotating the real MEK
/// never touches it (spec §7). The real platform `W_bio` is added by the
/// platform layer (M3); this holds the `W_pin` + snapshot today. Consumed by
/// Flow D (decoy unlock) on an untrusted device.
pub struct DecoyNamespace {
    /// The decoy `keymeta.json` contents (persisted alongside the real one).
    pub meta: KeyMeta,
    /// The decoy snapshot blob, encrypted under the decoy MEK.
    pub snapshot: Vec<u8>,
}

/// Build a decoy namespace: a random decoy MEK wrapped in a decoy `W_pin`
/// (decoy PIN + salt) and a decoy snapshot seeded with `sample` bytes.
pub fn build_decoy_namespace(
    decoy_pin: &[u8],
    decoy_salt: &[u8; SALT_LEN],
    cfg: &Argon2Config,
    sample: &[u8],
) -> DecoyNamespace {
    let decoy_mek = generate_mek();
    let meta = wrap_pin(&decoy_mek, decoy_pin, decoy_salt, cfg)
        .expect("decoy MEK always wraps under valid Argon2id params");
    let snapshot = SnapshotCipher::encrypt(&decoy_mek, sample)
        .expect("decoy snapshot always encrypts");
    DecoyNamespace { meta, snapshot }
}

/// Raw-key PRAGMA value for SQLCipher: `x'<64 lowercase hex chars>'`.
///
/// Kept here for when the read cache is switched to SQLCipher (deferred — the
/// dev environment can't build the vendored OpenSSL SQLCipher backend). The MEK
/// is passed in directly so Argon2id stays the *only* KDF.
pub fn key_pragma_value(mek: &Mek) -> Zeroizing<String> {
    use std::fmt::Write as _;
    let mut out = Zeroizing::new(String::with_capacity(3 + MEK_LEN * 2));
    out.push_str("x'");
    for b in mek.expose_secret() {
        let _ = write!(&mut *out, "{b:02x}");
    }
    out.push('\'');
    out
}

/// A live, unlocked session: the MEK in RAM. Zeroizes on [`Session::lock`] /
/// drop. The UI holds one while unlocked and locks on background.
pub struct Session {
    mek: Mek,
}

impl Session {
    /// Wrap an already-unwrapped MEK in a session.
    pub fn new(mek: Mek) -> Self {
        Self { mek }
    }

    /// The live MEK. Keep exposure short and scope it tightly.
    pub fn mek(&self) -> &Mek {
        &self.mek
    }

    /// Lock: zeroize the MEK and drop the session. After this the store is
    /// locked and cannot read or (encrypted) write data until re-unlocked.
    pub fn lock(mut self) {
        self.mek.zeroize();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.mek.zeroize();
    }
}

/// Random bytes from the system, for keys outside of this module.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    SysRng.try_fill_bytes(&mut bytes).expect("OS RNG failed");
    bytes
}

/// Generate a random `SALT_LEN`-byte salt (PIN setup + tests).
fn random_salt() -> [u8; SALT_LEN] {
    let mut s = [0u8; SALT_LEN];
    SysRng.try_fill_bytes(&mut s).expect("OS RNG failed");
    s
}

/// Generate a random `NONCE_LEN`-byte nonce.
fn random_nonce() -> [u8; NONCE_LEN] {
    let mut n = [0u8; NONCE_LEN];
    SysRng.try_fill_bytes(&mut n).expect("OS RNG failed");
    n
}

/// Atomically replace `to` with `from`, flushing directory metadata on Unix
/// and using a write-through replace (`MoveFileExW`) on Windows.
pub fn replace_file_atomic<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> std::io::Result<()> {
    let from = from.as_ref();
    let to = to.as_ref();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
        unsafe extern "system" {
            fn MoveFileExW(
                lpExistingFileName: *const u16,
                lpNewFileName: *const u16,
                dwFlags: u32,
            ) -> i32;
        }
        let from_wide: Vec<u16> = from
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let to_wide: Vec<u16> = to
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: Both pointers reference valid NUL-terminated UTF-16 buffers
        // that remain alive for the entire duration of the Win32 call.
        let ok = unsafe {
            MoveFileExW(
                from_wide.as_ptr(),
                to_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        std::fs::rename(from, to)?;
        let parent = match to.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        if let Ok(dir) = File::open(parent) {
            dir.sync_all()?;
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        std::fs::rename(from, to)
    }
}

/// Write `bytes` atomically (temp + fsync + write-through/dir-synced replace)
/// so a crash can't desync a partially written `keymeta.json` (spec §4).
pub fn write_atomic<P: AsRef<Path>>(path: P, bytes: &[u8]) -> std::io::Result<()> {
    let path = path.as_ref();
    let tmp = atomic_tmp_path(path);
    let result = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        // Flush contents before the rename makes them visible at `path`.
        f.sync_all()?;
        drop(f);
        replace_file_atomic(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The temporary sibling [`write_atomic`] writes to before renaming.
pub fn atomic_tmp_path<P: AsRef<Path>>(path: P) -> PathBuf {
    let mut tmp = path.as_ref().to_path_buf();
    tmp.set_extension("tmp");
    tmp
}

/// Persist `meta` to `path` as indented JSON, atomically.
pub fn persist_meta<P: AsRef<Path>>(path: P, meta: &KeyMeta) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(meta)?;
    write_atomic(path, &json)
}

/// Read + parse `keymeta.json` from `path`, validating Argon2id limits.
pub fn load_meta<P: AsRef<Path>>(path: P) -> std::io::Result<KeyMeta> {
    let mut f = File::open(path)?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    KeyMeta::from_bytes(&buf)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))
}

/// Whether the app is currently locked or unlocked (UI state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockState {
    Locked,
    Unlocked,
}

/// Shared, interior-mutable sealed-MEK state for [`BioTestDouble`]: an `Rc`
/// wrapper so a `clone()` moved into a [`KeyManager`] still observes
/// `invalidate()` from the test handle.
type SealedMek = std::rc::Rc<std::cell::RefCell<Option<([u8; NONCE_LEN], Vec<u8>)>>>;

/// Test double for [`BiometricWrapStore`]: seals the MEK under an in-memory key
/// so dual-unwrap can be exercised without a platform keystore. Uses interior
/// mutability so `seal`/`invalidate` stay `&self`, matching the trait.
/// `Clone` lets tests keep an invalidatable handle while one is owned by a
/// [`KeyManager`].
#[derive(Clone)]
pub struct BioTestDouble {
    seal_key: [u8; MEK_LEN],
    // Shared (not deep-cloned) sealed state so a `clone()` moved into a
    // [`KeyManager`] still observes `invalidate()` from the test handle.
    sealed: SealedMek,
}

impl BioTestDouble {
    pub fn new() -> Self {
        let mut seal_key = [0u8; MEK_LEN];
        SysRng.try_fill_bytes(&mut seal_key).expect("OS RNG failed");
        Self {
            seal_key,
            sealed: std::rc::Rc::new(std::cell::RefCell::new(None)),
        }
    }

    /// Seal a MEK so [`BiometricWrapStore::unwrap`] returns it.
    pub fn seal(&self, mek: &Mek) {
        let nonce = random_nonce();
        let cipher = Aes256Gcm::new_from_slice(&self.seal_key).unwrap();
        let ciphertext = cipher.encrypt(&nonce.into(), &mek.expose_secret()[..]).unwrap();
        *self.sealed.borrow_mut() = Some((nonce, ciphertext));
    }

    /// Simulate a biometric re-enrollment (invalidates `W_bio`).
    pub fn invalidate(&self) {
        *self.sealed.borrow_mut() = None;
    }
}

impl Default for BioTestDouble {
    fn default() -> Self {
        Self::new()
    }
}

impl BiometricWrapStore for BioTestDouble {
    fn unwrap(&self) -> Result<Mek, SecurityError> {
        match self.sealed.borrow().as_ref() {
            Some((nonce, ct)) => {
                let nonce: [u8; NONCE_LEN] = *nonce;
                let cipher = Aes256Gcm::new_from_slice(&self.seal_key).unwrap();
                let bytes = Zeroizing::new(
                    cipher
                        .decrypt(&nonce.into(), ct.as_slice())
                        .map_err(|_| SecurityError::WrongKey)?,
                );
                if bytes.len() != MEK_LEN {
                    return Err(SecurityError::WrongKey);
                }
                Ok(SecretBox::init_with_mut(|arr: &mut [u8; MEK_LEN]| arr.copy_from_slice(&bytes)))
            }
            None => Err(SecurityError::BiometricsUnavailable),
        }
    }

    fn wrap(&self, mek: &Mek) -> Result<(), SecurityError> {
        self.seal(mek);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrecy::ExposeSecret;

    fn pin() -> &'static [u8] { b"123456" }

    #[test]
    fn generate_mek_is_random_and_32_bytes() {
        let a = generate_mek();
        let b = generate_mek();
        assert_eq!(a.expose_secret().len(), MEK_LEN);
        assert_ne!(a.expose_secret(), b.expose_secret());
    }

    #[test]
    fn pin_wrap_unwrap_round_trip() {
        let mek = generate_mek();
        let salt = random_salt();
        let meta = wrap_pin(&mek, pin(), &salt, &Argon2Config::default()).unwrap();
        let back = unwrap_pin(&meta, pin()).unwrap();
        assert_eq!(back.expose_secret(), mek.expose_secret());
    }

    #[test]
    fn wrong_pin_is_wrong_pin() {
        let mek = generate_mek();
        let salt = random_salt();
        let meta = wrap_pin(&mek, pin(), &salt, &Argon2Config::default()).unwrap();
        assert_eq!(unwrap_pin(&meta, b"654321").err(), Some(SecurityError::WrongPin));
    }

    #[test]
    fn tampered_pin_blob_fails_tag() {
        let mek = generate_mek();
        let salt = random_salt();
        let mut meta = wrap_pin(&mek, pin(), &salt, &Argon2Config::default()).unwrap();
        // Flip a byte in the ciphertext.
        meta.pin.ciphertext[0] ^= 0x01;
        assert_eq!(unwrap_pin(&meta, pin()).err(), Some(SecurityError::WrongPin));
    }

    #[test]
    fn argon2_param_variants_all_round_trip() {
        let mek = generate_mek();
        for cfg in [
            Argon2Config {
                memory_cost: 4096,
                time_cost: 1,
                parallelism: 1,
            },
            Argon2Config {
                memory_cost: 8192,
                time_cost: 2,
                parallelism: 2,
            },
        ] {
            let salt = random_salt();
            let meta = wrap_pin(&mek, pin(), &salt, &cfg).unwrap();
            let back = unwrap_pin(&meta, pin()).unwrap();
            assert_eq!(back.expose_secret(), mek.expose_secret(), "cfg = {cfg:?}");
        }
    }

    #[test]
    fn key_meta_json_round_trips() {
        let mek = generate_mek();
        let salt = random_salt();
        let meta = wrap_pin(&mek, pin(), &salt, &Argon2Config::default()).unwrap();
        let json = serde_json::to_vec_pretty(&meta).unwrap();
        let back: KeyMeta = serde_json::from_slice(&json).unwrap();
        assert_eq!(back, meta);
    }

    #[test]
    fn snapshot_cipher_round_trip() {
        let mek = generate_mek();
        let plaintext = b"entries snapshot bytes that stand in for real data";
        let bytes = SnapshotCipher::encrypt(&mek, plaintext).unwrap();
        assert!(SnapshotCipher::is_encrypted(&bytes));
        assert_ne!(&bytes[..], plaintext);
        let back = SnapshotCipher::decrypt(&mek, &bytes).unwrap();
        assert_eq!(&back[..], plaintext);
    }

    #[test]
    fn snapshot_cipher_wrong_key_fails() {
        let mek = generate_mek();
        let other = generate_mek();
        let bytes = SnapshotCipher::encrypt(&mek, b"data").unwrap();
        assert_eq!(SnapshotCipher::decrypt(&other, &bytes), Err(SecurityError::WrongKey));
    }

    #[test]
    fn snapshot_cipher_tamper_fails() {
        let mek = generate_mek();
        let mut bytes = SnapshotCipher::encrypt(&mek, b"data").unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        assert_eq!(SnapshotCipher::decrypt(&mek, &bytes), Err(SecurityError::WrongKey));
    }

    #[test]
    fn snapshot_cipher_rejects_plain_bytes() {
        let mek = generate_mek();
        assert!(!SnapshotCipher::is_encrypted(b"not encrypted"));
        assert_eq!(
            SnapshotCipher::decrypt(&mek, b"not encrypted"),
            Err(SecurityError::WrongKey)
        );
    }

    #[test]
    fn decoy_namespace_round_trips_under_its_own_mek() {
        let sample = b"plausible-but-fake cycles";
        let decoy = build_decoy_namespace(b"000000", &random_salt(), &Argon2Config::default(), sample);
        assert!(SnapshotCipher::is_encrypted(&decoy.snapshot));
        // The decoy W_pin unwraps to the decoy MEK, which decrypts the decoy snapshot.
        let dek = unwrap_pin(&decoy.meta, b"000000").unwrap();
        let back = SnapshotCipher::decrypt(&dek, &decoy.snapshot).unwrap();
        assert_eq!(&back[..], sample);
        // It is a different MEK than any fresh generation.
        assert_ne!(dek.expose_secret(), generate_mek().expose_secret());
    }

    #[test]
    fn dual_unwrap_prefers_biometrics() {
        let mek = generate_mek();
        let bio = BioTestDouble::new();
        let salt = random_salt();
        let meta = setup_wraps(&mek, pin(), &salt, &Argon2Config::default(), &bio).unwrap();
        let km = KeyManager::new(meta, Box::new(bio));
        // Biometrics are sealed → unlock succeeds via W_bio, PIN irrelevant.
        let back = km.unlock(b"any-pin").unwrap();
        assert_eq!(back.expose_secret(), mek.expose_secret());
    }

    #[test]
    fn dual_unwrap_falls_back_to_pin_when_bio_invalid() {
        let mek = generate_mek();
        let bio = BioTestDouble::new();
        let salt = random_salt();
        let meta = setup_wraps(&mek, pin(), &salt, &Argon2Config::default(), &bio).unwrap();
        let km = KeyManager::new(meta, Box::new(bio.clone()));
        bio.invalidate(); // Face ID re-enrolled → W_bio unusable.
        let back = km.unlock(pin()).unwrap();
        assert_eq!(back.expose_secret(), mek.expose_secret());
    }

    #[test]
    fn dual_unwrap_wrong_pin_fails() {
        let mek = generate_mek();
        let bio = BioTestDouble::new();
        let salt = random_salt();
        let meta = setup_wraps(&mek, pin(), &salt, &Argon2Config::default(), &bio).unwrap();
        let km = KeyManager::new(meta, Box::new(bio.clone()));
        bio.invalidate();
        assert_eq!(km.unlock(b"wrong").err(), Some(SecurityError::WrongPin));
    }

    #[test]
    fn rotate_mek_keeps_pin_valid_and_updates_bio() {
        let mek1 = generate_mek();
        let mek2 = generate_mek();
        let bio = BioTestDouble::new();
        let salt = random_salt();
        let meta = setup_wraps(&mek1, pin(), &salt, &Argon2Config::default(), &bio).unwrap();
        let mut km = KeyManager::new(meta, Box::new(bio));

        km.rotate_mek(pin(), &mek2).unwrap();

        // Same PIN now unwraps the new W_pin.
        let from_pin = km.unlock(pin()).unwrap();
        assert_eq!(from_pin.expose_secret(), mek2.expose_secret());
        // And biometrics hold the new MEK.
        let from_bio = km.unlock(b"ignored").unwrap();
        assert_eq!(from_bio.expose_secret(), mek2.expose_secret());
    }

    #[test]
    fn pragma_value_is_lowercase_hex_64() {
        let mek = generate_mek();
        let pragma = key_pragma_value(&mek);
        assert!(pragma.starts_with("x'"));
        assert!(pragma.ends_with('\''));
        let hex = &pragma[2..pragma.len() - 1];
        assert_eq!(hex.len(), MEK_LEN * 2);
        assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(hex.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
    }

        fn test_dir(name: &str) -> std::path::PathBuf {
            let dir = std::env::temp_dir().join(format!("svea-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        #[test]
        fn pin_setup_save_load_unlock_round_trip() {
            let dir = test_dir("keymeta");
            assert!(KeyMeta::load(&dir).unwrap().is_none());
            let (meta, mek) = setup_pin(b"correct horse", &Argon2Config::default()).unwrap();
            meta.save(&dir).unwrap();
            let back = KeyMeta::load(&dir).unwrap().expect("saved keymeta");
            assert_eq!(back, meta);
            let mek2 = unwrap_pin(&back, b"correct horse").unwrap();
            assert_eq!(mek2.expose_secret(), mek.expose_secret());
            // The unwrapped MEK round-trips a snapshot through the cipher.
            let ct = SnapshotCipher::encrypt(&mek2, b"entry-bytes").unwrap();
            assert!(SnapshotCipher::is_encrypted(&ct));
            assert!(!SnapshotCipher::is_encrypted(b"plain"));
            assert_eq!(SnapshotCipher::decrypt(&mek2, &ct).unwrap().as_slice(), b"entry-bytes");
            // Wrong PIN fails as WrongPin (indistinguishable from a corrupt blob).
            assert!(matches!(
                unwrap_pin(&back, b"wrong pin"),
                Err(SecurityError::WrongPin)
            ));
            std::fs::remove_dir_all(&dir).ok();
        }

        #[test]
        fn change_pin_rewraps_under_fresh_salt() {
            let old = b"old horse";
            let (meta, mek) = setup_pin(old, &Argon2Config::default()).unwrap();
            let changed = change_pin(&meta, old, b"new horse").unwrap();
            // Fresh salt, same params, still versioned.
            assert_ne!(changed.salt, meta.salt);
            assert_eq!(changed.argon2, meta.argon2);
            assert_eq!(changed.version, KEY_META_VERSION);
            // New passphrase unwraps the *same* MEK; the old one is dead.
            let mek2 = unwrap_pin(&changed, b"new horse").unwrap();
            assert_eq!(mek2.expose_secret(), mek.expose_secret());
            assert!(matches!(
                unwrap_pin(&changed, old),
                Err(SecurityError::WrongPin)
            ));
            // A wrong old passphrase fails without producing a blob.
            assert!(matches!(
                change_pin(&meta, b"nope", b"new horse"),
                Err(SecurityError::WrongPin)
            ));
        }

        #[test]
        fn rotate_mek_pin_issues_a_fresh_key() {
            let pin = b"same horse";
            let (meta, mek) = setup_pin(pin, &Argon2Config::default()).unwrap();
            let (rotated, new_mek) = rotate_mek_pin(&meta, pin).unwrap();
            // Fresh MEK + fresh salt, same params.
            assert_ne!(new_mek.expose_secret(), mek.expose_secret());
            assert_ne!(rotated.salt, meta.salt);
            assert_eq!(rotated.argon2, meta.argon2);
            // Old wrap still opens with the PIN (untouched); new wrap too.
            unwrap_pin(&meta, pin).unwrap();
            let reopened = unwrap_pin(&rotated, pin).unwrap();
            assert_eq!(reopened.expose_secret(), new_mek.expose_secret());
            // ...but not with a wrong PIN, and rotation refuses it as well.
            assert!(matches!(
                unwrap_pin(&rotated, b"nope"),
                Err(SecurityError::WrongPin)
            ));
            assert!(matches!(
                rotate_mek_pin(&meta, b"nope"),
                Err(SecurityError::WrongPin)
            ));
        }

        #[test]
        fn corrupt_keymeta_fails_closed() {
            let dir = test_dir("keymeta-bad");
            std::fs::write(dir.join(KEYMETA_FILE), "{not json").unwrap();
            assert!(matches!(
                KeyMeta::load(&dir),
                Err(SecurityError::Storage)
            ));
            std::fs::remove_dir_all(&dir).ok();
        }

        #[test]
        fn write_atomic_replaces_existing_file_and_leaves_no_temp() {
            let dir = test_dir("atomic-replace");
            let path = dir.join("data.bin");
            std::fs::write(&path, b"old contents that are longer").unwrap();
            write_atomic(&path, b"new").unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"new");
            assert!(!atomic_tmp_path(&path).exists());
            // A second replacement over the existing file also succeeds.
            write_atomic(&path, b"newer contents").unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"newer contents");
            assert!(!atomic_tmp_path(&path).exists());
            std::fs::remove_dir_all(&dir).ok();
        }

        #[test]
        fn keymeta_save_keeps_previous_as_backup() {
            let dir = test_dir("keymeta-backup");
            let (first, _) = setup_pin(b"one", &Argon2Config::default()).unwrap();
            first.save(&dir).unwrap();
            assert!(!dir.join(KEYMETA_BACKUP_FILE).exists());
            let (second, _) = setup_pin(b"two", &Argon2Config::default()).unwrap();
            second.save(&dir).unwrap();
            assert!(dir.join(KEYMETA_BACKUP_FILE).exists());
            assert_eq!(KeyMeta::load(&dir).unwrap().unwrap(), second);
            let backup = std::fs::read_to_string(dir.join(KEYMETA_BACKUP_FILE)).unwrap();
            assert_eq!(serde_json::from_str::<KeyMeta>(&backup).unwrap(), first);
            std::fs::remove_dir_all(&dir).ok();
        }

        #[test]
        fn new_passphrase_minimum_counts_characters_not_bytes() {
            assert!(validate_new_passphrase(b"12345").is_err());
            assert_eq!(
                validate_new_passphrase(b"12345"),
                Err(SecurityError::PassphraseTooShort)
            );
            assert!(validate_new_passphrase(b"123456").is_ok());
            // Three two-byte characters are six bytes but only three chars.
            assert_eq!(passphrase_char_count("äöü".as_bytes()), 3);
            assert!(validate_new_passphrase("äöü".as_bytes()).is_err());
            // Six two-byte characters are twelve bytes and valid.
            assert_eq!(passphrase_char_count("äöüßéè".as_bytes()), 6);
            assert!(validate_new_passphrase("äöüßéè".as_bytes()).is_ok());
        }

        #[test]
        fn retry_delay_grows_and_caps_and_clears_on_success() {
            assert_eq!(retry_delay_secs(0), 0);
            assert_eq!(retry_delay_secs(1), 1);
            assert_eq!(retry_delay_secs(2), 2);
            assert_eq!(retry_delay_secs(3), 4);
            assert_eq!(retry_delay_secs(4), 8);
            assert_eq!(retry_delay_secs(11), MAX_RETRY_DELAY_SECS);
            assert_eq!(retry_delay_secs(u32::MAX), MAX_RETRY_DELAY_SECS);

            let pin = b"correct horse";
            let (mut meta, _) = setup_pin(pin, &Argon2Config::default()).unwrap();
            meta.record_failed_attempt(1_000);
            assert_eq!(meta.fail_count, 1);
            assert_eq!(meta.next_allowed_at, 1_001);
            assert_eq!(meta.retry_remaining(1_000), 1);
            meta.record_failed_attempt(1_001);
            assert_eq!(meta.fail_count, 2);
            assert_eq!(meta.next_allowed_at, 1_003);
            assert_eq!(meta.retry_remaining(1_002), 1);
            assert_eq!(meta.retry_remaining(1_003), 0);
            // Huge counts stay capped and never overflow.
            for _ in 0..100 {
                meta.record_failed_attempt(2_000);
            }
            assert_eq!(meta.fail_count, MAX_FAIL_COUNT);
            assert_eq!(meta.retry_remaining(2_000), MAX_RETRY_DELAY_SECS);
            meta.clear_failed_attempts();
            assert_eq!(meta.fail_count, 0);
            assert_eq!(meta.next_allowed_at, 0);
            assert_eq!(meta.retry_remaining(2_000), 0);
        }

        #[test]
        fn retry_wait_copes_with_clock_set_back() {
            // Normal future deadline inside the cap waits exactly.
            assert_eq!(retry_wait_remaining(1_001, 1_000), 1);
            assert_eq!(retry_wait_remaining(1_900, 1_000), 900);
            // Deadline at/past now means no wait.
            assert_eq!(retry_wait_remaining(1_000, 1_000), 0);
            assert_eq!(retry_wait_remaining(999, 1_000), 0);
            // A large clock rollback would leave the deadline far beyond any
            // delay this app can store; it must not lock the user out.
            assert_eq!(retry_wait_remaining(1_000_000, 1_000), 0);
        }

        #[test]
        fn old_short_passphrase_still_unlocks_after_minimum_raised() {
            // Existing metadata created before the 6-char minimum still works.
            let (meta, mek) = setup_pin(b"1234", &Argon2Config::default()).unwrap();
            let back = unwrap_pin(&meta, b"1234").unwrap();
            assert_eq!(back.expose_secret(), mek.expose_secret());
            // But a new short passphrase is rejected.
            assert_eq!(
                validate_new_passphrase(b"1234"),
                Err(SecurityError::PassphraseTooShort)
            );
        }

        #[test]
        fn argon2_params_out_of_range_are_rejected_before_allocating() {
            let dir = test_dir("argon2-bounds");
            let (base, _) = setup_pin(b"correct horse", &Argon2Config::default()).unwrap();

            for bad in [
                // Memory too low (0 or below 4 MiB)
                Argon2Config { memory_cost: 0, time_cost: 3, parallelism: 1 },
                Argon2Config { memory_cost: MIN_ARGON2_MEMORY_KIB - 1, time_cost: 3, parallelism: 1 },
                // Absurdly high memory (4 GiB) — must fail immediately without OOM
                Argon2Config { memory_cost: 4 * 1024 * 1024, time_cost: 3, parallelism: 1 },
                Argon2Config { memory_cost: MAX_ARGON2_MEMORY_KIB + 1, time_cost: 3, parallelism: 1 },
                // Time cost out of range
                Argon2Config { memory_cost: 32 * 1024, time_cost: 0, parallelism: 1 },
                Argon2Config { memory_cost: 32 * 1024, time_cost: MAX_ARGON2_TIME + 1, parallelism: 1 },
                // Parallelism out of range
                Argon2Config { memory_cost: 32 * 1024, time_cost: 3, parallelism: 0 },
                Argon2Config { memory_cost: 32 * 1024, time_cost: 3, parallelism: MAX_ARGON2_PARALLELISM + 1 },
            ] {
                assert_eq!(
                    validate_argon2_config(&bad),
                    Err(SecurityError::InvalidParams),
                    "expected InvalidParams for {bad:?}"
                );
                let mut tampered = base.clone();
                tampered.argon2 = bad;
                // unwrap_pin rejects before Argon2 allocates memory.
                assert_eq!(
                    unwrap_pin(&tampered, b"correct horse").err(),
                    Some(SecurityError::InvalidParams),
                    "unwrap_pin must return InvalidParams for {bad:?}"
                );
                // KeyMeta::load rejects out-of-range parameters as damaged (InvalidParams), never WrongPin.
                let json = serde_json::to_vec_pretty(&tampered).unwrap();
                std::fs::write(dir.join(KEYMETA_FILE), &json).unwrap();
                let _ = std::fs::remove_file(dir.join(KEYMETA_COPY_FILE));
                assert_eq!(
                    KeyMeta::load(&dir),
                    Err(SecurityError::InvalidParams),
                    "KeyMeta::load must reject {bad:?} as InvalidParams"
                );
            }
            std::fs::remove_dir_all(&dir).ok();
        }

        #[test]
        fn keymeta_bak_recovers_damaged_main_and_never_resurrects_old_passphrase() {
            let dir = test_dir("keymeta-bak");
            let (first, mek) = setup_pin(b"first horse", &Argon2Config::default()).unwrap();
            first.save(&dir).unwrap();
            assert_eq!(
                std::fs::read(dir.join(KEYMETA_FILE)).unwrap(),
                std::fs::read(dir.join(KEYMETA_COPY_FILE)).unwrap(),
                "keymeta.json and keymeta.json.bak must be identical"
            );

            // Corrupt main keymeta.json: load falls back to keymeta.json.bak.
            std::fs::write(dir.join(KEYMETA_FILE), b"{corrupt").unwrap();
            let loaded = KeyMeta::load(&dir).unwrap().expect("fallback to .bak");
            assert_eq!(loaded, first);
            assert_eq!(
                unwrap_pin(&loaded, b"first horse").unwrap().expose_secret(),
                mek.expose_secret()
            );

            // Replace with a new passphrase: both main and .bak update together.
            let changed = change_pin(&first, b"first horse", b"second horse").unwrap();
            changed.save(&dir).unwrap();
            assert_eq!(
                std::fs::read(dir.join(KEYMETA_FILE)).unwrap(),
                std::fs::read(dir.join(KEYMETA_COPY_FILE)).unwrap(),
            );

            // Even if main keymeta.json is deleted or corrupted afterwards,
            // .bak holds the new passphrase and NEVER brings back the old one.
            std::fs::write(dir.join(KEYMETA_FILE), b"broken").unwrap();
            let recovered = KeyMeta::load(&dir).unwrap().expect("fallback to updated .bak");
            assert_eq!(recovered, changed);
            assert_eq!(
                unwrap_pin(&recovered, b"first horse").err(),
                Some(SecurityError::WrongPin)
            );
            assert_eq!(
                unwrap_pin(&recovered, b"second horse").unwrap().expose_secret(),
                mek.expose_secret()
            );

            std::fs::remove_dir_all(&dir).ok();
        }

        #[test]
        fn derive_kek_and_snapshot_decrypt_return_zeroizing_buffers() {
            let salt = random_salt();
            let kek: Zeroizing<[u8; MEK_LEN]> =
                derive_kek(b"passphrase", &salt, &Argon2Config::default()).unwrap();
            assert_eq!(kek.len(), MEK_LEN);
            let mek = generate_mek();
            let ct = SnapshotCipher::encrypt(&mek, b"secret snapshot payload").unwrap();
            let plain: Zeroizing<Vec<u8>> = SnapshotCipher::decrypt(&mek, &ct).unwrap();
            assert_eq!(plain.as_slice(), b"secret snapshot payload");
        }

        #[test]
        fn keymeta_bio_preserved_on_change_pin_and_cleared_on_rotate() {
            let old = b"old horse";
            let (mut meta, mek) = setup_pin(old, &Argon2Config::default()).unwrap();
            assert!(meta.bio.is_none());
            let rec = BiometricRecord {
                id: generate_biometric_id(),
                sealed: vec![1, 2, 3, 4],
            };
            meta.bio = Some(rec.clone());

            let json = serde_json::to_vec_pretty(&meta).unwrap();
            let parsed = KeyMeta::from_bytes(&json).unwrap();
            assert_eq!(parsed.bio.as_ref(), Some(&rec));

            // Passphrase change keeps the same MEK and preserves biometric record.
            let changed = change_pin(&parsed, old, b"new horse").unwrap();
            assert_eq!(changed.bio.as_ref(), Some(&rec));
            assert!(mek_eq(&unwrap_pin(&changed, b"new horse").unwrap(), &mek));

            // Key rotation creates a new MEK and clears the old biometric record.
            let (rotated, new_mek) = rotate_mek_pin(&changed, b"new horse").unwrap();
            assert!(rotated.bio.is_none());
            assert!(!mek_eq(&new_mek, &mek));

            // clone_mek produces an equal key.
            let copy = clone_mek(&mek);
            assert!(mek_eq(&copy, &mek));
        }
}
