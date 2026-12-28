# Süvea adaptive layout (phones, tablets, and computers)

← [Specification Index](../README.md) | [Style guide](style-guide.md)

Implemented layout specification for adapting Süvea's interface to tablets,
split views, and desktop windows while keeping the phone layout unchanged.

## 1. Space, not device — breakpoints in `rem`

All layout thresholds are expressed in `rem` (relative to the reader's root
text size). A single viewport tracker (`LayoutTracker` in Rust) computes the
active tier and writes it to `.app-shell[data-layout="..."]`. Both CSS shell
rules and Rust structural branches read that same attribute, so CSS and Rust
never disagree.

Using `rem` means enlarging text to 200 % automatically drops a tablet or small
PC window into a roomier, narrower column tier instead of squeezing long words
into narrow panes.

| Tier | `data-layout` | Condition (`rem`) | At 100 % text (16 px) | At 200 % text (32 px) | Navigation & structure |
|---|---|---|---|---|---|
| **Compact** | `compact` | `width < 40rem` | `< 640 px` | `< 1280 px` | Floating bottom bar, 560 px single column, bottom sheets — **unchanged from phone layout** |
| **Medium (narrow)** | `medium-narrow` | `40rem <= width < 46rem` | `640–735 px` | `1280–1471 px` | Vertical left rail (`5.5rem`), single-column cards, page-by-page Settings, centered modal dialogs |
| **Medium** | `medium` | `width >= 46rem` and (`width < 68.75rem` or `height < 33.75rem`) | `736–1099 px` (or wide & `< 540 px` tall) | `1472–2199 px` | Vertical left rail (`5.5rem`), 2-column content grids, split-pane Settings, centered modal dialogs |
| **Wide** | `wide` | `width >= 68.75rem` and `height >= 33.75rem` | `>= 1100 px` wide & `>= 540 px` tall | `>= 2200 px` wide & `>= 1080 px` tall | Labelled left sidebar (`15rem`), multi-column grids, docked non-modal Log side panel, article TOC beside reading column |

### Why these numbers

- **`40rem` (640 px at 100 %):** Below 640 px, a side rail (~88 px) would push
  the main pane below 550 px, leaving too little room to improve over the
  existing floating bottom bar. At 640 px, moving navigation to a side rail
  frees 100 px of vertical height for tablets and small PC windows.
- **`46rem` (736 px at 100 %) / `@container view (min-width: 42rem)`:**
  Between 640 px and 700 px, the pane beside the rail is 552–612 px wide.
  Forcing two columns or split Settings inside that width cramps German, French
  and Russian labels (`Einstellungen`, `Aujourd’hui`, `Аналитика`, `Fruchtbares
  Fenster`). Keeping 640–735 px in single-column content while using the side
  rail keeps every label readable with zero clipping. From 736 px onward
  (covering portrait tablets at 820×1180), two columns and split Settings have
  genuine breathing room.
- **`68.75rem × 33.75rem` (1100 × 540 px at 100 %):** Covers landscape tablets
  (1180×820) and PC windows (1440×900). Adding a `33.75rem` height guard keeps
  low PC windows in Medium with a scrollable rail and full-sized Today ring
  rather than squeezing a tall sidebar and docked log panel into too little
  vertical space.
- **Phones stay upright:** On phones (`< 600 dp` smallest width), Android locks
  the app to portrait, so there are no special landscape-phone rules (no
  icon-only rail and no shrunken ring under 500 px height). Low PC windows and
  tablets with an on-screen keyboard scroll cleanly with full-sized controls
  and unclipped ring text.
- **Large monitors:** `.view-inner` caps at `72rem` (1152 px), the Today ring
  caps at `316 px`, calendar cards stay crisp, and article body text stays
  within `42rem` (~65–72 characters per line).

### Why inline-size container queries on `.view`

Making `.view` a CSS inline-size container (`@container view`) means every
screen adapts to window width, text zoom, and opening/closing the docked
right-hand Log panel — without ever reacting to height changes:

- At **1440 × 900**, opening the docked Log panel (`~380 px`) leaves `~820 px`
  in `.view` (`>= 42rem`), so **Calendar grid, Forecast, and the Log panel all
  sit side by side**.
- At **1180 × 820**, opening the docked Log panel (`~350 px`) leaves `~590 px`
  in `.view` (`< 42rem`), so `.view` cleanly stacks the Calendar grid above the
  Forecast right beside the Log panel — keeping every calendar day cell wide
  and comfortable to click.

## 2. Screen sketches

### Navigation & Shell

```text
Compact (< 40rem)          Medium (40..68.75rem)        Wide (>= 68.75rem, >= 33.75rem tall)
+---------------------+    +---+-------------------+    +----------+------------------------+
| Title          [⚙] |    | 🌿| Title             |    | 🌿 Süvea | Title                  |
|                     |    |[+]|                   |    | [+ Log ] |                        |
|   single column     |    | ○ |   main content    |    |  ○ Today |     main content       |
|    (<= 560 px)      |    | ▦ |   (1 or 2 cols)   |    |  ▦ Cal   |   (capped <= 72rem)    |
|                     |    | ~ |                   |    |  ~ Ins   |                        |
|  [○][▦][+][~][📖]  |    | 📖|                   |    |  📖 Learn|                        |
+---------------------+    | ⚙ |                   |    | ──────── |                        |
                           +---+-------------------+    |  ⚙ Set   |                        |
                                                        +----------+------------------------+
```

- On Compact, Settings stays in the top-right header (`PageHeader`). On Medium
  and Wide, Settings moves into the bottom of the rail/sidebar and `PageHeader`
  omits the duplicate button — there is always exactly one `data-testid="settings"`
  in the DOM.
- `<nav>` precedes `<main>` in the DOM, so keyboard Tab order flows left to
  right (Navigation → Main content → Docked Log panel).

### Today

```text
Compact                    Medium (820×1180)                 Wide (1440×900)
+---------------+          +---+-----------+------------+    +-------+------------+---------------+
| Your cycle [⚙]|          | R |   (Ring)  | How are    |    | Side  |   (Ring)   | How are you?  |
|    (Ring)     |          | a |           | you today? |    | bar   |  (<=316px) | Coming up     |
|  [Edit today] |          | i | [Edit]    | Coming up  |    |       |  [Edit]    | Small month   |
| How are you?  |          | l |           |            |    |       |            | (tap to log)  |
| Coming up     |          +---+-----------+------------+    +-------+------------+---------------+
+---------------+
```

- On Wide, a compact current-month card sits under *Coming up* so the user can
  glance at the whole month or click any day into the docked Log panel.
- Its mouse-layout day buttons are at least 44 px wide and 40 px high with at
  least 13 px text, tuned so Today fits at `1440 × 900` without scrolling
  across Aurora, Bloom, Midnight, German, Russian, and six-row months (such as
  August 2027). At `1180 × 820`, gentle vertical scrolling is acceptable.

### Calendar & Logging a day

```text
Compact                    Medium (820×1180)                 Wide (1440×900) with Log panel
+---------------+          +---+------------+-----------+    +------+----------+---------+--------+
| Calendar  [⚙] |          | R | Month grid | Next per. |    | Side | Month    | Next    | Today  |
| Month grid    |          | a | & legend   | Forecast  |    | bar  | grid     | Forecast| Flow   |
| Next period   |          | i |            | Past per. |    |      | (usable!)| Past    | Mood   |
| Forecast      |          | l | (Log opens as centered |    |      |          |         | Symps  |
| Past periods  |          |   |  modal dialog)         |    |      |          |         | Note   |
| (Bottom sheet)|          +---+------------+-----------+    +------+----------+---------+ [Save] |
+---------------+                                            +------+----------+---------+--------+
```

- On Wide (`>= 68.75rem` / 1100 px), the selected day is marked with a crisp
  accent outline (`--ac`, distinct from today's `--fg` frame) and
  `aria-pressed="true"`.
- Clicking another day in the calendar switches the docked panel immediately if
  the current draft has no unsaved edits; if unsaved edits exist, the sticky
  unsaved-changes bar prompts *Keep editing / Discard / Save* and advances to
  the clicked day after Save or Discard.

### Insights

| Content width | Arrangement |
|---|---|
| Below `42rem` in `.view` | At a glance, situational notes, Often around this time, Your cycles, Length over time, Your bleeding day by day, After a positive ovulation test (Getting pregnant), symptom circles, symptoms by phase, Feelings and energy, mood, then the doctor's report card. Cards appear when there is data for them. A pregnancy puts its own cards first. |
| From `42rem` in `.view` | At a glance spans the top. Your cycles, bleeding and symptom circles stack on the left. Often around this time, Length over time, symptoms by phase, feelings and mood stack on the right, each at its natural height. Without a length chart, Your cycles spans both columns above symptoms and mood. |
| From `48rem` in `.view` | The columns become equal in width. |

The same container query controls a small layout probe, so the DOM reading order
follows the displayed arrangement as the window, text size or docked Log panel
changes. Both columns size their cards independently. The selected length kind
and symptom stay selected through a resize.

The length chart keeps the full usual range in view and extends the scale for
outlying values. The numbers and month labels are HTML text and scale with the
user's text size. In narrow cards, they wrap together in date order below the
plot. At narrow card widths, the symptom table presents two pairs
of phase cells per symptom and retains the table headers for screen readers.
The period-day drops wrap onto additional lines if needed. The mood curve
retains its compact height and circular dots.

### Learn & Article Reader

- **Learn tab** (pure CSS, no structural changes in `ui/learn.rs`):
  - Compact: stacked Topic of the day, Info of the day, horizontal carousels.
  - Medium: horizontal Topic of the day banner, larger carousel cards, capped
    search input (`<= 34rem`).
  - Wide: Topic of the day beside Info of the day, and category carousels turn
    into multi-column grids (`auto-fill, minmax(13.25rem, 1fr)`).
- **Article reader** (pure CSS over existing `StoryViewer` DOM):
  - Medium: centered reading column (`<= 42rem`).
  - Wide: sticky table of contents (`15.5–19rem`) on the left beside the
    `<= 42rem` reading column. Because the TOC is the first interactive block
    inside `<article>`, Tab order matches the left-to-right visual order.

### Settings

```text
Compact & 640–735 px       Medium (>= 46rem / 736 px) & Wide
+---------------+          +----+---------------+-------------------+
| Settings      |          | N  | Privacy card  | Devices (default) |
| Privacy card  |  tap ->  | a  | Appearance    | / Reminders /     |
| Appearance    |  sub-    | v  | Language      | Lock / Your data  |
| Language      |  page    |    | [Tiles: active| / Medical contacts|
| [2×2 tiles]   |          |    |  highlighted] | / Licenses        |
+---------------+          +----+---------------+-------------------+
```

- In split-pane Settings (`>= 46rem`), **Devices** opens first in a fresh app,
  and the last chosen sub-page is remembered during the session. The active
  tile carries `aria-current="page"` and an accent border. Neither pane renders
  a duplicate `<` back button; switching tabs or pressing Escape closes
  Settings.
- Sub-sheets (*Show code / Enter code*, *Export*, *Import*, *Delete all*) open
  as centered modal dialogs on Medium and Wide.

### Setup, Lock, Waiting, Recovery & Date Picker

- **First Start** and **Lock**: centered inside a soft glass card (`<= 30rem`
  wide) over the ambient background on Medium and Wide so they feel anchored on
  large monitors instead of floating in empty space.
- **Recovery** and **Waiting (`BusyScreen`)**: already centered comfortably.
- **Date Picker**: morphs from bottom sheet to centered modal dialog (`<= 32rem`)
  on Medium and Wide.

## 3. Resizing, keyboards, back navigation, and focus

- **Live resize without losing state:**
  - `LogSheet` is a single component instance across all tiers. Resizing
    between Compact (bottom sheet), Medium (modal dialog), and Wide (docked
    side panel) only toggles CSS classes and the modal Tab trap — typed notes,
    selected flow/mood/symptoms, cursor position, and scroll position stay
    intact.
  - Settings uses one shared sibling tree for both split-pane and page-by-page
    layouts (`settings-list` and `settings-detail` in fixed sibling slots, with
    `display: contents` when not split). Resizing or turning a tablet keeps the
    active sub-page mounted — preserving a shown pairing code, a code being
    typed, a running scan, open sheets, and typed text — while leaving the
    sub-page still unmounts it and cancels pairing via `use_drop`.
- **On-screen keyboards:**
  - While a text field (`input`, `textarea`, or editable element) has focus, a
    height-only change (such as the Android keyboard padding the WebView) does
    not change `data-layout`. A docked Log panel on Wide stays docked instead
    of flipping into a modal dialog, and real width changes (such as turning a
    tablet or narrowing a desktop window) still adapt normally.
  - On focus and viewport resize, the focused text field is scrolled cleanly
    inside its own scroll container (`.sheet` or `.view`) so it stays visible
    both in the docked panel (e.g. `1180 × 420`) and in Medium dialogs at low
    heights (e.g. `820 × 700` or `844 × 200`), without shifting outer
    `overflow: hidden` containers.
- **Focus management:**
  - When modal (Compact/Medium), `focus::open_dialog` traps Tab inside the
    sheet without yanking focus away if focus is already inside.
  - When docked (Wide), `focus::release_trap` removes the Tab trap without
    moving focus, so keyboard users can Tab between the sidebar, calendar, and
    log panel.
- **Back & Escape:**
  - `LogSheet` handles Escape first (even when docked and focus is on the
    calendar), always passing through the unsaved-changes guard if dirty.
  - Pair/Data sheets and Learn articles close next.
  - In split-pane Settings, Back/Escape closes Settings in one step (since both
    list and sub-page are visible together); on Compact/Medium-narrow it pops
    sub-page → Settings home → main tab as before.
  - Android system back (`popstate` guard) uses the same `decide_back_action`
    table.
- **Mouse & touch:** Hover effects are gated behind `@media (hover: hover) and
  (pointer: fine)` so touchscreens never get sticky hover states. Every button
  keeps at least a 44 × 44 px target across all breakpoints.

## 4. Settled decisions

The user reviewed the initial draft and decided:

1. **Small month on Wide Today:** Keep the compact current-month card under
   *Coming up* on Wide Today, sized so Today fits without scrolling at
   `1440 × 900` (all three styles, German/Russian, and six-row months) with at
   least `44 × 40 px` day targets and `>= 13 px` text.
2. **Docked day-logging panel from `68.75rem` (1100 px):** Log docks as a
   non-modal right-hand side panel from 1100 px (`1180 px` stacks Calendar
   above Forecast beside it; `1440 px` shows all three side by side) and opens
   as a centered modal dialog on Medium.
3. **Split-pane Settings from `46rem` (736 px), Devices first:** Settings shows
   list and detail side by side from `46rem`, with **Devices** open first in a
   fresh app.
4. **Phones stay upright:** Phones (`< 600 dp` smallest width) remain locked to
   portrait, so no special landscape-phone layout rules are kept.

## 5. What we decided against

- **Separate desktop components or hidden duplicate DOM:** Avoided duplicating
  navigation or screens; one DOM serves all sizes, with Rust branching only
  where structure genuinely differs (navigation Settings placement, split-pane
  Settings, docked vs. modal Log panel).
- **Two columns at 640–700 px:** At 640 px minus an 88 px rail only ~550 px
  remain, which cramps German, French and Russian labels. Separating the rail
  threshold (`40rem`) from the multi-column content threshold (`46rem` /
  `42rem` container) keeps every label readable.
- **Separate CSS height container queries:** Replacing `@container app` height
  queries with `.app-shell[data-layout="..."]` driven by `LayoutTracker` keeps
  CSS and Rust strictly in sync during on-screen keyboard resizes.
- **Adding new UI strings:** Reused existing i18n keys (`app.title`, `add.day`,
  `menu.settings`, `nav.*`) across all seven locales.

## 6. Remaining ideas (not yet built)

- Optional desktop keyboard shortcuts beyond standard Tab/Escape/arrow keys.
- Multi-month calendar views or persisting desktop window size across restarts.
