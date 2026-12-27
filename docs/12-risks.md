# 13. Risks and Mitigations

← [Specification Index](README.md)

## Platform and hardware coverage

- **Untested platforms:** Süvea has been tested on Windows and Android only.
  The iOS code (Keychain device key, Face ID / Touch ID, QR scanner,
  notifications, sharing, and permission strings) is written and type-checked
  but has never run on a Mac or an iPhone. macOS and Linux have not been tested
  yet.
  - *Mitigation:* state platform status plainly everywhere; test every target
    on real hardware before any store release.
- **WebView differences:** Dioxus renders in the system WebView (`wry`/`tao`).
  Touch gestures, on-screen keyboards, and font rendering differ across
  WebView2, Android WebView, WKWebView, and WebKitGTK.
  - *Mitigation:* keep layout thresholds in `rem` with `LayoutTracker` (see
    [Adaptive Layout](design/adaptive-layout.md)) and verify on real devices.

## Security and data safety

- **Unauthenticated file headers (open until v2 format):** today's `SVE1`
  snapshot header version bytes and `keymeta.json` `w_pin` metadata are not
  authenticated in AEAD AAD (see [Security](09-security.md#11-what-the-app-does-today)).
  - *Mitigation:* authenticate header, version, KDF parameters, salt, and slot
    ID in AAD when moving to the v2 envelope (`SVEA`).
- **Mobile backup and temp-store hardening (open):** Android sets
  `allowBackup="false"` but does not yet include `dataExtractionRules` for
  Android 12+; iOS does not yet set `isExcludedFromBackup` on the data folder;
  `Cache::open` does not yet set `PRAGMA temp_store = MEMORY;`.
  - *Mitigation:* track in [Security](09-security.md#11-what-the-app-does-today)
    and close before store release.
- **Desktop without a passphrase:** entries on computers are stored unencrypted
  until a passphrase is set, and computers have no hardware device binding.
  - *Mitigation:* state this clearly on First Start and in Lock settings,
    display passphrase strength hints, and warn before unencrypted exports.
- **Biometrics and decoy complexity:** biometric enrollment changes must
  recover cleanly via passphrase without data loss (not yet verified on Android
  hardware when a new fingerprint is added). The planned decoy database (M2)
  must avoid metadata leaks between slots.
  - *Mitigation:* keep decoy in M2 until two-slot padding and equal-work unlock
    are tested end to end; test biometric re-enrollment on real Android and iOS
    devices.
- **Rooted or jailbroken devices:** out of scope. Hardware keystores raise the
  bar, but an app cannot defend against a compromised OS.
- **Export compatibility:** changing export fields can break re-import.
  - *Mitigation:* round-trip tests for JSON and Excel in
    `packages/core/src/export.rs`, rejecting unknown cells rather than dropping
    data silently.

## Medical and legal

- **Regulatory creep:** any claim of pregnancy prevention or diagnosis would
  trigger medical-device regulation (FDA Class II / EU MDR Class IIb).
  - *Mitigation:* label all outputs as estimates, keep non-contraception
    warnings visible, and complete legal review before any store release.
- **Clinical review of Learn articles:** the 31 offline articles have not yet
  been reviewed by a clinician or sexual-health educator.
  - *Mitigation:* complete clinical review before any store release.

---

← [12. Dependencies](11-dependencies.md) | → [14. Roadmap](13-roadmap.md) | ← [Index](README.md)
