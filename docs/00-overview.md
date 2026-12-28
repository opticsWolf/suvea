# 1. Overview

← [Specification Index](README.md)

> **App name: Süvea.** Süvea is a coined name, written with an ü. The app should
> also be easy to find for people who type "Suvea", for example through search
> terms in app stores and on the website. Where an ü is not practical, such as in
> file names or web addresses, the spelling "suvea" may be used.

### Intended use and regulatory framing

> Süvea is a general wellness and cycle-tracking application. It records,
> organizes, and visualizes self-observed period, symptom, mood, and optional
> fertility-sign entries across four user goals (Following my cycle, Not
> getting pregnant, Getting pregnant, and I am pregnant). It provides
> calendar-based cycle estimates with visible uncertainty, contraception
> reminders, pregnancy week counting and estimated due dates, and offline
> general-information guides. Süvea is **not** a medical device and **not** a
> contraceptive method. It does not prevent pregnancy, does not diagnose,
> treat, or monitor any medical condition, and does not replace care from a
> doctor or midwife. All forecasts, pregnancy calculations, reminders, and
> guides are informational only and are not medical advice.

Consequences:

- **No efficacy claims** in UI, docs, or store listings. If literature is cited
  (for example, the Sensiplan cohort study by Frank-Herrmann et al. 2007 in
  *Human Reproduction*: 0.4 unintended pregnancies per 100 women over 13 cycles
  with perfect use and 1.8 typical use under trained symptothermal
  instruction), it must be stated precisely or omitted. The widely quoted
  "99.4%" figure refers to perfect use of a trained symptothermal method and
  does not apply to calendar-based estimates.
- Every numeric forecast is labeled an **estimate** with visible confidence and
  ranges.
- A health note is shown on the first screen of the first start, and disclaimers
  on forecast, goal, and Learn screens. The final app-store category wording
  (health and wellness) remains planned before store release.
- Regulatory precedent if contraceptive claims were ever pursued: Natural
  Cycles (FDA De Novo Class II in August 2018; EU MDR Class IIb). That would be
  a separate regulatory program and is out of scope here.

## Problem and Goals

Track menstrual cycle data (periods, symptoms, mood, notes, and optional
fertility signs), show honest forecasts and personal insights, and let users
export, import, or sync their own entries without any cloud account.

- **Single Rust codebase:** built with Dioxus 0.7 (Rust edition 2024). Tested
  on Windows and Android. iPhone and iPad require iOS 16.2; the app has been
  built and used by automated tests in the iPhone and iPad simulator (entries,
  export, import, update, camera question), and has never run on a real iPhone.
  macOS and Linux are built and their tests run on GitHub; nobody has used the
  app there yet. No store release and no download yet.
- **Local-first:** all entries stay on the user's own devices. No accounts, no
  cloud storage, no ads, and no analytics.
- **Peer-to-peer sync (built):** encrypted direct sync over Iroh between
  devices paired by QR code or one-time code, with public relays only as an
  encrypted fallback. Sync is on by default once paired; without paired devices
  and without the pairing screen open, Süvea opens no network connection.
- **Encryption at rest (built):** phones always encrypt entries from the first
  start (Android Keystore TEE or iOS Keychain, with the iOS data folder kept out
  of backups). Computers encrypt entries once a passphrase is set (at least 6
  characters). Optional phone biometric unlock works after a passphrase is set
  and is also offered right after setting the passphrase in First Start. A decoy
  database is planned for M2 and is not built yet (see [Security](09-security.md)).
- **Four goals (built):** Following my cycle, Not getting pregnant, Getting
  pregnant, and I am pregnant. During a pregnancy, cycle forecasts pause; the
  app never asks how or why a pregnancy ended.
- **Portable ownership (built):** export and import everything as JSON and
  Excel (`.xlsx`). Exports are not encrypted, and the app warns before saving.
- **Doctor's report and medical contacts (built):** create an A4 PDF report for
  a doctor, midwife, or clinic in its own language with an optional AES-256
  password, and save medical contacts encrypted and synced with entries. Süvea
  never sends a report or places a call on its own (see
  [Sharing](08-sharing.md)).
- **Offline guides and inclusive design (built):** 31 illustrated offline
  articles, 3 styles (Aurora, Bloom, Midnight), 7 languages, adjustable text
  size, quiet reminders, demo mode, and a licenses page.
- **License:** the [Süvea License](../LICENSE.md). The source code is public,
  nobody may sell it or use it commercially, and changed versions that are
  shared must publish their source code under the same terms.

### Non-goals

- Cloud accounts, logins, ads, or analytics.
- Managed or third-party cloud sync databases.
- Medical diagnosis or contraceptive efficacy claims.
- Cloud migration services (moving without pairing uses manual export/import).
- **Planned for later milestones (not built yet):** symptothermal rules engine,
  Bayesian ovulation predictor, wearable import (HealthKit / Health Connect),
  LH strip camera reader, encrypted export (`SVEX`), and decoy database.

---

→ [2. Requirements](01-requirements.md) | ← [Index](README.md)
