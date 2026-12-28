# 10. Security: Encryption at Rest, Biometric and Passphrase Unlock, Decoy DB

← [Specification Index](README.md)

> **Status: hardened M1 target (draft, 2026-12-25).** This describes the target
> security architecture. Everything about using a decoy (§6.2 to §6.4) belongs
> to M2 and is not built yet. §11 lists what the app does today, including open
> security findings, and §12 lists settled decisions.

**Scope.** All cryptography, key derivation, file parsing and state changes live
in `core` (pure Rust, unit- and property-tested). Platform shims (Swift, Kotlin)
only do keystore operations, biometric prompts and lifecycle hooks.

## 0. Threat model and non-goals

| Threat | Mitigation |
|---|---|
| Lost or stolen locked device | Data is encrypted under a random 256-bit `MEK`, wrapped by the hardware keystore (`W_bio`) and by the user's secret (`W_pin`). |
| Copied files, guessed offline | On phones, `W_pin` is also bound to the device (§1.2), so a copy of the files alone cannot be guessed. Desktops have no such binding and need a strong passphrase. |
| Cloud or computer backup | Android: `allowBackup="false"` plus `dataExtractionRules`. iOS: `ThisDeviceOnly` keychain items **and** `isExcludedFromBackup` on the data folder. |
| Coerced unlock | Second slot with believable data, equal work for both slots, biometrics off while a decoy is in use (§6). |
| Crash or power loss during key rotation | Two-phase commit (§7.2). |
| Plaintext in the cache or temp files | With a lock, the cache is in memory only; `temp_store = MEMORY`. |

**Non-goals:**

- **Memory of an unlocked app.** SQLite and `EntryDoc` hold working data that Rust
  cannot zeroize, not even on drop. We drop both when the app goes to the
  background (§9).
- **Malware, or a rooted or jailbroken device in use.** App-side throttling can
  be bypassed there, and a keylogger sees the secret itself.
- **iOS screen recording.** iOS has no public equivalent of `FLAG_SECURE`.
- **Proof against repeated inspection.** Someone who copies the files several
  times can compare the copies. The decoy makes the second slot deniable, not
  undetectable.

## 1. Key hierarchy

Local encryption (`MEK`) is separate from sync keys (`K_pair`). HKDF gives each
purpose its own key, so no key is used by two different ciphers.

```text
                 MEK (256-bit, OsRng, one per slot)
                   |                          |
        wrapped as W_bio            wrapped as W_pin
        biometric keystore          KEK = HKDF(Argon2id(secret, salt)
        iOS: keychain item                     || device binding, §1.2)
        Android: ciphertext + IV    W_pin = XChaCha20-Poly1305(KEK, payload)
        in keymeta.json             in keymeta.json
                   |                          |
                   +---- either unwraps ------+
                                |
                     HKDF-SHA256(ikm = MEK)
                                |
                            K_snapshot
                       "suvea-v1-snapshot"
                                |
                           slot_x (snapshot)
                       XChaCha20-Poly1305
             (entries, device key, paired devices, K_pair)
```

### 1.1 Rules

- `MEK` is random, belongs to one device, is never stored in plaintext and never
  crosses a C ABI: the Dioxus UI uses `core` directly.
- `MEK` never goes straight into a cipher. Subkeys are derived on unlock and
  zeroized on lock.
- Each slot has its own `MEK`. The real slot also holds the decoy's key so it can
  maintain the decoy (§6.4). The decoy slot holds nothing about the real one.

### 1.2 Device binding

One interface in `core`, with one implementation per platform:

```rust
pub trait DeviceBinder {
    /// Mixes the Argon2id output with a secret tied to this device.
    fn bind(&self, pre_key: &Key256) -> Result<Key256, SecurityError>;
}
// KEK = HKDF-SHA256(ikm = pre_key || bind(pre_key), info = "suvea-v1-kek")
// Without a binding (desktop), bind() returns 32 zero bytes.
```

| Platform | Binding | What it really protects |
|---|---|---|
| Android | HMAC-SHA256 with a **non-exportable** Keystore key, StrongBox or TEE | Every guess needs this device, even for an attacker with root. |
| iOS | HMAC with 32 random bytes in the keychain, `AfterFirstUnlockThisDeviceOnly` | A copy of the files alone is useless. Someone who can read the keychain gets the bytes and can then guess elsewhere. |
| Desktop | None | Nothing. Only the passphrase protects the data. |

An OS credential store on desktop (DPAPI, macOS Keychain, Secret Service) could
be added later. It would stop a plain file copy, but not software running as the
same user.

**Consequence for data safety.** If the keystore entry is lost (factory reset,
new phone, keystore fault), the correct passphrase no longer opens the data. An
encrypted export (§8) is then the only way back. The app must say so when a lock
is set up. If there are entries already, it offers an export there; otherwise it
reminds the user once after the first entries.

## 2. Files and encryption boundary

### 2.1 Snapshot: `slot_a`, `slot_b` (source of truth)

```text
[ magic 4B "SVEA" ] [ version 1B 0x02 ] [ nonce 24B, OsRng ] [ ciphertext + 16B tag ]
AAD = magic || version || namespace       (namespace: 0x01 real, 0x02 decoy)
```

- **The namespace is not written to the file.** It is known after the slot is
  unwrapped and only enters the AAD. A readable `real`/`decoy` byte, or files
  named that way, would reveal the decoy to anyone who opens the folder.
- **No key epoch in the header either.** Different numbers would show which slot
  is really used. Which key fits is found by trying (§7.3).
- The plaintext is padded before encryption: a 4-byte length, the data, then zeros
  up to the next size step (64 KiB, 128 KiB, 256 KiB and so on). Both slots use
  the step of the larger one.
- Writes go to a temp file, then `sync_all()`, then an atomic rename, then an
  `fsync` of the folder. Windows cannot `fsync` a folder; use
  `MOVEFILE_WRITE_THROUGH` there.
- The document keeps no edit history: overwritten and deleted texts are gone from
  the snapshot with the next save, and from a paired device with the next sync.
  What remains of a deleted day is at most its date, see
  [Database](10-database.md). An older copy of the file, such as a backup made
  outside the app, still holds what was in it.

### 2.2 Read cache (disposable)

- With a lock, the cache is kept **in memory only** and rebuilt from the snapshot
  on unlock. SQLCipher is not used (decision D-1), so there is no cache key and
  nothing to rotate.
- `PRAGMA temp_store = MEMORY;` on every connection.
- Setting a lock deletes an existing cache file together with its `-wal`, `-shm`
  and `-journal` files.
- A cache fault must never block access to entries.

### 2.3 Sync (Iroh)

Two devices are paired once with a QR code or a one-time code. After that they
sync without further steps. An unpaired device gets nothing, even if it knows the
device id.

**Pairing**

1. Device A shows a QR code and the same one-time code as text: 12 characters
   without look-alikes (Crockford Base32, 60 random bits), as `XXXX-XXXX-XXXX`.
2. Device B scans the QR code or types the code. Showing it on one device and
   entering it on the other is the consent of both sides.
3. Both derive a secret from the code with Argon2id (`m=64 MiB, t=3, p=1`, fixed
   salt `PROTOCOL_SALT` in `packages/sync/src/code.rs`; the same on every device,
   weak phones included), and from it a temporary Iroh key and a proof key. A listens under the
   temporary id only while the code is shown; B dials that id. The permanent
   device id is never part of the code.
4. B proves first that it knows the code: an HMAC over the keying material
   exported from this TLS connection, so the proof is useless on any other
   connection. A checks it, then answers with its own proof.
5. Only then do they exchange permanent device ids, names and a fresh random
   `K_pair`. Both save the pairing, confirm, and start the first sync.

The code works **once** and for 5 minutes. It ends on success, when the screen is
closed, when the app is locked or hidden, and after 5 failed proofs. Clicking into
another window on a computer does not end it. It is never written to disk or to logs.

**Afterwards**

- The permanent Iroh key keeps the device id stable. Every exchange checks the
  sender's id against the paired devices and an HMAC with `K_pair` **before** any
  entry is read or sent. Traffic is protected by Iroh's encrypted connection.
- Each pair has its own key, so there is no shared group key to renew. Removing a
  device deletes its `K_pair` and id. It keeps what it already received.
- If A is paired with B and B with C, entries still travel from A to C through B.
  The app says so.
- Device key, paired devices and `K_pair` are stored in the snapshot file next to
  the entries, so they are encrypted with them and every rotation covers them.
  They are never part of exports or of the data sent to other devices.
- Sync is on by default and runs while the app is unlocked. Without a paired
  device and without an open pairing screen, the app opens **no** network
  connection.

### 2.4 Side files

With a lock set, no other file may reveal cycle data or contacts:

| File | Rule |
|---|---|
| `svea_peers.json` | Removed. Paired devices live in the snapshot file. |
| `svea_notified.json` | Computers only. Holds predicted dates. Deleted when a lock is set, not written while one exists. |
| Android: `reminders.xml` | Times of reminders, see below. Encrypted with its own Keystore key. |
| `svea_prefs.json` | May stay readable: language, style, reminder switches. |
| Logs | Never contain entries, dates, secrets, contacts, or peer names. |

Medical contacts (`Contact`) live inside the entries document next to daily
entries and are never written to a side file. Temporary unencrypted export and
report copies on mobile are deleted by `cleanup_app_exports` on startup (and
Android `Passing.clean`), and iOS `WKFileUploadPanel` import copies are deleted
right after reading and on startup (`cleanup_picked_files`). See
[Sharing](08-sharing.md).

**What Süvea is used for** (following the cycle, getting pregnant, not getting
pregnant, being pregnant) is as private as an entry. So are the contraception, its next date, the
time of its reminder and the day the pill was last marked as taken; only that last
day is kept, no history. All of it is stored, encrypted, synced and deleted with
the entries, never in `svea_prefs.json`, and no notification mentions it, not even
on a computer with details turned on.

**Pregnancy.** The last period, the due date, the day a pregnancy was marked as
over and the times in which no cycle was counted are kept in the same way, and
are part of an export. Süvea never asks how or why a pregnancy ended, so there is
no such entry. While a pregnancy is marked, no reminders are scheduled.

**Reminders on phones.** The phone shows them itself, also while Süvea is locked
or closed. So it must know the time without the passphrase. It gets only the times
(9:00 for the cycle, the chosen one for contraception) and the text "You have a reminder.", never what a reminder is about,
and there is no switch for more detail.

- Android: an alarm for the next time and an encrypted list of the times. The key
  stays in the Keystore and needs no unlock, because the app is closed when the
  list is read.
- iOS: the system's notification centre keeps the times.
- At most 60 at once, because iOS keeps no more than 64. A daily reminder
  therefore ends after two months in which Süvea was not opened.
- **What remains visible:** someone who can read the system's list of alarms sees
  the day of the next reminder. Together with the days ahead in
  `svea_prefs.json`, that suggests the date of a predicted event. An alarm at the
  same time every day suggests a daily pill. Turning
  reminders off removes the alarm and the list.
- The list is replaced after every change of entries, settings or language, and
  cleared by "Delete everything". A locked app leaves it as it is.

## 3. Rust types and zeroization

Target crates for the v2 snapshot envelope (`chacha20poly1305` and `hkdf` are
not yet in `Cargo.toml`; current workspace versions live in
[Dependencies](11-dependencies.md)):

```toml
# Cargo.toml (core, target v2 envelope)
rusqlite         = { version = "0.44", features = ["bundled"] }
argon2           = { version = "0.6", features = ["zeroize"] }
chacha20poly1305 = "0.10"
hkdf             = "0.12"
hmac             = "0.13"
sha2             = "0.11"
zeroize          = { version = "1.9", features = ["derive"] }
secrecy          = "0.10"
rand             = "0.10"
```

```rust
use rand::RngCore;
use secrecy::SecretBox;

pub type Key256 = SecretBox<[u8; 32]>;

/// Fills the heap allocation in place, without our own stack copy.
pub fn generate_key() -> Key256 {
    SecretBox::init_with_mut(|buf: &mut [u8; 32]| rand::rngs::OsRng.fill_bytes(buf))
}
```

Locking drops the `EntryDoc`, the cache and all keys. Today the document and the
cache live in `Store` in `packages/ui`, so `Store::lock()` is the one place that
does it.
Buffers from the platform are zeroized right after the copy. Decrypted snapshot
bytes and typed secrets are `Zeroizing` too.

## 4. `keymeta.json`

```json
{
  "format_version": 2,
  "kdf": { "alg": "argon2id", "m_kib": 65536, "t_cost": 3, "p_cost": 1 },
  "throttle": { "fail_count": 0, "next_allowed_at_unix": 0 },
  "android_w_bio": null,
  "slots": [
    { "id": "slot_a", "salt_b64": "...", "w_pin": { "nonce_b64": "...", "ct_b64": "..." }, "w_pin_pending": null },
    { "id": "slot_b", "salt_b64": "...", "w_pin": { "nonce_b64": "...", "ct_b64": "..." }, "w_pin_pending": null }
  ]
}
```

- **Slot payload**, always 65 bytes: `namespace(1) || MEK(32) || other(32)`. In the
  real slot `other` is the decoy's `MEK`; in the decoy slot it is random. Which
  slot is real is drawn at random during setup.
- **AAD of `w_pin`:** `format_version || slot id || kdf parameters || salt`, so
  blobs cannot be swapped and parameters cannot be changed unnoticed.
- `w_pin_pending` has the same shape as `w_pin`, with its **own fresh nonce**. It
  is used only for rotating the `MEK` and shares the slot's salt. Changing the
  passphrase uses a new salt and replaces `w_pin` directly (§6.5).
- **Argon2id:** `m=64 MiB, t=3, p=1`, or `m=32 MiB` on weak devices. `argon2`
  0.5 computes lanes one after another, so `p=4` would only help an attacker who
  has parallel hardware (the workspace now uses `argon2` 0.6; this lane behavior
  has not been re-checked in 0.6). Unlocking always costs two runs (§6.3):
  measure the total on
  real phones and aim for under 1 second. Always use the stored parameters, and
  reject absurd values before allocating memory.
- **Secrets:** at least 6 characters, on every platform (decided 26 Dec 2026). The
  app shows how hard a new passphrase is to guess and suggests three or four
  random words, but never blocks a weak one. On desktops nothing but the
  passphrase protects copied files (§1.2), so a short one is a real risk there.
- `keymeta.json` is as important as the data: without it nothing can be opened.
  Keep one verified copy (`keymeta.json.old`) and delete it once a passphrase
  change or rotation is complete, because it still accepts the old secret. Then
  write a second identical copy, `keymeta.json.bak`, so that one damaged file
  does not lock the user out. Both are always replaced together.
- **An unencrypted snapshot next to `keymeta.json` is never accepted silently.**
  Setting up a lock writes the encrypted snapshot to a `.new` file first, then
  `keymeta.json`, then renames the `.new` file. After a crash in between, unlocking
  finishes from the `.new` file, which only the right key can open. Without a
  valid `.new` file, show the recovery screen. Otherwise someone with access to the
  folder could plant entries or a paired device.

## 5. Platform shims

### 5.1 iOS

- **Device key without passphrase (`devicekey.json`):** random 256-bit `MEK`
  stored in the iOS keychain under `AfterFirstUnlockThisDeviceOnly` (unique
  random id per key, never reused). Never synced to iCloud and cannot be opened
  if a phone backup is restored onto another phone; the recovery screen says so.
  `devicekey.json` holds only `{ version, id, sealed: [] }` and is deleted (along
  with the keychain item) once a passphrase is set.
- **Device binding (target):** §1.2, no biometric ACL (not yet built).
- **`W_bio`:** keychain item holding the real `MEK` under a unique random
  account id (`dev.suvea.app.biometric-key`), with `biometryCurrentSet` and
  `WhenUnlockedThisDeviceOnly`. Leaves no key material in `keymeta.json`
  (`bio.sealed` is empty; `bio.id` names the item). Becomes invalid when Face ID
  or Touch ID enrolment changes, never falls back to the device passcode.
  Enabling writes the item and reads it back immediately (triggering one real
  biometric prompt and verifying the key). `NSFaceIDUsageDescription` is declared
  via `Dioxus.toml [permissions] biometrics`.
- Keychain items survive uninstalling the app. On first start without a data
  folder, delete leftovers (target).

### 5.2 Android

- **Device key without passphrase (`devicekey.json`):** non-exportable Keystore
  AES-256-GCM key (`suvea-device-key-<id>`, unique random id never reused)
  sealing the `MEK` as `IV (12B) ‖ ciphertext + tag` in `devicekey.json`.
  Deliberately **not** StrongBox-backed: some phones have a slow or unreliable
  StrongBox, and losing the device key would lose the entries; Android uses
  regular hardware-backed TEE storage where available. Deleted once a passphrase
  is set.
- **Device binding (target):** Keystore HMAC key, `setIsStrongBoxBacked(true)`
  with TEE fallback (not yet built).
- **`W_bio`:** Keystore AES-256-GCM key (`suvea-bio-key-<id>`, unique random id
  never reused) with `setUserAuthenticationRequired(true)`,
  `setUserAuthenticationParameters(0, AUTH_BIOMETRIC_STRONG)` on API 30+,
  `setUserAuthenticationValidityDurationSeconds(-1)` on API 28–29,
  `setInvalidatedByBiometricEnrollment(true)`, and StrongBox with TEE fallback.
  Used through framework `android.hardware.biometrics.BiometricPrompt` with a
  `CryptoObject` (implemented in `packages/ui/android/MainActivity.kt` via
  `dx`'s `android_main_activity` config, no extra AndroidX dependency). One
  prompt per operation; strong biometrics (Class 3) only; weak face unlock and
  phone PIN are never accepted. `MainActivity.onStop()` cancels any active
  prompt when the app goes to the background. API levels below 28 do not offer
  biometrics.
- The keystore holds only the wrapping key, so `IV (12B) ‖ ciphertext + tag` is
  stored in `keymeta.json` under `bio` alongside the key id.

### 5.3 Desktop

No biometrics and no device binding in M1. The app says that the passphrase is
the only protection.

## 6. Unlock and decoy

### 6.1 First setup

1. Create the device binding key.
2. Generate `MEK_real` and `MEK_decoy`.
3. The user chooses a passphrase or PIN and optionally a second one for the decoy.
   Without a second one, the decoy slot is sealed with a random secret that is
   thrown away. Two slots therefore exist on **every** installation and prove
   nothing.
4. Seal both payloads into randomly assigned slots.
5. If wanted, and no decoy is in use: wrap `MEK_real` as `W_bio`.
6. Write both snapshots, the decoy with 3–6 believable cycles generated for this
   installation (not a fixed sample that could be recognised), then zeroize.
7. Offer an encrypted export (§8).

### 6.2 Biometric unlock

1. The platform releases `MEK_real`; `core` copies it and clears the buffer.
2. Derive the subkeys, open the real snapshot and build the cache.
3. If the snapshot does not open, or any slot still has a `w_pin_pending`, ask for
   the passphrase and run §7.3. A rotation was interrupted, and only the passphrase
   can finish it.

Biometrics identify the person, not the intention, so they always open the real
data. **Turning on a decoy therefore turns biometrics off.** Otherwise someone
could compare what the finger opens with what the PIN opens. Users without a
decoy get a "lock down now" action that deletes `W_bio`.

### 6.3 Passphrase or PIN unlock

1. Refuse while `next_allowed_at_unix` is in the future. If the clock was set
   back, never wait longer than the full delay for the current count.
2. **Save the failed-attempt count before checking**, so that killing the app does
   not give free guesses.
3. **Always process both slots completely** (Argon2id, device binding, decryption),
   including `w_pin_pending` if present, before answering.
4. No match: 1 s, 2 s, 4 s and so on, up to 15 minutes. The message never says
   whether the secret was wrong or the blob is damaged.
5. Match: reset the counter and open that slot. If the same secret opens both, the
   real slot wins, so data can never become unreachable. The app never reports
   that the two secrets are equal.
6. **Correct secret, but the snapshot is damaged or missing:** show the recovery
   screen (try again, save a copy, start fresh and keep the old files). Nothing is
   written before the user decides.

### 6.4 Keeping the decoy believable

- Every real save also re-encrypts the decoy with a new nonce, so both files
  always have the same size step and time. This works because the real slot holds
  `MEK_decoy`.
- The reverse is impossible by design: a decoy session cannot encrypt the real
  slot again. **Its save must still rewrite the real file with the same bytes**, so
  that both files keep the same time. Someone who compares copies made before and
  after can still see that only one of them changed (open point for M2).
- From time to time the real session adds plausible entries to the decoy, so that
  its history does not end at setup.
- Sync and pairing are not available in a decoy session and appear as "not set
  up". Reminders keep following the real entries.
- `core`, not the UI, enforces that a decoy session cannot reach the real slot.

### 6.5 Changing a secret

Needs the current secret, because the session does not keep the KEK. Use a new
salt and nonce, write atomically, verify by reading back, then delete the old
copy. The `MEK` and `W_bio` stay the same.

## 7. Rotation and recovery

### 7.1 Biometrics changed

`W_bio` reports "invalidated" or "not found". Ask for the passphrase ("Biometrics
changed. Enter your passphrase to turn them on again."), then wrap the same `MEK`
again. The snapshot is not touched.

### 7.2 Rotating the MEK

Needs the passphrase, because a biometric session has no KEK. Rotating protects
future data; it does not protect copies made earlier.

1. Generate `MEK_new` and derive its subkeys.
2. Write the snapshot under the new key to `slot_x.new`, `sync_all()`, then
   read it back and decrypt it.
3. **Commit 1:** store `MEK_new` as `w_pin_pending`, keep `w_pin`. Atomic write.
4. Rename `slot_x.new` to `slot_x`, `fsync` the folder.
5. Wrap `MEK_new` as `W_bio`.
6. **Commit 2:** `w_pin_pending` becomes `w_pin`; on Android the new
   `android_w_bio` goes into the same write. Delete old copies.

`MEK_decoy` is rotated the same way, but only from a decoy session. Afterwards the
real slot's copy of it no longer fits; upkeep (§6.4) then stops until the user
sets the decoy up again.

### 7.3 Recovery after a crash

| Crash | On disk | Next unlock |
|---|---|---|
| Before commit 1 | Old snapshot, no pending key | Opens normally. Delete the orphaned `.new`; its key is gone. |
| Between commit 1 and the rename | Old snapshot, `.new`, pending key | New key fails, old key works. Remove `.new` **after** the pending key is cleared. |
| After the rename | New snapshot, pending key, possibly an old `W_bio` | Biometrics fail, so ask for the passphrase (§6.2). The new key works: finish steps 5 and 6. |
| After commit 2 | Finished | Opens normally. |

If neither key opens the snapshot, show the recovery screen and write nothing.

### 7.4 Forgotten passphrase

Without biometrics or an export, the data cannot be recovered. This is intended.
Offer "start fresh and keep the old files", and say it clearly at setup.

## 8. Export and import

- **Encrypted export (recommended):** the entries snapshot, not the cache, in the
  §2.1 envelope with its own magic `SVEX`. The key comes from Argon2id with a new
  salt and an export passphrase of at least 12 characters, **without** device
  binding, so it opens on any device. Salt and KDF parameters are in the header
  and in the AAD.
- **Import** decrypts, checks and merges into the open document, saves under the
  local key and rebuilds the cache. A failed import changes nothing.
- **Readable export (JSON, Excel)** stays available for doctors or other apps. The
  app warns that the file is not encrypted and asks for confirmation when a lock
  exists.
- Exports contain only the open slot. Device keys, `K_pair` and the decoy's key
  are never exported. The app never uploads exports.

## 9. Automatic lock and screen privacy

- **At once:** cover the screen on `sceneWillResignActive` (iOS) and `onPause`
  (Android). Android also sets `FLAG_SECURE`.
- **Default:** `Session::lock()` on `sceneDidEnterBackground` and `onStop`.
  Unsaved text in the editor is saved to the encrypted slot first, so that a phone
  call does not delete it.
- **Optional 15 seconds of grace:** the document and the cache close immediately;
  only the `MEK` stays in memory. iOS may freeze the app before the timer fires, so
  the key can stay in frozen memory until the app resumes or is ended. On resume,
  check the elapsed time first. Default is 0 seconds.
- **Desktop:** lock when the system locks or sleeps, and 5 minutes after the last
  input, also while the window is minimised or behind others.
- Camera permission dialogs, file pickers and OS biometric prompts do not lock
  the app, for 5 minutes at most. Sending the app to the background during a
  biometric prompt cancels it and keeps the app locked.
- A lock that is due stays due until it has happened, also when the data store was
  busy at that moment and the user comes straight back.

| Concern | Android | iOS |
|---|---|---|
| Screenshots, recording | `FLAG_SECURE` | Accepted gap |
| App switcher preview | Covered by `FLAG_SECURE` | Cover on `willResignActive` |
| Notifications on the lock screen | No cycle details by default | No cycle details by default |

## 10. M1 acceptance gates

1. **Tampering:** a flipped bit in header, nonce or ciphertext fails. Swapping the
   two slot files fails. Changed KDF parameters or salt fail.
2. **Nothing readable gives the decoy away:** no file name, header, JSON field or
   log line contains the namespace, and a setup with a decoy cannot be told from
   one without by names, sizes or fields.
3. **Cache:** no cache file exists while a lock is set, `temp_store` is `MEMORY`,
   and a damaged cache never blocks entries.
4. **Zeroization:** no stack copy in `generate_key()`; keys, codes and decrypted
   snapshots are `Zeroizing`.
5. **Crash matrix:** stop after every step of §7.2, then unlock by
   passphrase and by biometrics. No entry is lost.
6. **Decoy:** the decoy opens only decoy data, export never reaches the real slot,
   and both slots are always processed.
7. **Throttle:** a kill during checking still counts, the delay survives a restart,
   and changing the clock cannot lock the user out.
8. **Damage after a correct secret** leads to the recovery screen and writes
   nothing.
9. **Lock:** after a background event the document and cache are gone and every
   query is refused until the next unlock.
10. **Sync:** an unpaired device that knows the id gets nothing. A code works once,
    expires, and stops after 5 wrong proofs. Rotating the `MEK` does not break
    sync. A removed device gets nothing more. Without paired devices the app makes
    no network connection.

## 11. What the app does today

| Area | Today | Target |
|---|---|---|
| Snapshot | AES-256-GCM, random 96-bit nonce, `MEK` used directly (no HKDF subkeys), header version bytes not authenticated in AAD, no plaintext size padding | §2.1 |
| Passphrase | Argon2id (32 MiB, t=3, p=1), at least 6 characters, no device binding | §1.2, §4 |
| Throttle | Persisted, 15 minutes at most, survives clock changes; counted before the check. Biometric failure/cancel never increments it and only successful unlock clears it. | Same |
| Rotation | Survives a crash at every step (tested). Removes `W_bio` and deletes the old biometric key after commit (or on crash recovery). | §7.2 adds slots |
| Recovery screen | Done (including device-key failures on phones). Open gap: `LockScreen` does not yet offer a forgotten-passphrase "start fresh" option without a damaged file. | §7.4 |
| Cache | In memory on phones (always) and whenever a lock exists; plain SQLite with `PRAGMA secure_delete = ON` on desktop without a lock. `PRAGMA temp_store = MEMORY` on every connection. | §2.2 |
| Biometrics | Built for Android (framework `BiometricPrompt` + `CryptoObject`, Class 3 strong biometrics only, API 28+, `MainActivity.kt` + JNI) and iOS (Keychain `biometryCurrentSet` + `WhenUnlockedThisDeviceOnly` + `LAContext`, `NSFaceIDUsageDescription`). Off by default; requires passphrase; never on computers. Shared `ui/biometric_switch.rs` component is used in Lock settings and right after setting the passphrase in First Start. Lifecycle & UI tested with stand-in. Fingerprint unlock checked on a Motorola Edge 40 with Android 15 (2026-12-26): strong biometric, bound to the key, asked once by itself when the app came back. Not yet checked there: a newly added fingerprint must switch it off. **Never run on a real iPhone**. | Same |
| Decoy | Not connected (planned for M2) | M2 (§6) |
| Sync | Pairing by code or QR, own key per pair, permanent id, removed devices refused (`iroh` 1.7 with hybrid post-quantum key exchange `X25519MLKEM768` via `tls-ring-ml-kem`) | Same |
| Side files | `svea_notified.json` is encrypted like the entries on phones without a lock, and deleted (never written) once a passphrase lock exists. Paired devices and medical contacts are inside the snapshot file. Leftover mobile export/report and iOS import copies are removed on startup (and right after import on iOS). | §2.4 |
| Doctor's report (PDF) | Optional password (at least 8 characters) encrypts both PDF content and metadata with AES-256 (`lopdf`, random file key and random owner password). Without a password the file is unencrypted and the UI says so. Printed name and password are never stored. Never sends on its own. Not tried on phones yet. | Same |
| Medical contacts | Stored, encrypted, synced, and exported inside the entries document. Never calls or sends on its own. Not tried on phones yet. | Same |
| Automatic lock | Phones: in the background (checked on Android, never on a real iPhone); OS biometric prompt exempt while open and cancelled/kept locked on background. Desktop: after 5 minutes without input; system lock and sleep on Windows only (macOS and Linux OS lock/sleep not yet built). | §9 |
| Unencrypted snapshot next to a lock (or device key) | Refused, recovery screen (both passphrase and biometric unlock share the same check) | Same |
| Key file | Two identical copies (`keymeta.json`, `keymeta.json.bak`), checked by reading back; limits on Argon2id values; optional `bio` record (`{ id, sealed }`). Open gap: `w_pin` does not yet authenticate metadata/KDF params in AAD. | §4 adds slots and AAD |
| No lock set | **Phones:** always encrypted from first start using `devicekey.json` + Android Keystore (TEE, not StrongBox on purpose) or iOS keychain (`AfterFirstUnlockThisDeviceOnly`, keys never reused; backup restored to another phone cannot be opened). Setting a passphrase creates a new `MEK` and deletes `devicekey.json` + the device key. Checked on the Motorola Edge 40: `devicekey.json` is gone after setting a passphrase and the entries file holds no readable text. **Not tested on a real iPhone**. **Desktop:** entries are stored unencrypted and the UI says so clearly. | Done (D-2) |
| Android | `FLAG_SECURE`, `allowBackup="false"`, `dataExtractionRules` (Android 12+, `suvea_backup.xml`: nothing goes into cloud backup or device transfer), `USE_BIOMETRIC`, and `MainActivity.kt` biometric helper built into APK. `FLAG_SECURE` is set in `MainActivity.onCreate` before the first frame. Checked on a Motorola Edge 40 with Android 15 (2026-12-26): the window is marked secure, the device key is created and opens the entries again, the app locks in the background and opens by fingerprint. A transfer to a new phone has not been tried yet. | §0, §9 |
| iOS | Needs iOS 16.2. The app has been built and used by automated tests in the iPhone and iPad simulator (entries, export, import, update, camera question). It has **never run on a real iPhone**. Keychain device key (`device_key_ios.rs`), biometric backend (`biometric_ios.rs`), QR scanner (`qr_scan_ios.rs`: AVFoundation hands over only the text of the code, no picture is stored), export/mail (`share_ios.rs`), and backup exclusion (`isExcludedFromBackup`, `data_dir_ios.rs`) are built; the simulator workflow checks backup exclusion, update persistence, and that no export copy is left behind. | §0, §5.1, §9 |

**Not yet tested on real hardware:** Android biometric unlock after a new fingerprint was added, the doctor's report and medical contacts on Android and iPhone, macOS and Linux interactive use (built and tests run on GitHub only), and everything on a real iPhone (including Keychain device key `device_key_ios.rs`, `biometryCurrentSet` + `LAContext` in `biometric_ios.rs`, and the permission texts for Face ID and the camera in `packages/ui/ios/*.lproj`).

## 12. Open decisions

| ID | Question | Recommendation |
|---|---|---|
| D-1 | SQLCipher file or in-memory cache? | **Decided: in memory** (owner, 2026-12-25). Measure the rebuild time with 10 years of entries. |
| D-2 | What protects data when no lock is set? | **Decided and built for phones** (2026-12-26): on phones, `MEK` is sealed in `devicekey.json` by the Android Keystore (TEE, deliberately not StrongBox) or iOS keychain (`AfterFirstUnlockThisDeviceOnly`), with unique key ids that are never reused, in-memory cache, and encrypted `svea_notified.json`; an iOS backup restored to another phone cannot open the entries. On desktop, entries are unencrypted without a passphrase and the UI says so clearly. |
| D-3 | How are devices paired? | **Decided:** QR code or one-time code, §2.3 (owner, 2026-12-25). |
| D-4 | Is the decoy part of M1? | **Decided: M2** (owner, 2026-12-25). M1 already uses the two-slot format, with the second slot sealed by a discarded random secret (§6.1). |
| D-6 | Support for older files? | **Decided: none.** There are no users yet, so formats may change without conversion (owner, 2026-12-25). |
| D-5 | Rotate the `MEK` every year automatically? | **No.** Only on request or after suspected exposure: each rotation adds risk and does not protect old copies. |

---

← [9. Sharing](08-sharing.md) | → [11. Database](10-database.md) | ← [Index](README.md)
