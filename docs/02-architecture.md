# 3. Architecture

← [Specification Index](README.md)

```text
+-------------------------------------------------------+
| packages/ui  (menstrual-ui, binary: suvea)            |
|  Dioxus 0.7 UI in system WebView (wry/tao)            |
|  screens, themes, 7 locales, 31 Learn guides          |
|  Store, background sync runtime, platform shims       |
+---------------------------+---------------------------+
                            |
           +----------------+----------------+
           v                                 v
+---------------------+           +---------------------+
| packages/core       |           | packages/sync       |
| (menstrual-core)    |           | (menstrual-sync)    |
|  model, purpose,    |           |  Iroh 1.7 QUIC      |
|  pregnancy,         |           |  one-time pairing   |
|  predictions,       |           |  K_pair HMAC auth   |
|  patterns, symptom, |           |  snapshot exchange  |
|  contact, report,   |           +----------+----------+
|  reminders,         |                      |
|  export (JSON/XLSX),|                      | Iroh QUIC
|  EntryDoc,          |                      | (direct or
|  rusqlite cache,    |                      |  relay)
|  security,          |                      v
|  device_key, traits |           [ Other paired device ]
```

## Workspace layout

The Cargo workspace (`Cargo.toml`) has three crates:

- **`packages/core` (`menstrual-core`):** pure Rust, no GUI and no platform
  I/O. Holds the data model (`model`, `purpose`, `pregnancy`, `symptom`,
  `contact`), forecasting (`predictions`, `patterns`), doctor's report data
  (`report`), reminder scheduling math (`reminders`), JSON and Excel
  export/import (`export`), the entries document (`sync::EntryDoc`), the
  `rusqlite` read cache (`cache`), encryption and passphrase helpers
  (`security`, `device_key`, `strength`), and platform traits (`traits`).
- **`packages/sync` (`menstrual-sync`):** peer-to-peer transport over Iroh 1.7
  (QUIC). Handles one-time code / QR pairing (`code`, `pairing`), per-pair HMAC
  authentication (`protocol`), and symmetric snapshot exchange (`node`).
- **`packages/ui` (`menstrual-ui`, binary `suvea`):** Dioxus 0.7 app, CSS
  themes, 7 locale JSON files (`packages/ui/i18n/`), 31 Learn articles
  (`packages/ui/content/learn/`), the `Store` composition layer (`src/store.rs`),
  the background sync worker (`src/sync.rs`), doctor's report layout and PDF
  output (`report.rs`, `report_pdf.rs`, `ui/report.rs`), medical contacts UI
  (`ui/contacts.rs`), report delivery and phone dialing (`send.rs`), shared
  biometric switch (`ui/biometric_switch.rs`), and thin per-platform shims:
  - **Windows:** Win32 `ShellExecuteW` (`share.rs`), OS lock/sleep listener
    (`os_lock_windows.rs`), single-instance guard (`single_instance_windows.rs`),
    custom titlebar (`titlebar_windows.rs`), `notify-rust`, `arboard`.
  - **Linux:** notifications over D-Bus (`notify-rust` with feature `z`),
    `xdg-open` (`share.rs`), `arboard`.
  - **Android:** JNI calls (`jni` + `ndk-context`) and `packages/ui/android/MainActivity.kt`
    for Keystore device keys (`device_key_android.rs`), `BiometricPrompt`
    (`biometric_android.rs`), alarms (`notify_android.rs`), `MediaStore.Downloads`
    export (`export_android.rs`), `FileProvider` sharing and dialing (`Passing`
    in `MainActivity.kt`), camera QR scanning (`qr_scan.rs`), clipboard, data
    directory, and `FLAG_SECURE` (`system_bars_android.rs`).
  - **iOS (needs iOS 16.2; built and exercised in simulators, never run on a
    real iPhone):** `objc2` and `security-framework` for Keychain device keys
    (`device_key_ios.rs`), Face ID / Touch ID (`biometric_ios.rs`),
    `UNUserNotificationCenter` (`notify_ios.rs`), `UIActivityViewController` and
    `objc2-message-ui` mail window (`share_ios.rs`), `AVFoundation` QR scanning
    (`qr_scan_ios.rs`), data folder without backups (`data_dir_ios.rs`), clock
    colour (`system_bars_ios.rs`), and clipboard.
- **Folder of the entries** (`default_data_dirs` in `store.rs`), always
  `dev.suvea.app/svea_data` inside (never the program folder, so updates and
  uninstalls leave entries alone):
  - Windows: `%LOCALAPPDATA%` (plus `%LOCALAPPDATA%\dev.suvea.app\webview`)
  - macOS: `~/Library/Application Support`
  - iOS: `Library/Application Support` in the app's own folder (excluded from
    backups by `data_dir_ios.rs`)
  - Linux: `$XDG_DATA_HOME`, by default `~/.local/share`
  - Android: the app's private files folder, directly as `svea_data`
  No copies are left behind after import or export (see
  [Sharing](08-sharing.md) and [Security](09-security.md)).

## Storage and sync decision

See [Database](10-database.md) and [Security](09-security.md) for full details.

- **Source of truth:** `core::sync::EntryDoc`, a small field-level
  newest-value-wins entries document with no edit history. All writes land here
  first, are persisted atomically to disk (encrypted on phones from first start
  and on computers once a passphrase is set), and sync peer-to-peer between
  paired devices over Iroh.
- **Read cache:** `rusqlite` (`bundled`) is rebuilt from `EntryDoc` on open and
  after changes. It is never written directly. On phones and whenever a
  passphrase is set, the cache stays in memory only. SQLCipher and libSQL are
  not used.
- **No server:** Iroh tries direct and hole-punched QUIC connections first and
  falls back to public relays forwarding ciphertext only. Without a paired
  device and without an open pairing screen, Süvea opens no network connection.

## Platform status

- **Windows and Android:** built and tested on real devices.
- **iPhone and iPad (iOS):** needs iOS 16.2. The app has been built and used by
  automated tests in the iPhone and iPad simulator (entries, export, import,
  update, camera question). It has never run on a real iPhone.
- **macOS and Linux:** built and their tests run on GitHub. Nobody has used the
  app there yet. Linux sends notifications over D-Bus.

---

← [2. Requirements](01-requirements.md) | → [4. UI / UX](03-ui-ux.md) | ← [Index](README.md)
