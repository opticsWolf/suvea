![Süvea: private period and cycle tracker](docs/images/readme-banner.png)

Your cycle belongs to you, not to a cloud account or an ad network. Süvea is a private period and cycle tracker for phones and computers, written in Rust from a single codebase.

[What it does](#what-it-does) · [Privacy](#privacy) · [Where it runs](#where-it-runs) · [Build and test](#build-and-test) · [Contribute](#contributing)

## Screenshots

All screenshots below show Süvea with built-in demo data.

<table>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/today.webp" width="200" alt="Today screen with cycle ring on day 22, estimated luteal phase, mood buttons, and upcoming estimates"><br>
      <sub><b>Cycle ring</b><br>Day, phase estimate, and coming up</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/calendar.webp" width="200" alt="Monthly calendar showing logged period days, estimated fertile days, next period window, and forecast confidence"><br>
      <sub><b>Calendar &amp; forecast</b><br>Logged periods and confidence details</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/log.webp" width="200" alt="Daily entry sheet with bleeding levels, five moods, and symptom tiles showing Headache with Tension headache and Mild strength, plus Energy with Low energy"><br>
      <sub><b>Daily entry</b><br>Bleeding, mood, symptoms, and notes</sub>
    </td>
  </tr>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/lengths.webp" width="200" alt="Length over time chart next to the common adult range and day-by-day bleeding overview"><br>
      <sub><b>Lengths &amp; bleeding</b><br>Personal trends and daily flow</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/learn.webp" width="200" alt="Learn screen with topic search, illustrated Topic of the day, and Info of the day card"><br>
      <sub><b>Offline guides</b><br>31 searchable articles and daily info</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/midnight.webp" width="200" alt="Today screen in the dark Midnight appearance showing the cycle ring and upcoming cards"><br>
      <sub><b>Midnight dark style</b><br>One of three built-in appearances</sub>
    </td>
  </tr>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/prevent.webp" width="200" alt="Today screen for Not getting pregnant showing a daily pill reminder card with no fertile days on the ring"><br>
      <sub><b>Not getting pregnant</b><br>Contraception reminders and clarity</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/conceive.webp" width="200" alt="Today screen for Getting pregnant in Bloom style highlighting estimated fertile days and ovulation first"><br>
      <sub><b>Getting pregnant</b><br>Fertile days and fertility signs</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/devices.webp" width="200" alt="Devices screen with a pairing QR code, 12-character one-time code, and five-minute countdown"><br>
      <sub><b>Direct device sync</b><br>Pair devices by QR or one-time code</sub>
    </td>
  </tr>
</table>

<details>
<summary>More screenshots: pregnancy, reports, contacts, reminders, insights, articles, and app lock</summary>

<table>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/insights.webp" width="200" alt="Insights screen with recurring symptom patterns under Often around this time and past cycles as color-coded phase bars"><br>
      <sub><b>Cycle history</b><br>Past cycles compared side by side</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/patterns.webp" width="200" alt="Top five symptoms with a 29-day cycle strip and a table of symptoms by cycle phase"><br>
      <sub><b>Symptom patterns</b><br>When frequent symptoms show up</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/article.webp" width="200" alt="Illustrated article titled Your cycle in four phases with a section list"><br>
      <sub><b>Illustrated articles</b><br>Plain, calm explanations offline</sub>
    </td>
  </tr>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/prevent-reminders.webp" width="200" alt="Reminders screen with contraception and period switches and a neutral lock-screen notification preview"><br>
      <sub><b>Neutral reminders</b><br>Notifications never name the topic</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/conceive-log.webp" width="200" alt="Daily entry showing mood, tiles for sex, positive ovulation test, pregnancy test, symptoms, and clear, stretchy discharge, plus temperature and notes"><br>
      <sub><b>Fertility signs</b><br>Tests, discharge, and temperature</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/conceive-reminders.webp" width="200" alt="Goal settings with Getting pregnant selected, fertile-day reminder switch, and folic acid card"><br>
      <sub><b>Goal settings</b><br>Switch goals anytime, entries stay</sub>
    </td>
  </tr>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/pregnant.webp" width="200" alt="Your pregnancy screen showing Week 14 plus 2, mood buttons, and estimated due date"><br>
      <sub><b>Your pregnancy</b><br>Week counter and estimated due date</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/pregnant-calendar.webp" width="200" alt="Calendar during pregnancy showing logged days and past periods with cycle forecasts paused"><br>
      <sub><b>Pregnancy calendar</b><br>Past periods, forecasts paused</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/lock.webp" width="200" alt="App lock screen asking for the passphrase to unlock Süvea"><br>
      <sub><b>App lock</b><br>Passphrase plus phone biometrics</sub>
    </td>
  </tr>
  <tr>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/report.webp" width="200" alt="Doctor's report sheet with 6 months selected, switches on for Bleeding and Symptoms and strength and off for Mood and feelings and Sex, a report language selector, and an optional name field"><br>
      <sub><b>Doctor's report</b><br>Choose time span, topics, and language</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/report-preview.webp" width="200" alt="Preview of a one-page Cycle report PDF with overview figures, a six-cycle bleeding grid, and a symptoms table, above Save and Email to Park Street Practice buttons"><br>
      <sub><b>PDF preview</b><br>Check before saving, sharing, or emailing</sub>
    </td>
    <td align="center" valign="top">
      <img src="site/img/screenshots/en/contacts.webp" width="200" alt="Medical contacts screen with a privacy note, three saved contacts for a clinic, midwife, and practice, and an Add contact button"><br>
      <sub><b>Medical contacts</b><br>Practice, midwife, or clinic at hand</sub>
    </td>
  </tr>
</table>

</details>

## What it does

### Four goals, one app

Switch between **Following my cycle**, **Not getting pregnant**, **Getting pregnant**, and **I am pregnant** at any time without losing your entries. Each goal adapts the cycle ring, daily entry fields, calendar, reminders, and Insights to fit what matters now. Not getting pregnant adds contraception reminders, Getting pregnant highlights fertile days and fertility signs, and I am pregnant counts completed weeks while cycle forecasts pause.

### Forecasts and insights

Every forecast is clearly marked as an estimate and explains its confidence level. Whenever your past cycle lengths differ, Süvea shows a date range instead of a single day. Logging a positive ovulation test adjusts the current cycle's estimates while following your cycle or getting pregnant, though they stay estimates rather than proof of ovulation; tests are excluded when your goal is not getting pregnant. Late periods stay late rather than quietly moving forward, and forecasts pause after a longer break. Insights show recurring symptom patterns under Often around this time, your past cycles, length trends next to common adult ranges, daily bleeding patterns, frequent symptoms, and mood across your cycle.

### Reports and medical contacts

Create a clear PDF **Doctor's report** from 3, 6, or 12 months of entries, or from your current pregnancy, in any of Süvea's seven languages. Personal topics such as mood, sex, and notes stay off until you turn them on, and an optional name is never saved. You can protect the PDF with a password before you save, share, or email it yourself; the report leaves out forecasts and is not a diagnosis. You can also save a practice, midwife, or clinic as a medical contact, protected like your entries. Where a note advises getting in touch soon, Süvea shows a button to call a saved contact with a phone number, and never sends anything or places a call on its own.

### Offline guides and quiet reminders

31 illustrated guides cover periods, fertility, contraception, pregnancy, abortion, wellbeing, and privacy, all built in and searchable offline. Optional reminders let you know before a period, before fertile days, or when contraception is due. On phones, notifications say only "You have a reminder." and never reveal the topic.

### Built to feel comfortable

Süvea uses calm, gender-neutral language with no assumptions about gender, relationships, or family plans. Choose from three appearances (**Aurora**, **Bloom**, and **Midnight**), seven languages (**English, German, Italian, Spanish, French, Turkish, and Russian**), and adjustable text size. A built-in demo mode lets you explore the app with sample data while your own entries stay untouched.

## Privacy

Süvea has no account, no cloud storage, no ads, and no analytics: your entries stay on your own devices. On phones, entries are always encrypted automatically from the first start. On computers, entries are stored unencrypted until you set an optional passphrase, which also locks the app on any device and cannot be reset if forgotten. Optional sync runs encrypted and directly between devices you pair by QR code or one-time code, falling back to a relay that cannot read your data. Medical contacts are stored, protected, synced, and exported just like entries. JSON and Excel exports, as well as PDF reports without a password, are not encrypted, and the app warns before saving them.

<details>
<summary>Technical security details</summary>

- **Phone encryption without a passphrase:** Entries are encrypted with AES-256-GCM under a random 256-bit key protected by the phone's secure key storage: Android Keystore TEE, or iOS Keychain `AfterFirstUnlockThisDeviceOnly`, which does not transfer to another phone via backup. On Android, cloud backup is disabled (`allowBackup="false"`) and `FLAG_SECURE` blocks screenshots and app-switcher previews. The SQLite read cache stays in memory only.
- **Passphrase lock and biometrics:** A passphrase of at least 6 characters derives its wrapping key with Argon2id, encrypts entries on computers too, keeps the read cache in memory only, and slows down wrong guesses up to 15 minutes. Phones lock automatically when sent to the background; computers lock after 5 minutes without input, and on Windows also when the system locks or sleeps. On a phone, you can turn on strong biometric unlock (fingerprint on Android API 28+, Face ID or Touch ID on iOS) right during setup after setting a passphrase, or later in Settings; computers use the passphrase only.
- **Peer-to-peer sync:** Sync runs over Iroh (QUIC) between explicitly paired devices using a separate key per pair. Pairing uses a single-use QR code or 12-character code, valid for 5 minutes and cancelled after 5 wrong proofs. Without a paired device and without the pairing screen open, Süvea opens no network connection. Note that entries can also pass through a paired device to other devices that device is paired with.
- **PDF doctor's reports:** Reports can optionally be protected with a password of at least 8 characters using AES-256 encryption; without a password, the PDF is not encrypted. Passwords and optional names are never saved. Ordinary email is not encrypted, and Süvea never sends reports or places calls on its own.
- **Full specification:** See [docs/09-security.md](docs/09-security.md) for the security model and what is currently implemented versus planned.

</details>

## Where it runs

Süvea is built from one Rust codebase for phones and computers, using [Dioxus](https://dioxus.com) rendered in the system WebView.

- **Windows and Android:** Built and used on real devices.
- **iPhone and iPad:** Requires iOS 16.2 or later. Built and exercised by automated tests in the simulator, covering entries, export, import, and updates, but **never tried on a real iPhone**.
- **macOS and Linux:** Built and tested automatically on GitHub, though nobody has used the app interactively there yet.
- **App stores:** There is no download in any app store yet.

## Build and test

You need a current stable Rust toolchain.

```bash
# Pure-Rust core (model, forecasts, export, encryption; fast, no GUI deps)
cargo test -p menstrual-core
cargo build -p menstrual-core

# Peer-to-peer sync (in-process two-endpoint tests, no external network needed)
cargo test -p menstrual-sync

# Full Dioxus app on desktop
cargo test -p menstrual-ui
cargo build -p menstrual-ui
cargo run -p menstrual-ui
```

Building for phones uses `dx`, the Dioxus CLI (0.7.10), run from `packages/ui`:

```bash
# Android (requires the Android SDK and NDK)
dx build --platform android --target aarch64-linux-android

# iOS simulator (requires a Mac with Xcode)
dx build --platform ios --target aarch64-apple-ios-sim
```

### Project layout

```text
suvea/
├── Cargo.toml                  # Rust workspace
├── docs/                       # Specification, security model, and design docs
├── packages/
│   ├── core/                   # menstrual-core: data model, CRDT entries doc, SQLite read cache, forecasts, export, encryption
│   ├── sync/                   # menstrual-sync: Iroh QUIC peer-to-peer snapshot sync and pairing
│   └── ui/                     # menstrual-ui (binary: suvea): Dioxus UI, themes, 7 languages, 31 Learn guides, platform shims
├── site/                       # Static website (English and German)
├── LICENSE.md                  # Süvea License
├── THIRD-PARTY-LICENSES.md     # Licenses of included libraries and fonts
└── CONTRIBUTING.md             # How to take part
```

Architecture, security, database, and domain specifications live in [docs/](docs/), including [docs/09-security.md](docs/09-security.md) and [docs/10-database.md](docs/10-database.md).

## Contributing

Everyone is welcome to take part, whether with translations, medical knowledge, design, testing, bug reports, or code. See [CONTRIBUTING.md](CONTRIBUTING.md) for how to get started and the principles Süvea follows.

## License

Süvea's source code is public. Anyone may use, study, change, and share it free of charge, nobody may sell it or use it commercially, and anyone who passes on a changed version must publish its source code under the same terms. See [LICENSE.md](LICENSE.md) for the full Süvea License.

Included libraries and fonts keep their own licenses; see [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md).

## Health and contraception note

Süvea provides general information and cycle estimates based on your logged entries. It is not medical advice, not a diagnosis, and not a reliable method of contraception. Talk to a doctor or midwife if you have medical questions.
