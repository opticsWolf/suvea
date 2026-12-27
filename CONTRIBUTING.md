# Contributing to Süvea

Everyone is welcome to take part: with code, translations, medical knowledge,
design, testing or a good bug report.

## What Süvea stands for

- **Private.** Entries stay on the user's devices. No accounts, no tracking, no
  advertising, no data sent to us or anyone else.
- **Free.** Nobody makes money with it, including the people who build it.
- **Careful.** Health texts are factual, kind and never judge.

Changes that go against these points will not be accepted.

## Before you start

Small fixes can go straight into a pull request. For anything larger, please
open an issue first, so that nobody works in vain.

Never put real health data into an issue, a test or a screenshot. The app has
demo entries for that. Please report security problems privately to the
maintainers and not in a public issue.

## Build and test

You need a current stable Rust.

```bash
cargo run -p menstrual-ui          # start the app
cargo test -p menstrual-core       # predictions, export, encryption
cargo test -p menstrual-sync       # connecting devices
cargo test -p menstrual-ui         # app
```

The tests must pass and the build must not add warnings. `docs/` describes how
the app is meant to work; please update it when you change that.

## Texts and translations

The app texts are in `packages/ui/i18n/`, one file per language. All files hold
the same keys, sorted by name. English and German are written first, the other
languages follow. Changes to health information need a reliable source in the
pull request.

## License of your contribution

- You keep the rights to your work.
- You provide it under the [Süvea License](LICENSE.md), the same terms under
  which everyone receives the app. Nobody can sell it, including the
  maintainers, and it may be offered free of charge in app stores.
- Only submit work that you may pass on. Name the source and license of anything
  you did not make yourself. Code under the GPL or AGPL cannot be included.

Confirm this by signing off each commit with `git commit -s`. This adds a
`Signed-off-by` line with your name and stands for the
[Developer Certificate of Origin](https://developercertificate.org/), with the
Süvea License as the license it speaks of. A pseudonym is fine.
