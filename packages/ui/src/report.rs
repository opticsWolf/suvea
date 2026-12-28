//! The doctor's report on paper: lays [`Report`] out on A4 pages.
//!
//! The pages are lists of texts and boxes. [`crate::report_pdf`] writes them as
//! a PDF and [`page_svg`] draws the same ones in the app, so the preview shows
//! what the clinic gets, without a PDF viewer.

use std::sync::OnceLock;

use chrono::NaiveDate;
use skrifa::instance::{Location, Size};
use skrifa::{FontRef, MetadataProvider};

use menstrual_core::model::Flow;
use menstrual_core::pregnancy::Progress;
use menstrual_core::report::{Lengths, Report, Row, Span, Topic, When};
use menstrual_core::symptom::Symptom;

use crate::i18n::{day_unit, format_day, format_decimal, t};
use crate::ui::symptoms::symptom_name;

/// Manrope with Latin, Turkish and Cyrillic letters. As TTF, because a PDF
/// cannot hold WOFF2.
pub const FONT: &[u8] = include_bytes!("../assets/fonts/manrope-report.ttf");
pub const REGULAR: f32 = 450.0;
pub const BOLD: f32 = 750.0;

/// A4 in points.
pub const PAGE: (f32, f32) = (595.0, 842.0);
const LEFT: f32 = 48.0;
const RIGHT: f32 = PAGE.0 - 48.0;
const WIDTH: f32 = RIGHT - LEFT;
const TOP: f32 = 48.0;
const BOTTOM: f32 = PAGE.1 - 62.0;

const TEXT: f32 = 9.5;
const SMALL: f32 = 8.0;
const TINY: f32 = 6.5;

type Color = [u8; 3];
const INK: Color = [0x1c, 0x14, 0x33];
const MUTED: Color = [0x5d, 0x54, 0x74];
const LINE: Color = [0xdd, 0xd6, 0xea];
const PANEL: Color = [0xf6, 0xf2, 0xfd];
/// From no bleeding to very heavy. Each is clearly darker than the one before,
/// also printed in grey.
const FLOWS: [Color; 6] = [
    [0xf1, 0xed, 0xf8],
    [0xfb, 0xcf, 0xd8],
    [0xf5, 0x9a, 0xb0],
    [0xdf, 0x54, 0x78],
    [0xae, 0x1f, 0x4b],
    [0x66, 0x0a, 0x2a],
];

#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// `y` is the line the letters stand on.
    Text { x: f32, y: f32, size: f32, bold: bool, color: Color, text: String },
    Box { x: f32, y: f32, w: f32, h: f32, color: Color },
}

pub type Page = Vec<Mark>;

/// Widths and existing letters of [`FONT`] in one weight.
struct Metrics {
    font: FontRef<'static>,
    location: Location,
}

impl Metrics {
    fn of(bold: bool) -> &'static Self {
        static BOTH: OnceLock<[Metrics; 2]> = OnceLock::new();
        let both = BOTH.get_or_init(|| {
            [REGULAR, BOLD].map(|weight| {
                let font = FontRef::new(FONT).expect("the bundled font is readable");
                Metrics { location: font.axes().location([("wght", weight)]), font }
            })
        });
        &both[usize::from(bold)]
    }

    fn width(&self, text: &str, size: f32) -> f32 {
        let charmap = self.font.charmap();
        let glyphs = self.font.glyph_metrics(Size::new(size), &self.location);
        text.chars()
            .filter_map(|c| glyphs.advance_width(charmap.map(c)?))
            .sum()
    }
}

fn width(text: &str, size: f32, bold: bool) -> f32 {
    Metrics::of(bold).width(text, size)
}

/// `text` as it can be printed. Pictures such as emojis are dropped; a letter of
/// another script becomes a question mark, so that something is seen to be missing.
fn printable(text: &str) -> String {
    let charmap = Metrics::of(false).font.charmap();
    text.chars()
        .filter_map(|c| match c {
            c if c.is_whitespace() => Some(' '),
            c if charmap.map(c).is_some() => Some(c),
            c if c.is_alphanumeric() => Some('?'),
            _ => None,
        })
        .collect()
}

/// Break `text` into lines no wider than `room`, a longer word also in itself.
fn wrap(text: &str, size: f32, bold: bool, room: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in printable(paragraph).split_whitespace() {
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if width(&longer, size, bold) <= room {
                line = longer;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                line.push(c);
                if width(&line, size, bold) > room && line.chars().count() > 1 {
                    line.pop();
                    lines.push(std::mem::replace(&mut line, c.to_string()));
                }
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

fn fill(text: String, values: &[(&str, &str)]) -> String {
    values.iter().fold(text, |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

/// A cell of a table: lines of text, each with size, weight and color.
type Cell = Vec<(String, f32, bool, Color)>;

fn cell(text: impl Into<String>) -> Cell {
    vec![(text.into(), TEXT, false, INK)]
}

struct Sheet<'a> {
    locale: &'a str,
    pages: Vec<Page>,
    /// Upper edge of what comes next.
    y: f32,
}

impl Sheet<'_> {
    fn t(&self, key: &str) -> String {
        t(self.locale, key)
    }

    fn page(&mut self) -> &mut Page {
        if self.pages.is_empty() {
            self.pages.push(Page::new());
        }
        self.pages.last_mut().expect("there is a page")
    }

    fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, color: Color, text: &str) {
        let text = printable(text);
        if !text.trim().is_empty() {
            self.page().push(Mark::Text { x, y, size, bold, color, text });
        }
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.page().push(Mark::Box { x, y, w, h, color });
    }

    /// Start a new page unless `height` still fits on this one.
    fn room(&mut self, height: f32) -> bool {
        let full = self.y + height > BOTTOM && self.y > TOP;
        if full {
            self.pages.push(Page::new());
            self.y = TOP;
        }
        full
    }

    fn lines(&mut self, text: &str, size: f32, color: Color) {
        for line in wrap(text, size, false, WIDTH) {
            self.room(size * 1.45);
            let y = self.y + size * 1.05;
            self.text(LEFT, y, size, false, color, &line);
            self.y += size * 1.45;
        }
    }

    /// `with` is the height of what must not be parted from the heading.
    fn heading(&mut self, text: &str, with: f32) {
        self.room(38.0 + with);
        if self.y > TOP {
            self.y += 12.0;
            let y = self.y;
            self.rect(LEFT, y, WIDTH, 0.7, LINE);
            self.y += 10.0;
        }
        let y = self.y + 11.5;
        self.text(LEFT, y, 11.5, true, INK, text);
        self.y += 20.0;
    }

    /// Boxes with a label, a value and a line below it.
    fn boxes(&mut self, boxes: &[(String, String, String)]) {
        const GAP: f32 = 8.0;
        let columns = boxes.len().clamp(2, 4);
        let w = (WIDTH - GAP * (columns - 1) as f32) / columns as f32;
        for row in boxes.chunks(columns) {
            let cells: Vec<Cell> = row
                .iter()
                .map(|(label, value, below)| {
                    let mut all = Cell::new();
                    for (text, size, bold, color) in
                        [(label, SMALL, false, MUTED), (value, 11.0, true, INK), (below, SMALL, false, MUTED)]
                    {
                        let lines = wrap(text, size, bold, w - 18.0);
                        all.extend(lines.into_iter().map(|line| (line, size, bold, color)));
                    }
                    all
                })
                .collect();
            let height = cells.iter().map(|cell| cell_height(cell)).fold(0.0, f32::max) + 16.0;
            self.room(height);
            for (n, cell) in cells.iter().enumerate() {
                let (x, y) = (LEFT + n as f32 * (w + GAP), self.y);
                self.rect(x, y, w, height, PANEL);
                self.cell(x + 9.0, y + 8.0, cell);
            }
            self.y += height + GAP;
        }
        self.y -= GAP - 2.0;
    }

    fn cell(&mut self, x: f32, y: f32, cell: &Cell) {
        let mut y = y;
        for (text, size, bold, color) in cell {
            self.text(x, y + size * 1.02, *size, *bold, *color, text);
            y += size * 1.38;
        }
    }

    /// Rows with columns of the given shares of the width. The head is repeated
    /// on every page.
    fn table(&mut self, shares: &[f32], head: &[String], rows: &[Vec<Cell>]) {
        let total: f32 = shares.iter().sum();
        let widths: Vec<f32> = shares.iter().map(|share| WIDTH * share / total).collect();
        let fit = |cells: &[Cell]| -> Vec<Cell> {
            let one = |(cell, w): (&Cell, &f32)| -> Cell {
                cell.iter()
                    .flat_map(|(text, size, bold, color)| {
                        let lines = wrap(text, *size, *bold, w - 8.0);
                        lines.into_iter().map(|line| (line, *size, *bold, *color))
                    })
                    .collect()
            };
            cells.iter().zip(&widths).map(one).collect()
        };
        let head: Vec<Cell> =
            fit(&head.iter().map(|text| vec![(text.clone(), SMALL, true, MUTED)]).collect::<Vec<_>>());
        let mut head_due = head.iter().any(|cell| !cell.is_empty());
        for (n, row) in rows.iter().enumerate() {
            let row = fit(row);
            // A cell taller than a page goes on over the next ones.
            let mut parts = vec![vec![Cell::new(); row.len()]];
            for (column, cell) in row.into_iter().enumerate() {
                for (part, lines) in cell.chunks(40).enumerate() {
                    if parts.len() <= part {
                        parts.push(vec![Cell::new(); widths.len()]);
                    }
                    parts[part][column] = lines.to_vec();
                }
            }
            for part in &parts {
                let new_page = self.room(row_height(part) + if head_due { row_height(&head) } else { 0.0 });
                if (head_due || new_page) && head.iter().any(|cell| !cell.is_empty()) {
                    self.row(&widths, &head, true);
                }
                head_due = false;
                self.row(&widths, part, n + 1 < rows.len());
            }
        }
    }

    fn row(&mut self, widths: &[f32], cells: &[Cell], line: bool) {
        let (mut x, y, height) = (LEFT, self.y, row_height(cells));
        for (cell, w) in cells.iter().zip(widths) {
            self.cell(x, y + 4.0, cell);
            x += w;
        }
        if line {
            self.rect(LEFT, y + height - 0.6, WIDTH, 0.6, LINE);
        }
        self.y += height;
    }

    /// Names with their values.
    fn facts(&mut self, facts: &[(String, String)]) {
        let rows: Vec<_> = facts.iter().map(|(name, value)| vec![cell(name), cell(value)]).collect();
        self.table(&[2.0, 3.0], &[], &rows);
    }
}

fn cell_height(cell: &Cell) -> f32 {
    cell.iter().map(|(_, size, ..)| size * 1.38).sum()
}

fn row_height(cells: &[Cell]) -> f32 {
    cells.iter().map(cell_height).fold(0.0, f32::max) + 8.0
}

fn flow_name(locale: &str, flow: Flow) -> String {
    t(locale, match flow {
        Flow::None => "flow.none",
        Flow::Spotting => "flow.spotting",
        Flow::Light => "flow.light",
        Flow::Moderate => "flow.moderate",
        Flow::Heavy => "flow.heavy",
        Flow::VeryHeavy => "flow.very_heavy",
    })
}

fn days(locale: &str, count: usize) -> String {
    format!("{count} {}", day_unit(locale, count as f64))
}

/// Name without the tile around it: "Creamy" alone says nothing on paper.
fn entry_name(locale: &str, symptom: Symptom) -> String {
    use Symptom::*;
    let of = |group: &str| format!("{}: {}", t(locale, group), symptom_name(locale, symptom));
    match symptom {
        MucusDry | MucusSticky | MucusCreamy | MucusWatery | MucusStretchy | DischargeMilky
        | DischargeMore | DischargeLeaking => of("group.discharge"),
        BabyMoves | BabyHiccups | BabyMovesLess => of("group.baby"),
        PregnancyFaint | PregnancyNegative => of("conceive.test"),
        OvulationNegative => of("group.ovulation_test"),
        PatchChanged => {
            format!("{}, {}: {}", t(locale, "prevent.method.patch"), t(locale, "prevent.method.ring"), symptom_name(locale, symptom))
        }
        PillOnTime => format!("{}: {}", t(locale, "prevent.method.pill"), symptom_name(locale, symptom)),
        OvulationPositive => t(locale, "report.page.ovulation_positive"),
        PregnancyPositive => t(locale, "report.page.pregnancy_positive"),
        PillMissed => t(locale, "report.page.missed"),
        PillLate => t(locale, "report.page.late"),
        Sex => t(locale, "report.page.sex_days"),
        SexUnprotected => t(locale, "report.page.sex_unprotected"),
        _ => symptom_name(locale, symptom),
    }
}

/// The pages of `report` in `locale`. `name` is printed if it is not empty.
pub fn pages(report: &Report, locale: &str, name: &str) -> Vec<Page> {
    let mut sheet = Sheet { locale, pages: Vec::new(), y: TOP };
    let from_to = |from: &str, to: &str| fill(t(locale, "report.page.to"), &[("from", from), ("to", to)]);
    let date = |day: NaiveDate| format_day(locale, day);

    let title = match report.span {
        Span::Months(_) => "report.page.cycle_title",
        Span::Pregnancy => "report.page.pregnancy_title",
    };
    let y = sheet.y;
    let title = sheet.t(title);
    sheet.text(LEFT, y + 17.0, 18.0, true, INK, &title);
    sheet.text(LEFT, y + 33.0, TEXT, false, MUTED, &from_to(&date(report.from), &date(report.to)));
    sheet.y += 46.0;

    overview(&mut sheet, report);
    if report.has(Topic::Bleeding) {
        bleeding(&mut sheet, report);
    }
    if report.has(Topic::Symptoms) {
        let heading = sheet.t("report.part.symptoms");
        sheet.heading(&heading, 40.0);
        let weeks = report.span == Span::Pregnancy;
        let head = [
            "report.page.symptom",
            "report.page.days",
            if weeks { "report.page.when_pregnant" } else { "report.page.when" },
            "report.page.strength",
        ]
        .map(|key| t(locale, key));
        let rows: Vec<_> = report
            .symptoms
            .iter()
            .map(|row| {
                let kinds: Vec<_> = row
                    .kinds
                    .iter()
                    .map(|(kind, days)| format!("{} {days}", symptom_name(locale, *kind)))
                    .collect();
                let mut name = cell(entry_name(locale, row.symptom));
                name.push((kinds.join(", "), SMALL, false, MUTED));
                let when = match row.when {
                    None => String::new(),
                    Some(When::Spread) => t(locale, "report.page.spread"),
                    Some(When::CycleDays(a, b) | When::Weeks(a, b)) if a == b => a.to_string(),
                    Some(When::CycleDays(a, b) | When::Weeks(a, b)) => from_to(&a.to_string(), &b.to_string()),
                };
                let strengths: Vec<_> = ["mild", "moderate", "severe"]
                    .iter()
                    .zip(row.strengths)
                    .filter(|(_, days)| *days > 0)
                    .map(|(id, days)| format!("{} {days}", t(locale, &format!("log.severity.{id}"))))
                    .collect();
                vec![name, cell(row.dates.len().to_string()), cell(when), cell(strengths.join(", "))]
            })
            .collect();
        sheet.table(&[3.2, 1.4, 2.2, 2.4], &head, &rows);
    }

    let counts = |rows: &[Row]| -> Vec<(String, String)> {
        rows.iter().map(|row| (entry_name(locale, row.symptom), days(locale, row.dates.len()))).collect()
    };
    let dates = |row: &Row| row.dates.iter().map(|day| date(*day)).collect::<Vec<_>>().join(", ");
    let mut facts = |topic: Topic, facts: Vec<(String, String)>| {
        if report.has(topic) {
            let heading = sheet.t(part_key(topic));
            sheet.heading(&heading, 20.0);
            sheet.facts(&facts);
        }
    };

    let mut mood = Vec::new();
    if !report.moods.is_empty() {
        let moods: Vec<_> = report.moods.iter().map(|(mood, days)| format!("{} {days}", t(locale, mood))).collect();
        mood.push((t(locale, "report.page.moods"), moods.join(", ")));
    }
    mood.extend(counts(&report.feelings));
    facts(Topic::Mood, mood);

    let mut tests = Vec::new();
    if let Some(found) = report.temperatures {
        let degree = |value: f64| format_decimal(locale, value, if value.fract() * 10.0 % 1.0 == 0.0 { 1 } else { 2 });
        let unit = if found.fahrenheit { "°F" } else { "°C" };
        let range = if found.lowest == found.highest {
            degree(found.lowest)
        } else {
            from_to(&degree(found.lowest), &degree(found.highest))
        };
        tests.push((t(locale, "report.page.temperature"), format!("{range} {unit}, {}", days(locale, found.count))));
    }
    for row in &report.tests {
        let by_date = matches!(
            row.symptom,
            Symptom::OvulationPositive | Symptom::PregnancyPositive | Symptom::PregnancyFaint
        );
        let value = if by_date { dates(row) } else { days(locale, row.dates.len()) };
        tests.push((entry_name(locale, row.symptom), value));
    }
    facts(Topic::Tests, tests);

    let mut contraception = Vec::new();
    if let Some((method, since)) = report.method {
        let id = serde_json::to_value(method).ok().and_then(|id| id.as_str().map(String::from)).unwrap_or_default();
        let mut value = t(locale, &format!("prevent.method.{id}"));
        if let Some(since) = since {
            value = format!("{value}, {}", fill(t(locale, "report.page.since"), &[("date", &date(since))]));
        }
        contraception.push((t(locale, "report.page.method"), value));
    }
    for row in &report.contraception {
        let value = match row.symptom {
            Symptom::EmergencyContraception => dates(row),
            _ => days(locale, row.dates.len()),
        };
        contraception.push((entry_name(locale, row.symptom), value));
    }
    facts(Topic::Contraception, contraception);
    facts(Topic::Sex, counts(&report.sex));

    if report.has(Topic::Notes) {
        let heading = sheet.t(part_key(Topic::Notes));
        sheet.heading(&heading, 20.0);
        let rows: Vec<_> = report.notes.iter().map(|(day, note)| vec![cell(date(*day)), cell(note)]).collect();
        sheet.table(&[1.0, 4.2], &[], &rows);
    }

    sheet.y += 16.0;
    let basis = sheet.t("report.page.basis");
    sheet.room(wrap(&basis, SMALL, false, WIDTH).len() as f32 * SMALL * 1.45);
    sheet.lines(&basis, SMALL, MUTED);

    // What stands on every page: whose it is, when it was made, and its number.
    let name = printable(name);
    let name = name.trim();
    let total = sheet.pages.len().to_string();
    let created = fill(sheet.t("report.page.created"), &[("date", &date(report.to))]);
    let mut pages = std::mem::take(&mut sheet.pages);
    for (n, page) in (1..).zip(&mut pages) {
        let number = fill(t(locale, "report.page.number"), &[("n", &n.to_string()), ("total", &total)]);
        let y = PAGE.1 - 36.0;
        let mut put = |x: f32, y: f32, size: f32, bold: bool, color: Color, text: &str| {
            page.push(Mark::Text { x, y, size, bold, color, text: text.to_string() });
        };
        put(LEFT, y, SMALL, false, MUTED, &created);
        put(RIGHT - width(&number, SMALL, false), y, SMALL, false, MUTED, &number);
        if !name.is_empty() {
            let short = wrap(name, TEXT, true, WIDTH * 0.45).swap_remove(0);
            put(RIGHT - width(&short, TEXT, true), 36.0, TEXT, true, INK, &short);
        }
    }
    pages
}

/// Name of a topic, on the paper and in the choice of what goes in.
pub fn part_key(topic: Topic) -> &'static str {
    match topic {
        Topic::Bleeding => "report.part.bleeding",
        Topic::Symptoms => "report.part.symptoms",
        Topic::Mood => "report.part.mood",
        Topic::Tests => "report.part.tests",
        Topic::Contraception => "report.part.contraception",
        Topic::Sex => "report.part.sex",
        Topic::Notes => "report.part.notes",
    }
}

fn overview(sheet: &mut Sheet, report: &Report) {
    let locale = sheet.locale;
    let missing = || t(locale, "report.page.not_enough");
    let mut boxes = Vec::new();
    if let Some(pregnancy) = report.pregnancy {
        let week = match pregnancy.progress {
            Progress::Week { weeks, days } => format!("{weeks} + {days}"),
            Progress::NoDate | Progress::PastLimit => missing(),
        };
        boxes.push((t(locale, "report.page.week"), week, String::new()));
        let due = pregnancy.due.map_or_else(missing, |due| format_day(locale, due));
        boxes.push((t(locale, "report.page.due_date"), due, String::new()));
    }
    let last = report.last_period.map_or_else(missing, |day| format_day(locale, day));
    let last = (t(locale, "report.page.last_period"), last, String::new());
    if report.span == Span::Pregnancy {
        boxes.push(last);
    } else {
        let lengths = |lengths: Option<Lengths>| match lengths {
            None => (missing(), String::new()),
            Some(found) => (
                days(locale, found.average as usize),
                if found.shortest == found.longest {
                    t(locale, "report.page.average")
                } else {
                    let (min, max) = (found.shortest.to_string(), found.longest.to_string());
                    let range = fill(t(locale, "report.page.from_to"), &[("min", &min), ("max", &max)]);
                    format!("{}, {range}", t(locale, "report.page.average"))
                },
            ),
        };
        let (value, mut below) = lengths(report.cycle_lengths);
        if let Some(found) = report.cycle_lengths {
            below = format!("{below}\n{}: {}", t(locale, "report.page.cycles_counted"), found.count);
        }
        boxes.push((t(locale, "report.page.cycle_length"), value, below));
        let (value, below) = lengths(report.period_lengths);
        boxes.push((t(locale, "report.page.period_length"), value, below));
        boxes.push(last);
        if let Some(day) = report.heaviest_day {
            let value = fill(t(locale, "report.page.heaviest_day"), &[("n", &day.to_string())]);
            boxes.push((t(locale, "report.page.heaviest"), value, String::new()));
        }
    }
    let heading = sheet.t("report.page.overview");
    sheet.heading(&heading, 60.0);
    sheet.boxes(&boxes);
}

fn bleeding(sheet: &mut Sheet, report: &Report) {
    const LABEL: f32 = 66.0;
    const LENGTH: f32 = 26.0;
    const ROW: f32 = 14.0;
    const GAP: f32 = 1.6;
    let locale = sheet.locale;

    if !report.cycles.is_empty() {
        let heading = sheet.t("report.page.bleeding");
        sheet.heading(&heading, 70.0);
        let columns = report.cycles.iter().map(|row| row.days.len()).max().unwrap_or(0).max(28);
        let step = (WIDTH - LABEL - LENGTH) / columns as f32;
        let numbers = |sheet: &mut Sheet| {
            let y = sheet.y + TINY;
            for day in (1..=columns).filter(|day| *day == 1 || day % 5 == 0) {
                let text = day.to_string();
                let middle = LEFT + LABEL + (day as f32 - 0.5) * step - GAP / 2.0;
                sheet.text(middle - width(&text, TINY, false) / 2.0, y, TINY, false, MUTED, &text);
            }
            sheet.y += TINY + 5.0;
        };
        numbers(sheet);
        for cycle in report.cycles.iter().rev() {
            if sheet.room(ROW) {
                numbers(sheet);
            }
            let y = sheet.y;
            sheet.text(LEFT, y + 9.0, SMALL, false, INK, &format_day(locale, cycle.start));
            for (n, flow) in cycle.days.iter().enumerate() {
                let x = LEFT + LABEL + n as f32 * step;
                sheet.rect(x, y, step - GAP, ROW - 2.4, FLOWS[*flow as usize]);
            }
            if let Some(length) = cycle.length {
                let text = length.to_string();
                sheet.text(RIGHT - width(&text, SMALL, true), y + 9.0, SMALL, true, INK, &text);
            }
            sheet.y += ROW;
        }
        sheet.y += 5.0;
        legend(sheet);
        let note = sheet.t("report.page.bleeding_note");
        sheet.lines(&note, SMALL, MUTED);
    }

    let mut facts = Vec::new();
    for days in report.other_bleeding.chunk_by(|a, b| a.0.succ_opt() == Some(b.0)) {
        let (first, last) = (days[0].0, days[days.len() - 1].0);
        let mut when = format_day(locale, first);
        if first != last {
            when = fill(t(locale, "report.page.to"), &[("from", &when), ("to", &format_day(locale, last))]);
        }
        let mut flows: Vec<Flow> = days.iter().map(|day| day.1).collect();
        flows.dedup();
        let flows: Vec<_> = flows.into_iter().map(|flow| flow_name(locale, flow)).collect();
        facts.push((when, flows.join(", ")));
    }
    if !facts.is_empty() {
        let heading = sheet.t("report.page.other_bleeding");
        sheet.heading(&heading, 20.0);
        sheet.facts(&facts);
    }
    if !report.clots.is_empty() {
        if report.cycles.is_empty() && report.other_bleeding.is_empty() {
            let heading = sheet.t("report.part.bleeding");
            sheet.heading(&heading, 20.0);
        } else {
            sheet.y += 4.0;
        }
        let clots = report.clots.iter();
        let clots: Vec<_> =
            clots.map(|row| (symptom_name(locale, row.symptom), days(locale, row.dates.len()))).collect();
        sheet.facts(&clots);
    }
}

/// What the shades mean, by name, as they are hard to tell apart in a bad copy.
fn legend(sheet: &mut Sheet) {
    sheet.room(SMALL * 3.0);
    let mut x = LEFT;
    for flow in [Flow::Spotting, Flow::Light, Flow::Moderate, Flow::Heavy, Flow::VeryHeavy] {
        let (name, y) = (flow_name(sheet.locale, flow), sheet.y);
        sheet.rect(x, y, 9.0, 9.0, FLOWS[flow as usize]);
        sheet.text(x + 13.0, y + 7.6, SMALL, false, INK, &name);
        x += 13.0 + width(&name, SMALL, false) + 14.0;
    }
    sheet.y += 15.0;
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A page as a picture for the app. Its letters are set in `Suvea Report`, see
/// [`font_css`].
pub fn page_svg(page: &Page) -> String {
    let hex = |[r, g, b]: Color| format!("#{r:02x}{g:02x}{b:02x}");
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" aria-hidden=\"true\">",
        PAGE.0, PAGE.1
    );
    for mark in page {
        svg += &match mark {
            Mark::Text { x, y, size, bold, color, text } => format!(
                "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"Suvea Report\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{}\">{}</text>",
                if *bold { BOLD } else { REGULAR },
                hex(*color),
                escape(text),
            ),
            Mark::Box { x, y, w, h, color } => format!(
                "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"{}\"/>",
                hex(*color)
            ),
        };
    }
    svg + "</svg>"
}

/// The words of a page in reading order, for screen readers.
pub fn page_text(page: &Page) -> String {
    let words = page.iter().filter_map(|mark| match mark {
        Mark::Text { text, .. } => Some(text.as_str()),
        Mark::Box { .. } => None,
    });
    words.collect::<Vec<_>>().join(". ")
}

/// The font of [`page_svg`], only needed while a preview is open.
pub fn font_css() -> &'static str {
    use base64::Engine;
    static CSS: OnceLock<String> = OnceLock::new();
    CSS.get_or_init(|| {
        format!(
            "@font-face{{font-family:'Suvea Report';font-weight:200 800;src:url(data:font/ttf;base64,{}) format('truetype');}}",
            base64::engine::general_purpose::STANDARD.encode(FONT)
        )
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::demo::demo;
    use crate::i18n::LOCALES;
    use menstrual_core::purpose::Purpose;
    use std::collections::BTreeSet;

    pub(crate) fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    pub(crate) fn sample(purpose: Purpose, span: Span) -> Report {
        let today = day(12, 28);
        let mut demo = demo(purpose, today);
        let open = demo.aim.pregnancy.map(|p| p.paused_from());
        menstrual_core::pregnancy::mark_runs(&mut demo.logs, &[], open);
        Report::new(&demo.logs, &demo.aim, span, today)
    }

    fn spans() -> Vec<Report> {
        let mut all: Vec<_> = [Purpose::Cycle, Purpose::Prevent, Purpose::Conceive, Purpose::Pregnant]
            .into_iter()
            .flat_map(|purpose| [3, 6, 12].map(|months| sample(purpose, Span::Months(months))))
            .collect();
        all.push(sample(Purpose::Pregnant, Span::Pregnancy));
        all
    }

    #[test]
    fn nothing_leaves_the_page_and_every_text_exists() {
        for locale in LOCALES {
            for report in spans() {
                let pages = pages(&report, locale, "Maxi Mustermensch");
                assert!((1..=6).contains(&pages.len()), "{locale}: {} pages", pages.len());
                for mark in pages.iter().flatten() {
                    let (x, right, bottom) = match mark {
                        Mark::Text { x, y, size, bold, text, .. } => {
                            assert!(!text.contains('{') && !text.contains("report.") && !text.contains("item."), "{locale}: {text}");
                            (*x, x + width(text, *size, *bold), *y)
                        }
                        Mark::Box { x, y, w, h, .. } => (*x, x + w, y + h),
                    };
                    assert!(x >= LEFT - 0.1 && right <= RIGHT + 0.5 && bottom <= PAGE.1 - 30.0, "{locale}: {mark:?}");
                }
            }
        }
    }

    #[test]
    fn texts_do_not_run_into_each_other() {
        for locale in LOCALES {
            for report in spans() {
                for page in pages(&report, locale, "") {
                    let texts: Vec<_> = page
                        .iter()
                        .filter_map(|mark| match mark {
                            Mark::Text { x, y, size, bold, text, .. } => Some((*x, *y, x + width(text, *size, *bold), text)),
                            _ => None,
                        })
                        .collect();
                    for (n, a) in texts.iter().enumerate() {
                        for b in &texts[n + 1..] {
                            let apart = (a.1 - b.1).abs() > 5.0 || a.2 <= b.0 + 0.1 || b.2 <= a.0 + 0.1;
                            assert!(apart, "{locale}: {:?} on {:?}", a.3, b.3);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn only_what_was_chosen_is_printed() {
        let mut report = sample(Purpose::Prevent, Span::Months(6));
        report.notes = vec![(day(12, 1), "very private".into())];
        let printed = |report: &Report| pages(report, "en", "").iter().map(page_text).collect::<String>();
        assert!(printed(&report).contains("very private"));
        let only = report.only(&BTreeSet::from([Topic::Bleeding]));
        let text = printed(&only);
        assert!(text.contains(&t("en", "report.page.cycle_length")) && text.contains(&t("en", "report.page.bleeding")));
        for topic in Topic::ALL.into_iter().filter(|topic| *topic != Topic::Bleeding) {
            assert!(!text.contains(&t("en", part_key(topic))), "{topic:?}");
        }
        assert!(!text.contains("private"));
    }

    #[test]
    fn long_notes_go_on_over_the_pages() {
        let mut report = sample(Purpose::Cycle, Span::Months(3)).only(&BTreeSet::new());
        let face = char::from_u32(0x1F642).unwrap();
        let note = format!("Schmerzen {face} links, zwei Stunden. ").repeat(400) + &"x".repeat(900) + " 漢字 END";
        report.notes = vec![(day(12, 1), note)];
        let pages = pages(&report, "de", "");
        assert!(pages.len() > 3);
        let text: String = pages.iter().map(page_text).collect();
        assert_eq!(text.matches("Schmerzen").count(), 400);
        assert_eq!(text.matches('x').count(), 900);
        assert!(text.contains("END") && text.contains('?') && !text.contains(face));
    }

    #[test]
    fn a_page_as_a_picture_cannot_carry_markup() {
        let mut report = sample(Purpose::Cycle, Span::Months(3)).only(&BTreeSet::new());
        report.notes = vec![(day(12, 1), "<script>\"&".into())];
        let svg: String = pages(&report, "en", "<b>").iter().map(page_svg).collect();
        assert!(svg.contains("&lt;script&gt;&quot;&amp;") && !svg.contains("<script") && !svg.contains("<b>"));
    }
}
