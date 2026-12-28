# 6. Predictions

← [Specification Index](README.md)

Detailed domain rules (biology, irregular cycles, notifications, pregnancy, and
disclaimers) live in [7. Cycle Domain](06-cycle-domain.md). This page covers
the forecasting engine implemented today and the planned symptothermal engine.

Date arithmetic uses `chrono` (`NaiveDate`, `NaiveDateTime`, `Duration`).

## 6.1 Current engine (calendar math, built)

Implemented and unit-tested in `packages/core/src/predictions.rs`
(`predict_forecast`). It is deliberately simple and transparent, and makes no
medical or contraceptive claims:

- **No logged period:** returns no forecast (never invents dates).
- **Period starts and cycle lengths:** cycle length is day 1 of one period to
  day 1 of the next. A single logged bleeding day marks a start and does not
  count as a one-day period length. A period with bleeding today or yesterday
  does not count as finished.
- **Missed cycles:** a gap close to a multiple of the usual cycle counts as a
  missed entry and is excluded from the average rather than counted as one very
  long cycle.
- **Cold start (fewer than 3 period starts):** uses the cycle and period length
  the user entered (`ForecastMethod::StatedCycle`), or defaults to 28 and 5
  days (`ForecastMethod::ColdStart28Day`, matching NHS adult averages). Always
  labeled `Confidence::Low`.
- **Regular vs irregular cycles:** cycles are regular when the shortest and
  longest differ by at most 7 days (`REGULAR_CYCLE_MAX_SPREAD_DAYS`). Regular
  cycles use the mean (`ForecastMethod::RegularMean`). Wider swings use the
  Knaus-Ogino range (`ForecastMethod::KnausOgino`) and show a date range
  instead of a single day.
- **Confidence levels:**
  - `Low`: fewer than 3 period starts.
  - `Medium`: irregular cycles, or fewer than 6 regular cycles.
  - `High`: at least 6 regular cycles (`HIGH_CONFIDENCE_MIN_CYCLES`).
- **Ovulation and fertile window:** ovulation is estimated at 14 days before
  the expected next period; fertile window is 5 days before ovulation through
  ovulation day (or `shortest - 18` to `longest - 11` for irregular cycles).
- **Positive ovulation test:** replaces the calendar in the cycle it was taken
  in, and in finished cycles on Insights. It counts from cycle day 7.
  - Ovulation is expected the day after the first positive test of a surge. The
    FDA names 1 to 1.5 days, and Leiva et al. (2017) found the best prediction
    within 24 hours.
  - The fertile days run from 4 days before the test to 2 days after it: the 6
    days ending on ovulation, which can come at any time within 2 days (ASRM
    2021).
  - The next period is expected 15 days after the test, plus or minus 2. The time
    after ovulation is 12.4 days with a standard deviation of 2.4 (Bull et al.
    2019, 612,613 cycles), or 14 to 15 days counted from the surge (Guermandi et
    al. 2001). After 3 tested cycles the user's own average is used.
  - Positive tests up to 3 days apart are one surge. After a longer break a new
    one begins, because the first may not have led to ovulation.
  - A positive ovulation test can also react to a pregnancy. So one taken after
    the period was due, or at least 10 days after an earlier one, does not put
    off the day from which a pregnancy test is suggested. After a positive
    pregnancy test, ovulation tests are left out.
  - About 7% of cycles have a false positive test (ASRM 2021), so the dates stay
    estimates and the confidence level does not rise.
  - In Not getting pregnant, tests are left out: a test must never take a fertile
    day away.
- **Late periods and pause:** a passed expected period stays late
  (`days_late > 0`) and is never quietly moved forward; while late, ovulation
  and fertile estimates are hidden. Once more than one typical cycle late
  (`STALE_AFTER_LATE_CYCLES = 1`), the forecast pauses (`stale = true`) until
  the next period is logged. Forecasts also pause during a pregnancy until the
  user reports their period is back.
- **Outlook:** later cycles (`Forecast::outlook`) are shown at full strength
  for one month and then fade evenly, disappearing at 4 months (Low), 7 months
  (Medium), and 10 months (High). Later cycles use the exact mean so dates do
  not drift.
- User-logged days are never overwritten by predictions.

## 6.2 Target engine (symptothermal and Bayesian, planned for M2 to M4)

Calendar estimates alone have wide uncertainty. Ovulation tests are already used
(6.1). Temperature and mucus are collected in Getting pregnant mode, and a future
engine will combine all signs in two layers:

**Deterministic rules (Sensiplan family, planned M2):**

- **Peak-day (mucus):** `P` is the last day with stretchy egg-white mucus;
  mucus close is the evening of `P + 3` if `P+1` through `P+3` are dry.
- **3-over-6 (thermal):** three high BBT readings above the six preceding lows,
  with the third clearing the coverline by at least 0.2 °C; thermal close is
  the evening of day `n`, ovulation assigned to `n - 2`.
- **Combination rule:** the fertile window stays open until both engines
  resolve (`fertile_close = max(thermal_close, mucus_close)`). If only one
  signal is logged, it governs alone.

**Probabilistic layer (planned M3):**

- **Outlier filter** (Iglewicz-Hoaglin robust z-score, 3.5 threshold) to reject
  noisy BBT readings before rules or priors see them.
- **CUSUM** thermal-shift detector (`k = 0.1 °C`, `h = 0.3 °C`, at least 6
  readings) to tolerate single-day spikes.
- **Bayesian posterior** over ovulation day from independent marker kernels
  (mucus, LH positive, BBT shift, wearable HRV/RHR) with decoupled follicular
  and luteal priors and shrinkage personalization. Anovulatory cycles will be
  excluded from luteal-prior updates.
- **Calibration harness:** a Monte Carlo harness checking 95% fertile-window
  coverage in `[93%, 97%]`, run on every kernel change.

All outputs remain labeled as **estimates** with visible uncertainty and carry
no contraceptive efficacy claims (see [Overview](00-overview.md)).

---

← [5. Data Model](04-data-model.md) | → [7. Cycle Domain](06-cycle-domain.md) | ← [Index](README.md)
