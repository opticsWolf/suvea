# 12. Dependencies Summary

← [Specification Index](README.md)

Actual workspace dependencies across `packages/core/Cargo.toml`,
`packages/sync/Cargo.toml`, and `packages/ui/Cargo.toml`:

| Concern | Crate(s) | Package |
|---|---|---|
| UI framework | `dioxus` 0.7 (`desktop`, `mobile`) | `menstrual-ui` |
| Dates and time | `chrono` 0.4 | `core`, `ui`, `sync` (dev) |
| Serialization and JSON | `serde` 1, `serde_json` 1 | `core`, `ui` |
| Excel export and import | `rust_xlsxwriter` 0.99, `calamine` 0.36 | `core` |
| Entries document | Own implementation (`core::sync::EntryDoc`) | `core` |
| Read cache | `rusqlite` 0.32 (`bundled`) | `core` |
| Encryption and KDF | `aes-gcm` 0.10 (`zeroize`), `argon2` 0.5 (`zeroize`) | `core`, `sync` |
| Pairing MAC and constant-time checks | `hmac` 0.12, `sha2` 0.10, `subtle` 2 | `sync`, `ui` |
| Secret handling and RNG | `secrecy` 0.10, `zeroize` 1.8, `rand` 0.8 | `core`, `sync`, `ui` |
| P2P sync transport | `iroh` 0.98, `tokio` 1, `unicode-segmentation` 1.13 | `sync`, `ui` |
| QR codes and scanning | `qrcode` 0.14, `rqrr` 0.11, `base64` 0.22 | `ui` |
| Logging | `tracing` 0.1, `tracing-subscriber` 0.3 | `ui` |
| Build helpers | `hypher` 0.1.8 (hyphenation), `winresource` 0.1.34 | `ui` (build) |
| Desktop platform | `notify-rust` 4, `arboard` 3 | `ui` (desktop) |
| Android platform | `jni` 0.22, `ndk-context` 0.1, `libc` 0.2 | `ui` (android) |
| iOS platform | `objc2` 0.6, `objc2-foundation`, `objc2-ui-kit`, `objc2-user-notifications`, `objc2-av-foundation`, `objc2-core-foundation`, `objc2-quartz-core`, `block2`, `dispatch2`, `security-framework` 3 | `ui` (ios) |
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
