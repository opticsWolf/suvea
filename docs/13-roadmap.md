# 14. Roadmap

← [Specification Index](README.md)

This page shows what is built in the repository today, what remains before a
first store release, and what is planned for later milestones.

## Built today

- **Core and storage:** `EntryDoc` newest-value-per-field store (no edit
  history), `rusqlite` read cache (in memory on phones and whenever locked),
  atomic file writes, and recovery screen.
- **Four goals:** Following my cycle, Not getting pregnant (14 contraception
  methods, pill/renewal reminders, hidden fertile days for hormonal/IUD/
  sterilization), Getting pregnant (fertility signs, test timing, folic acid),
  and I am pregnant (week counter, estimated due date, paused forecasts, never
  asks why a pregnancy ended).
- **Forecasts and Insights:** calendar math (cold start, stated typical length,
  regular mean, Knaus-Ogino irregular ranges, confidence levels, late periods,
  stale pause), past cycles, length trends, daily bleeding, frequent symptoms,
  symptoms by phase, and mood curve.
- **UI and content:** Dioxus 0.7 adaptive layout (phone, tablet, desktop), 3
  styles (Aurora, Bloom, Midnight), adjustable text size, 7 languages (EN, DE,
  IT, ES, FR, TR, RU), 31 illustrated offline Learn articles, demo mode,
  licenses page, and no future-day entries.
- **Export and import:** JSON and Excel (`.xlsx`) export and previewed
  loss-averse import, unencrypted warning, desktop Downloads + OS open, Android
  `MediaStore.Downloads`, and iOS `UIActivityViewController` (untested).
- **Peer-to-peer sync:** Iroh 0.98 QUIC transport, on by default between paired
  devices, QR / 12-character one-time code pairing, per-pair `K_pair` HMAC
  auth, persistent encrypted device identity, no network without pairs or open
  pairing screen.
- **Security (M1 core):** phone encryption from first start (Android Keystore
  TEE, iOS Keychain), optional passphrase lock (at least 6 characters,
  Argon2id, persisted backoff), crash-safe key rotation, phone biometric unlock
  after passphrase (Android tested, iOS untested), lifecycle auto-lock (phones
  on background, desktop 5 min idle + Windows lock/sleep), neutral phone
  notifications, Android `FLAG_SECURE` and `allowBackup="false"`.
- **Windows installer:** per-user NSIS setup via `dx bundle` (see
  [Windows Installer](windows-installer.md)).

## Before first store release (M1 finish)

| Area | Remaining work |
|---|---|
| **Hardware testing** | Test iOS build on a real iPhone (Keychain, Face ID / Touch ID, QR scan, notifications, sharing, permission strings). Test Android biometric invalidation after adding a new fingerprint. Test macOS and Linux desktop builds. |
| **Security hardening** | Move snapshot and `keymeta.json` to the v2 envelope (`SVEA`, XChaCha20-Poly1305, HKDF subkeys, authenticated AAD, size padding), add mobile `DeviceBinder`, set `PRAGMA temp_store = MEMORY`, add Android `dataExtractionRules` and iOS `isExcludedFromBackup`, add forgotten-passphrase escape hatch on `LockScreen`, add encrypted export (`SVEX`), and add macOS/Linux OS lock listeners. |
| **Clinical and legal review** | Clinician and sexual-health educator review of all 31 Learn articles. Legal review of intended-use framing. |
| **Android sharing** | Optional `FileProvider` share sheet in addition to `MediaStore.Downloads`. |
| **Accessibility** | Real screen-reader testing (TalkBack, VoiceOver, NVDA/Narrator). |

## Later milestones (planned)

| Milestone | Scope | Acceptance gates |
|---|---|---|
| **M2** | Decoy database (two-slot storage, equal-work unlock, decoy upkeep, biometrics off when decoy active). Symptothermal rules engine (peak-day mucus, 3-over-6 thermal, combination rule, BBT outlier filter) and fertility cache tables. | Two-slot security gates in [Security](09-security.md#10-m1-acceptance-gates) pass; Sensiplan rule fixtures pass. |
| **M3** | Bayesian ovulation predictor (decoupled follicular/luteal priors, shrinkage personalization, anovulatory flagging) and Monte Carlo calibration harness. | Calibration harness reports 95% fertile-window coverage in `[93%, 97%]`. |
| **M4** | Opt-in offline wearable import (HealthKit / Health Connect) and clinical edge-case modes (postpartum/lactation, perimenopause, short luteal banner). | Offline-only import verified; edge-case fixtures pass. |
| **M5** | Offline LH strip camera reader (ratio-only, zero image persistence). | Ratio fixtures pass; zero image persistence verified. |
| **M6** | External security review of key management and platform FFI; closed beta before public store release. | Review findings triaged and resolved. |

---

← [13. Risks](12-risks.md) | ← [Index](README.md)
