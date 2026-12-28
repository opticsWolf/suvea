# 12. Dependencies Summary

← [Specification Index](README.md)

All three workspace crates (`packages/core/Cargo.toml`,
`packages/sync/Cargo.toml`, and `packages/ui/Cargo.toml`) use **Rust edition
2024**. Actual workspace dependencies:

| Concern | Crate(s) | Package |
|---|---|---|
| UI framework | `dioxus` 0.7 (`desktop`, `mobile`) | `menstrual-ui` |
| Dates and time | `chrono` 0.4 | `core`, `ui`, `sync` (dev) |
| Serialization and JSON | `serde` 1, `serde_json` 1 | `core`, `ui` (and `ui` build) |
| Excel export and import | `rust_xlsxwriter` 0.107, `calamine` 0.41 (shares `zip` 9 with writer) | `core` |
| Entries document | Own implementation (`core::sync::EntryDoc`) | `core` |
| Doctor's report as a PDF | `krilla` 0.8.2 (`simple-text`), `skrifa` 0.42 (matches `krilla`), `lopdf` 0.48 (AES-256 encryption) | `ui` |
| Read cache | `rusqlite` 0.44 (`bundled`) | `core` |
| Encryption and KDF | `aes-gcm` 0.11 (`zeroize`), `argon2` 0.6 (`zeroize`) | `core`, `sync` |
| Pairing MAC and constant-time checks | `hmac` 0.13, `sha2` 0.11, `subtle` 2 | `sync`, `ui` |
| Secret handling and RNG | `secrecy` 0.10, `zeroize` 1.9, `rand` 0.10 | `core`, `sync`, `ui` |
| P2P sync transport | `iroh` 1.7 (`X25519MLKEM768` via `tls-ring-ml-kem`, 1.0 n0 relays), `tokio` 1, `unicode-segmentation` 1.14 | `sync`, `ui` |
| QR codes and scanning | `qrcode` 0.15, `rqrr` 0.11, `base64` 0.23 | `ui` |
| Logging | `tracing` 0.1, `tracing-subscriber` 0.3 (`env-filter`) | `ui` |
| Build helpers | `hypher` 0.1.8 (hyphenation), `serde_json` 1 (Learn article list), `winresource` 0.1.34 | `ui` (build) |
| Desktop platform | `notify-rust` 4 (adds feature `z` on Linux for D-Bus), `arboard` 3 | `ui` (desktop) |
| Android platform | `jni` 0.22, `ndk-context` 0.1, `libc` 0.2 | `ui` (android) |
| iOS platform | `objc2` 0.6, `objc2-foundation` 0.3, `objc2-ui-kit` 0.3, `objc2-message-ui` 0.3 (mail window with PDF), `objc2-user-notifications` 0.3, `objc2-av-foundation` 0.3, `objc2-core-foundation` 0.3, `objc2-quartz-core` 0.3, `block2` 0.6, `dispatch2` 0.3, `security-framework` 3 | `ui` (ios) |
| Property testing | `proptest` 1 | `core` (dev) |

**Planned (not yet in `Cargo.toml`):** `chacha20poly1305` and `hkdf` for the
v2 snapshot envelope and key derivation described in [Security](09-security.md).

**Not used:** SQLCipher, `libsql`, `dioxus-tauri`, `fluent`, `ring`, `keyring`,
`waterkit_biometric`, and Tabler Icons (see [Database](10-database.md) for why
the earlier CRDT library was replaced by `EntryDoc`).

For full third-party license notices (including bundled fonts), see
[THIRD-PARTY-LICENSES.md](../THIRD-PARTY-LICENSES.md).

---

← [11. Database](10-database.md) | → [13. Risks](12-risks.md) | ← [Index](README.md)
