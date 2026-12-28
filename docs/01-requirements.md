# 2. Requirements

← [Specification Index](README.md)

Each requirement below is marked with its current status: **Built**,
**Untested** (built or type-checked, not used on target hardware), or
**Planned**.

## User Stories

1. As a user I can open a calendar or cycle ring and log a day (bleeding,
   symptoms, mood, notes, and goal-specific signs) for today or past days.
2. As a user I can switch between four goals (Following my cycle, Not getting
   pregnant, Getting pregnant, I am pregnant) without losing my entries.
3. As a user I want honest estimates for upcoming periods and fertile days with
   visible confidence and ranges.
4. As a user I can export and import my data as `.json` and `.xlsx`.
5. As a user I can sync my entries directly between my own devices without a
   cloud account.
6. As a user I can lock the app with a passphrase (and biometrics on phones)
   and have it lock automatically when I leave it.
7. As a user I can read offline guides about cycles, fertility, contraception,
   pregnancy, wellbeing, and privacy.

## Functional Requirements

| ID | Requirement | Status |
|----|-------------|--------|
| FR-1 | Month calendar with tap and swipe gestures, plus Today cycle ring. Future days cannot be logged. | Built |
| FR-2 | Per-day logging: bleeding intensity (spotting to very heavy), clots, 5 moods, symptom tiles with optional details and strength (including the Energy tile and nausea morning sickness note; selection depends on the goal), ovulation tests for Following my cycle and Getting pregnant, notes, and temperature while trying to get pregnant. | Built |
| FR-3 | Four user goals: Following my cycle, Not getting pregnant, Getting pregnant, I am pregnant (pauses forecasts; never asks why a pregnancy ended). | Built |
| FR-4 | Calendar-based forecasts for next period, fertile window, and ovulation with confidence levels, irregular-cycle Knaus-Ogino ranges, late-period reporting, stale pause, and ovulation test adjustment for its own cycle (not in Not getting pregnant) (see [Predictions](05-predictions.md) and [Cycle Domain](06-cycle-domain.md)). | Built |
| FR-5 | Insights: past cycles, length trends next to common adult ranges, day-by-day bleeding, frequent symptoms, symptoms that often begin in the next days, symptoms and feelings by phase, and mood curve. Getting pregnant adds the time from a positive ovulation test to the next period; a pregnancy has cards of its own (last 4 weeks, trimesters, feelings, mood by week). | Built |
| FR-6 | Export full history (including medical contacts) as JSON (`.json`) and Excel (`.xlsx`) with `Days` and `Settings` sheets, warning that exports are not encrypted. | Built |
| FR-7 | Import and loss-averse merge of JSON and Excel exports with preview before applying. | Built |
| FR-8 | Unified share/export entry point: Downloads + OS open on desktop, `MediaStore.Downloads` on Android 10+, `UIActivityViewController` on iOS. | Built (Windows/Android tested; iOS simulator tested, never on real iPhone; macOS/Linux built and tests run on GitHub only) |
| FR-9 | Local persistence in `EntryDoc` with `rusqlite` read cache (in memory on phones and whenever locked). | Built |
| FR-10 | Peer-to-peer sync over Iroh, on by default between paired devices, pairing by QR code or 12-character one-time code, per-pair authentication, no network without pairs or open pairing screen. | Built (Windows/Android tested; iOS never on real iPhone; macOS/Linux built and tests run on GitHub only) |
| FR-11 | Encryption at rest: phones always encrypt from first start (Android Keystore TEE, iOS Keychain, iOS data folder excluded from backups); computers encrypt once a passphrase (at least 6 characters) is set. | Built (Windows/Android tested; iOS simulator checked for backup exclusion and update, never on real iPhone; macOS/Linux built and tests run on GitHub only) |
| FR-12 | Phone biometric unlock (Android strong `BiometricPrompt`, iOS Face ID / Touch ID) optional after a passphrase is set, offered in both First Start and Lock settings (`ui/biometric_switch.rs`); re-enrollment recovers via passphrase. Passphrase only on computers. | Built (Android tested; iOS never on real iPhone) |
| FR-13 | Auto-lock on background (phones), 5 minutes idle (computers), and OS lock/sleep (Windows). Lock screen hides all entries. | Built (Windows/Android tested; iOS never on real iPhone); Planned (macOS/Linux OS lock) |
| FR-14 | Optional reminders for period, fertile days, and contraception. Phone notifications always use neutral text ("You have a reminder."). Linux uses D-Bus notifications. | Built (Windows/Android tested; iOS never on real iPhone; macOS/Linux built and tests run on GitHub only) |
| FR-15 | 31 illustrated offline guides in 7 languages, 3 styles (Aurora, Bloom, Midnight), adjustable text size, demo mode, and licenses page. | Built |
| FR-16 | Zero telemetry, zero analytics, no user content in logs, Android `allowBackup="false"`, `dataExtractionRules`, and `FLAG_SECURE`, iOS `isExcludedFromBackup`, cleanup of temporary export/import copies. | Built |
| FR-17 | Symptothermal rules engine (peak-day, 3-over-6, combination rule) and Bayesian predictor using logged fertility signs. | Planned (M2 to M4) |
| FR-18 | Decoy database (separate passphrase opens a second slot with plausible data). | Planned (M2) |
| FR-19 | Encrypted export and import (`SVEX` format) and mobile device binding for `W_pin`. | Planned |
| FR-20 | Wearable import (HealthKit / Health Connect) and offline LH strip camera reader. | Planned (M4 to M5) |
| FR-21 | Doctor's report as an A4 PDF (`core::report`, `ui/src/report.rs`, `report_pdf.rs`, `send.rs`, `ui/report.rs`): chosen sections, own language, optional AES-256 password (at least 8 characters), preview, save, share, and email. Never sends on its own. See [Sharing](08-sharing.md#the-doctors-report). | Built (not tried on phones yet) |
| FR-22 | Medical contacts (`core::contact`, `ui/contacts.rs`) synced and encrypted like entries, plus a call button on urgent notes. Never calls on its own. See [Sharing](08-sharing.md#medical-contacts). | Built (not tried on phones yet) |

---

← [1. Overview](00-overview.md) | → [3. Architecture](02-architecture.md) | ← [Index](README.md)
