# 4. UI / UX (Dioxus)

← [Specification Index](README.md)

## Framework and rendering

Süvea uses **Dioxus 0.7** (`dioxus` with `desktop` and `mobile` features) and
the **`dx` CLI (0.7.10)**. UI is written in RSX with signals and styled with
CSS (`packages/ui/assets/style.css`).

- **Desktop (Windows, macOS, Linux):** renders in the system WebView via
  `wry`/`tao` (WebView2 on Windows, WebKit on macOS, WebKitGTK on Linux).
- **Mobile (Android, iOS):** renders in the platform WebView with native shims
  via JNI/Kotlin on Android and `objc2`/`security-framework` on iOS. Tauri is
  not used.

## Layout and screens

One responsive DOM serves phones, tablets, and desktop windows. Breakpoints
(`compact`, `medium-narrow`, `medium`, `wide`) are driven in `rem` by
`LayoutTracker` (`packages/ui/src/ui/shell.rs`) and CSS container queries. See
[Adaptive Layout](design/adaptive-layout.md) for the exact tiers, keyboard
handling, and focus rules.

Main screens:

- **First Start** (`ui/first_start.rs`): four optional steps (welcome with
  health note / connect device, privacy and optional passphrase, on phones
  followed on the same step by fingerprint or face unlock via
  `ui/biometric_switch.rs`, which is shared with Lock settings, goal choice,
  last period start and usual lengths).
- **Today** (`ui/today.rs`): interactive cycle ring (drag to inspect cycle
  days), quick mood buttons, upcoming estimates (noting when dates follow a
  positive ovulation test), and goal-specific cards (contraception card for Not
  getting pregnant, pregnancy week counter and estimated due date for I am
  pregnant).
- **Calendar** (`ui/calendar.rs`): custom RSX + CSS month grid with swipe
  navigation, tap to log, forecast details (noting when dates follow a positive
  ovulation test), confidence explanation, and past periods. Future days cannot
  be logged.
- **Log Sheet** (`ui/log_sheet.rs`): bottom sheet on phones, modal on medium
  widths, docked side panel on wide screens. Covers bleeding, mood, symptoms,
  and notes, with undo support. Symptoms are tiles (`ui/symptoms.rs`): a tap
  logs the symptom and opens optional details and strength (mild, moderate,
  severe), and a second tap takes it back. Fatigue is shown as the Energy tile,
  Ovulation test is offered in Following my cycle as well as Getting pregnant,
  and the Nausea tile notes that morning sickness belongs there. Tiles that say
  nothing without a detail (Feelings, Discharge, Libido, Baby, Contraception,
  tests) count only once one is chosen. In a pregnancy a Bleeding tile replaces
  the bleeding bar. Entries that need attention soon (such as less movement or
  leaking fluid) bring up a note right there, with a call button for saved
  medical contacts (`ui/contacts.rs`).
- **Insights** (`ui/insights.rs`): past cycle bars, cycle and period length
  trends next to common adult ranges, day-by-day bleeding, top symptoms,
  symptoms that often begin soon, symptoms and feelings by cycle phase, mood
  curve, and a card at the end to create the doctor's report (`ui/report.rs`;
  see [Sharing](08-sharing.md#the-doctors-report)). In a pregnancy its own
  cards come first, then the cycles before.
- **Learn** (`ui/learn.rs`): topic search, illustrated Topic of the day, Info
  of the day, and 31 offline articles across six categories.
- **Settings** (`ui/settings/`): Your goal, Appearance, Text size, Language,
  Devices (pairing and sync), Reminders, Lock (shares `ui/biometric_switch.rs`
  with First Start), Your data (doctor's report, export, import, demo mode,
  delete all), Medical contacts (`ui/contacts.rs`), and Licenses.
- **Lock and Recovery** (`lock.rs`, `app.rs`): fullscreen lock overlay hiding
  all data, plus a non-destructive recovery screen if encrypted data or keys
  cannot be opened.

## Styles, icons, and illustrations

See [Style Guide](design/style-guide.md) for exact colours, typography, and
drawing rules.

- **Three built-in styles:** **Aurora** (default), **Bloom**, and **Midnight**
  (dark), with an option to switch to Midnight automatically when the device is
  in dark mode.
- **Adjustable text size:** scales on top of the device text size setting.
- **Icons and illustrations:** hand-written inline SVGs in
  `packages/ui/src/ui/icons.rs` and `packages/ui/assets/` (verified by tests in
  `packages/ui/src/ui/art.rs`). Tabler Icons are not used, and no emoji appear
  in the interface.

## Localisation (i18n)

All user-visible UI text is externalised into sorted JSON key-value files under
`packages/ui/i18n/<lang>.json` (`packages/ui/src/i18n.rs`). Fluent is not used.

- **Seven languages shipped:** English (`en`), German (`de`), Italian (`it`),
  Spanish (`es`), French (`fr`), Turkish (`tr`), and Russian (`ru`).
- **Locale state:** persisted in `svea_prefs.json`, with OS detection on first
  start and manual override in Settings.
- **Error translation:** Iroh transport and pairing errors are mapped to stable
  locale keys (`sync.error.*`, `sync.pair.error.*`). Raw transport strings go
  to logs only and are never shown to users.

## Learn guides

31 illustrated offline articles live as JSON files under
`packages/ui/content/learn/`, embedded at build time by `build.rs` with all
seven languages side by side. They cover six categories: Menstruation and
cycle, Fertility and ovulation, Reproductive health, Sexuality and wellbeing,
Body and mind, and Your data. Sensitive articles (such as abortion) can be
marked `quiet` so they are never pushed unasked as Topic or Info of the day.

### Voice and content rules

- **Body-positive and sex-positive:** all bodies, cycles, identities, and
  relationship styles are treated as normal, without shame or moralizing.
- **Inclusive and person-first:** gender-neutral language; never assumes
  gender, orientation, or family plans.
- **Plain and calm:** direct, everyday language, accurate without alarmism.
  Frames warning signs as when to seek care, never as a diagnosis.

### Disclaimer tiers

Each article declares a `disclaimer` tier (`DisclaimerTier` in
`packages/ui/src/ui/learn.rs`):

- **`general_info`:** no per-article medical footer needed.
- **`health_facts`:** closes with `learn.disclaimer.health` ("General
  information, not a diagnosis. Talk to a doctor or midwife if you have
  questions.").
- **`fertility_or_sexual_health`:** closes with `learn.disclaimer.fertility`
  ("General information, not a diagnosis. Calendar and rhythm methods are not
  reliable on their own for preventing pregnancy.").

### Evidence and review (open before store release)

Articles are written against mainstream public health guidance (WHO, CDC, ACOG,
NHS, and AMA / Planned Parenthood). **Not yet done:** review by a qualified
clinician (OB/GYN, midwife, or sexual health provider) and a sexual-health
educator is required before any public store release, followed by periodic
re-reviews.

---

← [3. Architecture](02-architecture.md) | → [5. Data Model](04-data-model.md) | ← [Index](README.md)
