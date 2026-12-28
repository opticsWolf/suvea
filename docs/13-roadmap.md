# 14. Roadmap

← [Specification Index](README.md)

This page shows what is built today, what remains before a first store
release, and what is planned for later milestones. No store release and no
download yet.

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
  stale pause, and positive ovulation test adjusting its own cycle), past
  cycles, length trends, daily bleeding, frequent symptoms, symptoms expected
  soon, symptoms and feelings by phase, mood curve, and cards for a pregnancy,
  with symptom tiles supporting details, strength, and an Energy tile.
- **Doctor's report and medical contacts:** A4 PDF report in its own language
  with optional AES-256 password (save, share, email; never sends on its own),
  and encrypted, synced medical contacts with a call button on urgent notes
  (never calls on its own). See [Sharing](08-sharing.md).
- **UI and content:** Dioxus 0.7 adaptive layout (phone, tablet, desktop), 3
  styles (Aurora, Bloom, Midnight), adjustable text size, 7 languages (EN, DE,
  IT, ES, FR, TR, RU), 31 illustrated offline Learn articles, demo mode,
  licenses page, and no future-day entries.
- **Export and import:** JSON and Excel (`.xlsx`, including medical contacts)
  export and previewed loss-averse import, unencrypted warning, desktop
  Downloads + OS open, Android `MediaStore.Downloads`, and iOS
  `UIActivityViewController` (exercised in simulator, never run on a real
  iPhone), with temporary copy cleanup (`cleanup_app_exports`,
  `cleanup_picked_files`).
- **Peer-to-peer sync:** Iroh 1.7 QUIC transport (with hybrid post-quantum key
  exchange `X25519MLKEM768`), on by default between paired devices, QR /
  12-character one-time code pairing, per-pair `K_pair` HMAC auth, persistent
  encrypted device identity, no network without pairs or open pairing screen.
- **Security (M1 core):** phone encryption from first start (Android Keystore
  TEE, iOS Keychain, iOS data folder excluded from backups), optional
  passphrase lock (at least 6 characters, Argon2id, persisted backoff),
  crash-safe key rotation, phone biometric unlock after passphrase (Android
  tested, iOS never on a real iPhone; also offered in First Start),
  lifecycle auto-lock (phones on background, desktop 5 min idle + Windows
  lock/sleep), neutral phone notifications, Android `FLAG_SECURE`,
  `allowBackup="false"` and `dataExtractionRules`, SQLite temporary data in memory.
- **Platforms and CI:** GitHub Actions runs tests on Windows, macOS, and Linux
  plus Android build check (`ci.yml`), iOS simulator tests on iPhone and iPad
  (the app requires iOS 16.2; the simulator runs a newer iOS; `ios.yml`), and
  release packaging (`release.yml`; see [Releasing](releasing.md)). Linux builds and sends notifications over D-Bus.
  Windows installer builds per-user NSIS setup via `dx bundle` (see
  [Windows Installer](windows-installer.md)).

## Before first store release (M1 finish)

| Area | Remaining work |
|---|---|
| **Hardware testing** | Run iOS build on a real iPhone (the app requires iOS 16.2 and has only run in simulators on a newer iOS; Keychain, Face ID / Touch ID, QR scan, notifications, sharing, mail, permission strings). Test Android biometric invalidation after adding a new fingerprint. Try the doctor's report PDF and medical contacts on Android and iPhone. Use the app on macOS and Linux (built and tests run on GitHub only). |
| **Security hardening** | Move snapshot and `keymeta.json` to the v2 envelope (`SVEA`, XChaCha20-Poly1305, HKDF subkeys, authenticated AAD, size padding), add mobile `DeviceBinder`, add forgotten-passphrase escape hatch on `LockScreen`, add encrypted export (`SVEX`), and add macOS/Linux OS lock listeners. |
| **Clinical and legal review** | Clinician and sexual-health educator review of all 31 Learn articles. Legal review of intended-use framing. |
| **Android sharing** | General JSON/XLSX exports use `MediaStore.Downloads`; optional `FileProvider` share sheet for those too (`FileProvider` is already used for the doctor's report PDF). |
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
