# Süvea Specification

Süvea is a local-first, privacy-first period and cycle tracker written in Rust
with Dioxus 0.7. Start here and follow the links into each section.

## Project at a glance

| | |
|---|---|
| **App name** | **Süvea** (should also be found as "Suvea"; see [Overview](00-overview.md)) |
| **License** | [Süvea License](../LICENSE.md): public source code, noncommercial, changed versions must publish their code |
| **Version** | `0.9.2`. No store release and no download yet. |
| **Platform status** | Tested on Windows and Android. iPhone and iPad require iOS 16.2; the app has been built and used by automated tests in the iPhone and iPad simulator (entries, export, import, update, camera question), and has never run on a real iPhone. macOS and Linux are built and their tests run on GitHub; nobody has used the app there yet. Linux sends notifications over D-Bus. |
| **UI framework** | Dioxus 0.7 (RSX + CSS in the system WebView, single responsive DOM) |
| **Data and storage** | `core::sync::EntryDoc` (newest value per field, no history) as source of truth; `rusqlite` (`bundled`) read cache (in memory on phones and under lock) |
| **Sync** | Iroh 1.7 peer-to-peer QUIC, on by default between paired devices (QR or one-time code), public relays as encrypted fallback, no cloud server |
| **Encryption** | Phones always encrypt from first start (Android Keystore TEE, iOS Keychain, iOS data folder excluded from backups). Computers encrypt once a passphrase is set (at least 6 characters). Phone biometric unlock optional after passphrase (offered in First Start and Lock settings). Decoy DB planned for M2. |
| **Export and import** | JSON (`serde_json`) and Excel (`rust_xlsxwriter` / `calamine`), unencrypted with warning |
| **Features** | Four goals (Following my cycle, Not getting pregnant, Getting pregnant, I am pregnant), 3 styles (Aurora, Bloom, Midnight), 7 languages, 31 offline articles, text size, Insights, neutral phone reminders, demo mode, licenses page, doctor's report as a PDF, medical contacts, symptom tiles with details and strength, Energy tile, ovulation test forecast, and biometric unlock during First Start. |

## Specification

- [1. Overview](00-overview.md) (app name, intended use, goals, non-goals)
- [2. Requirements](01-requirements.md) (user stories and functional requirements with status)
- [3. Architecture](02-architecture.md) (workspace crates, platform shims, storage and sync)
- [4. UI / UX](03-ui-ux.md) (Dioxus 0.7, screens, styles, i18n, Learn guides)
- [5. Data Model](04-data-model.md) (`DayLog`, `Typical`, `Aim`, `Pause`, `Contact`, cache schema)
- [6. Predictions](05-predictions.md) (calendar math and ovulation test forecast built today; symptothermal and Bayesian planned)
- [7. Cycle Domain](06-cycle-domain.md) (four goals, calculations, notifications, warnings, pregnancy)
- [8. Export and Import](07-export.md) (JSON and Excel export and previewed import)
- [9. Sharing](08-sharing.md) (`Sharer` trait, per-platform file delivery, doctor's report PDF, medical contacts)
- [10. Security](09-security.md) (key hierarchy, encryption, sync pairing, biometrics, auto-lock, current status)
- [11. Database](10-database.md) (`EntryDoc`, `rusqlite` read cache, Iroh P2P sync)
- [12. Dependencies](11-dependencies.md) (workspace crates and platform bindings)
- [13. Risks](12-risks.md) (platform, security, medical, and legal risks)
- [14. Roadmap](13-roadmap.md) (built today, pre-release work, and milestones M2 to M6)

## Design and packaging

- [Style Guide](design/style-guide.md) (colours, typography, icons, and illustration rules)
- [Adaptive Layout](design/adaptive-layout.md) (responsive tiers for phones, tablets, and computers)
- [Windows Installer](windows-installer.md) (per-user NSIS setup built with `dx bundle`)
- [Releasing](releasing.md) (release workflow, files, signing secrets, and unsigned builds)

## How the pieces fit

```mermaid
flowchart TD
  UI[Dioxus 0.7 UI] --> Store[Store + Sync Runtime]
  Store --> Core[menstrual-core]
  Core --> Doc[(EntryDoc<br/>source of truth)]
  Core --> Cache[(rusqlite<br/>read cache)]
  Doc <-->|Iroh QUIC| Other[(EntryDoc<br/>on paired device)]
  Cache -.->|rebuilt from| Doc
  Store --> Shims[Platform shims: keystore, biometrics, share, reminders]
```

## Out of scope

See [Non-goals](00-overview.md#non-goals): no cloud accounts or logins, no
ads or analytics, no managed sync servers, and no medical diagnosis or
contraceptive claims.
