# 13. Risks and Mitigations

← [Specification Index](README.md)

## Platform and hardware coverage

- **Untested platforms:** Süvea has been tested on Windows and Android only.
  iPhone and iPad require iOS 16.2; the app has been built and used by
  automated tests in the iPhone and iPad simulator (entries, export, import,
  update, camera question), and has never run on a real iPhone. macOS and Linux
  are built and their tests run on GitHub, and nobody has used the app there
  yet. The doctor's report PDF and medical contacts have not been tried on
  phones yet.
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
- **Mobile backup and temp-store hardening (closed in 0.9.2):** Android sets
  `allowBackup="false"` and `dataExtractionRules` that exclude everything from
  cloud backup and device transfer (Android 12+); `Cache::open` sets
  `PRAGMA temp_store = MEMORY;`. A transfer to a new phone has not been tried on
  a real device yet.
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

## Dependencies

- **`chrono` unmaintained (`RUSTSEC-2026-0543`):** `chrono 0.4.46` is marked
  unmaintained with no fixed release available. No known vulnerability affects
  Süvea today.
  - *Mitigation:* keep for now; plan a separate migration to `jiff` or `time`.
- **Transitive `dioxus 0.7.10` advisories:** `cargo audit` flags three
  transitive warnings that cannot be resolved until `dioxus` ships a stable
  `0.8.0` release (matching `DX_VERSION` in `.github/workflows/`):
  `tao 0.34.8` (`RUSTSEC-2026-0717`, Linux/X11 null-pointer deref when no
  display can be opened), `glib 0.18.5` (`RUSTSEC-2024-0429`,
  `VariantStrIter`, not called directly), and build-dependency `rand 0.7.3`
  (`RUSTSEC-2026-0097`, compile-time only).
  - *Mitigation:* stay on `dioxus 0.7.10` until stable `0.8.0` and matching
    `dx` are available, then upgrade both together.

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
