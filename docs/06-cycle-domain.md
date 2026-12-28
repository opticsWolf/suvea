# 7. Cycle Domain: Features, Calculation, Notifications, and Warnings

← [Specification Index](README.md)

## 7.1 Features and goals

Süvea adapts to four user goals, switchable at any time without losing entries:

1. **Following my cycle:** period logging (spotting, light, moderate, heavy,
   very heavy), clots, 5 moods, symptom tiles with optional details and
   strength (including the Energy tile), ovulation tests (moving the forecast
   of that cycle; see [Predictions](05-predictions.md)), notes, forecasts with
   confidence, and Insights.
2. **Not getting pregnant:** adds contraception tracking (14 methods), daily
   pill or renewal reminders, missed-pill/overdue guidance, and hides fertile
   days when hormonal contraception, a copper IUD, or sterilization is selected.
3. **Getting pregnant:** puts fertile days first, adds daily fields for sex,
   insemination, ovulation tests, pregnancy tests, cervical mucus, and
   temperature, shows when a pregnancy test is most reliable, and shows folic
   acid information.
4. **I am pregnant:** counts completed pregnancy weeks plus days from the last
   period or a clinician/midwife due date, pauses cycle forecasts and
   reminders, and never asks how or why a pregnancy ended.

Inclusive, gender-neutral language is used throughout in all seven languages.
Optional fertility signs are logged today; using them inside a symptothermal
rules engine is planned for M2 to M4 (see [Predictions](05-predictions.md)).

## 7.2 How to calculate

- **Cycle length:** day 1 of one period to day 1 of the next. Day 1 is the
  first day of bleeding belonging to a cycle (not during a pregnancy pause).
- **Luteal phase anchor:** the luteal phase (ovulation to next period) is
  comparatively stable at around 14 days, while the follicular phase varies.
  - Ovulation estimate: `next_period - 14 days`.
  - Fertile window: ovulation day minus 5 days through ovulation day (sperm
    survives up to 5 days; egg 12 to 24 hours).
  - Next period: `last_period_start + cycle_length`.

**Regular cycles (built):** when shortest and longest recent cycles differ by
at most 7 days, use the mean cycle length.

**Irregular cycles (built):** when cycles vary by more than 7 days, use the
Knaus-Ogino range on the shortest and longest cycles:

- Fertile window start: `shortest_cycle - 18` (cycle day)
- Fertile window end: `longest_cycle - 11` (cycle day)
- Next period: shown as a range (`last_start + shortest` to
  `last_start + longest`), not a single day.
- Example: shortest 26 and longest 34 gives fertile cycle days 8 to 23,
  compared with days 10 to 17 for a regular 28-day cycle.

**Combination rule (planned, symptothermal M2):** when biological signals are
evaluated by the future rules engine, the fertile window stays open until both
thermal and mucus rules resolve (`fertile_close = max(thermal_close,
mucus_close)`). See [Predictions](05-predictions.md#62-target-engine-symptothermal-and-bayesian-planned-for-m2-to-m4).

**Cold start (built):** with fewer than 3 logged period starts, Süvea uses the
cycle and period length the user entered, or defaults to 28 and 5 days, and
labels forecasts `Low` confidence.

## 7.3 Notifications

- **Period reminder (built):** configurable days ahead before the predicted
  start (for irregular cycles, based on the earliest edge of the range).
- **Fertile days reminder (built):** configurable days ahead before the
  estimated fertile window opens.
- **Contraception reminders (built):** daily reminder at a chosen time for pill
  or mini-pill, or 4 weeks before and on the due date for renewed methods
  (patch, ring, injection, implant, IUD).
- **Pregnancy pause (built):** all cycle reminders pause while a pregnancy is
  marked.
- **Privacy (built):** on phones, reminders are scheduled via OS alarms
  (Android) or `UNUserNotificationCenter` (iOS) and always use neutral text
  ("You have a reminder.") with no detail switch. On computers (Windows, macOS,
  and Linux over D-Bus), reminders pause while Süvea is locked or closed, and
  cycle details on lock screens are off by default.
- Reminders recompute automatically whenever entries, goals, or settings
  change.

## 7.4 Fertile-day warnings and goal framing

- Period days and estimated fertile days are visually distinct in the calendar
  and Insights; estimates are pale, hatched, or dashed and always labeled as
  estimates.
- **Not getting pregnant:** when fertile days are shown (non-hormonal,
  non-continuous methods), Süvea shows a standing warning: "Estimate only.
  Pregnancy is possible on other days too, and this does not replace reliable
  contraception." Hormonal contraception, copper IUD, and sterilization hide
  fertile days.
- **Getting pregnant:** highlights estimated fertile days and ovulation first
  and adds pregnancy-test timing guidance.
- Süvea never labels days as "safe" for contraception.

## 7.5 Accuracy and legal caveats

- Calendar-only estimates cannot detect shifts from stress, illness, travel,
  sleep, PCOS, perimenopause, or medications.
- Süvea is not a medical device, not diagnostic, and not a reliable method of
  contraception. See [Overview](00-overview.md) for the intended-use statement.

## 7.6 Biological and scientific foundation

The cycle has two halves with different variability:

- **Follicular phase** (day 1 to ovulation): variable. Most month-to-month
  cycle-length variation happens here.
- **Luteal phase** (ovulation to next period): comparatively steady, typically
  12 to 16 days (commonly around 14).

**Ovulation timing:** ovulation happens roughly 14 days before the next period
starts, not 14 days after the last one. On a 28-day cycle that is around day
14; on a 35-day cycle around day 21. Common adult cycle lengths are 21 to 35
days, and common bleeding durations are 2 to 7 days (NHS).

**Fertile window (about 6 days):** sperm can survive up to 5 days and an egg
lives 12 to 24 hours, giving a window of the 5 days before ovulation plus
ovulation day. Fertility is highest in the 2 to 3 days before ovulation and
drops sharply one day after. Biological signs add information that calendar
math lacks:

- **Cervical mucus:** becomes clear and stretchy (egg-white) around 3 to 4 days
  before ovulation.
- **Basal body temperature (BBT):** rises slightly after ovulation and stays
  elevated for 3 or more days; confirms ovulation after the fact rather than
  predicting it in advance.
- **LH surge:** urine test, typically 1 to 2 days before ovulation.

Because calendar-only predictions have substantial error, especially with
irregular cycles, Süvea treats all calendar outputs as estimates and never
presents them as reliable contraception.

## 7.7 Prediction confidence

- **Low:** fewer than 3 logged period starts (uses stated length or 28-day
  default).
- **Medium:** irregular cycles (spread over 7 days), or 3 to 5 regular cycles.
- **High:** at least 6 regular cycles (spread at most 7 days).
- Every new logged period recalculates predictions and confidence.

## 7.8 Clinical edge-case adaptations

| Scenario | Status | Süvea behavior |
|---|---|---|
| **Hormonal contraception** | Built | Selected under Not getting pregnant; hides fertile days with a clear explanation that bleeding says little about ovulation. |
| **Irregular cycles / PCOS** | Built (calendar); Planned (biomarker mode) | Today: uses Knaus-Ogino ranges, shows Low/Medium confidence, and pauses forecasts after one full late cycle. Planned (M2+): biomarker-driven "awaiting ovulation" state. |
| **Anovulatory cycles** | Planned (M2 to M4) | Detect missing thermal shift / LH / mucus close by cycle day 40, flag `is_anovulatory`, and exclude from luteal-prior updates. |
| **Short luteal phase** | Planned (M2 to M4) | If luteal phase is under 10 days for 3 consecutive cycles, show an informational banner suggesting a clinician discussion, never diagnostic language. |
| **Postpartum / lactation** | Partly built | Pregnancy pause keeps forecasts off until the user says their period is back. Dedicated postpartum/lactation mode is planned. |
| **Perimenopausal variability** | Planned (M4) | Growing variance widens intervals and shifts emphasis from forecasts to observation logging. |

## 7.9 Pregnancy (built)

Implemented in `packages/core/src/pregnancy.rs`:

- **Estimated due date:** first day of the last period plus 280 days. A due
  date from a doctor or midwife replaces it, and weeks are counted back from
  that date.
- **Week counter:** completed weeks plus days, up to 42 weeks and 6 days (day
  300). Past that limit, Süvea stops counting and asks the user to check the
  date or update settings.
- **Pause:** from early pregnancy until the user taps "My period is back", no
  bleeding counts as a period, cycle forecasts and reminders pause, and
  symptoms and moods from that period stay out of cycle patterns. Insights
  show them on cards of their own (`patterns::pregnancy_insights`).
- **Afterwards:** forecasts restart from the first returned period. Earlier
  cycles stay in Insights, and no cycle is ever measured across a pregnancy.
- **Movements:** offered from week 16, "less movement" from week 24. They are
  never counted or compared in Insights.
- **Bleeding guidance:** bleeding logged during a pregnancy, or heavy bleeding
  after one, brings up guidance on when to seek medical care, with a call
  button for saved medical contacts (see
  [Sharing](08-sharing.md#medical-contacts)). Süvea never calls on its own.
- Reversing the pregnancy choice on the same day leaves no pause trace.

---

← [6. Predictions](05-predictions.md) | → [8. Export](07-export.md) | ← [Index](README.md)
