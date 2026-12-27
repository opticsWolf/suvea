//! Learn tab and full-screen article reader.
//!
//! Every subject lives in its own JSON file under `content/learn/` and carries
//! all locales (`en`, `de`, ...) side by side. `build.rs` embeds the files, so
//! adding a subject or a language needs no Rust change. Pictures are named by
//! file: `art` opens the article, `section_art` has one spot per section.

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate};
use dioxus::html::Key;
use dioxus::prelude::*;
use serde::Deserialize;

use crate::i18n::t;
use crate::ui::art::{Art, Illustration};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::shell::PageHeader;
use crate::ui::text_field::TextField;

include!(concat!(env!("OUT_DIR"), "/learn_content.rs"));

/// An article to open, and the chapter to start at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArticleLink {
    pub id: String,
    pub chapter: Option<usize>,
}

impl ArticleLink {
    fn new(subject: &LearnSubject, chapter: Option<usize>) -> Self {
        Self { id: subject.id.clone(), chapter }
    }
}

/// Which note closes an article, see "Disclaimer tiers" in `docs/03-ui-ux.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisclaimerTier {
    GeneralInfo,
    HealthFacts,
    FertilityOrSexualHealth,
}

impl DisclaimerTier {
    fn text_key(self) -> Option<&'static str> {
        match self {
            DisclaimerTier::GeneralInfo => None,
            DisclaimerTier::HealthFacts => Some("learn.disclaimer.health"),
            DisclaimerTier::FertilityOrSexualHealth => Some("learn.disclaimer.fertility"),
        }
    }
}

/// One section of an article.
#[derive(Debug, Clone, Deserialize)]
pub struct ContentSection {
    pub heading: String,
    #[serde(default)]
    pub paragraphs: Vec<String>,
    #[serde(default)]
    pub bullets: Vec<String>,
}

/// All text of one subject in one locale.
#[derive(Debug, Clone, Deserialize)]
pub struct LocalizedContent {
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub sections: Vec<ContentSection>,
    #[serde(default)]
    pub key_points: Vec<String>,
    /// Short infos for the "info of the day" card.
    #[serde(default)]
    pub daily: Vec<DailyInfo>,
}

/// One info of the day and the chapter it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DailyInfo {
    pub section: usize,
    pub text: String,
}

/// A Learn subject after validating the bundled JSON metadata.
#[derive(Debug, Clone)]
pub struct LearnSubject {
    pub id: String,
    pub category: &'static Category,
    pub disclaimer: DisclaimerTier,
    /// Never offered unasked, as topic or info of the day or to read next.
    /// Such an article is only opened by choice, from the list or the search.
    pub quiet: bool,
    pub art: Art,
    /// One picture per section, in order.
    pub section_art: Vec<Art>,
    /// Cycle colour token that tints the card.
    pub color: &'static str,
    pub locales: HashMap<String, LocalizedContent>,
}

#[derive(Debug, Deserialize)]
struct RawSubject {
    id: String,
    section: String,
    disclaimer: DisclaimerTier,
    #[serde(default)]
    quiet: bool,
    art: String,
    section_art: Vec<String>,
    color: String,
    locales: HashMap<String, LocalizedContent>,
}

/// A carousel of the Learn tab.
#[derive(Debug, PartialEq, Eq)]
pub struct Category {
    id: &'static str,
    title_key: &'static str,
    icon: Art,
}

const fn category(id: &'static str, title_key: &'static str, icon: Art) -> Category {
    Category { id, title_key, icon }
}

static CATEGORIES: [Category; 6] = [
    category("menstruation", "learn.cat.menstruation", Art::CatMenstruation),
    category("fertility", "learn.cat.fertility", Art::CatFertility),
    category("health", "learn.cat.health", Art::CatHealth),
    category("sexual_wellbeing", "learn.cat.sexual_wellbeing", Art::CatSexualWellbeing),
    category("wellbeing", "learn.cat.wellbeing", Art::CatWellbeing),
    category("privacy", "learn.cat.privacy", Art::CatPrivacy),
];

/// Bundled files only: a mistake in one is a build mistake, and the tests
/// parse every file.
fn parse_subject(id: &str, json: &str) -> LearnSubject {
    let raw: RawSubject =
        serde_json::from_str(json).unwrap_or_else(|e| panic!("Learn subject {id}: {e}"));
    assert_eq!(raw.id, id, "Learn subject id must match its file name");
    let picture = |slug: &str| {
        Art::from_slug(slug).unwrap_or_else(|| panic!("Learn subject {id}: unknown picture '{slug}'"))
    };
    LearnSubject {
        category: CATEGORIES
            .iter()
            .find(|c| c.id == raw.section)
            .unwrap_or_else(|| panic!("Learn subject {id}: unknown section '{}'", raw.section)),
        disclaimer: raw.disclaimer,
        quiet: raw.quiet,
        art: picture(&raw.art),
        section_art: raw.section_art.iter().map(|slug| picture(slug)).collect(),
        color: ["p", "f", "o", "l"]
            .into_iter()
            .find(|c| *c == raw.color)
            .unwrap_or_else(|| panic!("Learn subject {id}: unknown color '{}'", raw.color)),
        locales: raw.locales,
        id: raw.id,
    }
}

/// All embedded Learn subjects, sorted by id.
pub fn subjects() -> &'static [LearnSubject] {
    static SUBJECTS: OnceLock<Vec<LearnSubject>> = OnceLock::new();
    SUBJECTS.get_or_init(|| {
        LEARN_SUBJECT_JSON.iter().map(|(id, json)| parse_subject(id, json)).collect()
    })
}

/// Look up any Learn subject by id.
pub fn find_subject(id: &str) -> Option<&'static LearnSubject> {
    subjects().iter().find(|s| s.id == id)
}

/// The article offered at the end of `subject`: the next one in the order of
/// the Learn tab, and the first again after the last. After a quiet article
/// none is offered, because no other topic is sure to fit.
fn next_subject(subject: &LearnSubject) -> Option<&'static LearnSubject> {
    let mut ordered = CATEGORIES
        .iter()
        .flat_map(|c| offered().filter(move |s| s.category == c))
        .cycle();
    if subject.quiet {
        return None;
    }
    ordered.by_ref().find(|s| s.id == subject.id);
    ordered.next()
}

/// The articles that may be offered unasked.
fn offered() -> impl Iterator<Item = &'static LearnSubject> + Clone {
    subjects().iter().filter(|s| !s.quiet)
}

/// Days between two articles of the same place in the daily order. Without a
/// common factor with the number of articles, every one gets its turn, and
/// neighbours of one category do not follow each other.
const DAILY_STEP: usize = 11;

/// The article shown large at the top on `today`.
fn topic_of_the_day(today: NaiveDate) -> &'static LearnSubject {
    let all: Vec<_> = offered().collect();
    all[today.num_days_from_ce() as usize * DAILY_STEP % all.len()]
}

/// How many short infos take turns on one day.
const DAILY_INFOS: usize = 5;

/// The short infos for `today`: a random pick that stays the same all day,
/// each from another article and none from the one shown large. Empty in
/// languages that have no infos yet.
fn infos_of_the_day(
    today: NaiveDate,
    locale: &str,
) -> Vec<(&'static LearnSubject, &'static DailyInfo)> {
    let topic = topic_of_the_day(today);
    let mut left: Vec<_> = offered()
        .filter(|s| s.id != topic.id)
        .filter_map(|s| Some((s, &s.locales.get(locale)?.daily)))
        .filter(|(_, infos)| !infos.is_empty())
        .collect();
    // SplitMix64, started with the date.
    let mut state = today.num_days_from_ce() as u64;
    let mut random = |below: usize| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % below as u64) as usize
    };
    let mut picked = Vec::with_capacity(DAILY_INFOS);
    while picked.len() < DAILY_INFOS && !left.is_empty() {
        let (subject, infos) = left.swap_remove(random(left.len()));
        picked.push((subject, &infos[random(infos.len())]));
    }
    picked
}

/// Lower case without accents, so that "regelmassig" finds "regelmäßig".
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ä' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ı' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'ö' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ğ' => out.push('g'),
            'ş' => out.push('s'),
            'ё' => out.push('е'),
            'ß' => out.push_str("ss"),
            'œ' => out.push_str("oe"),
            '’' => out.push('\''),
            // The dot that lower-casing splits off the Turkish İ.
            '\u{307}' | '\u{ad}' => {}
            c => out.push(c),
        }
    }
    out
}

/// A found article and, if the words are in one of its chapters, which one.
#[derive(Debug, Clone, Copy)]
struct SearchHit {
    subject: &'static LearnSubject,
    chapter: Option<usize>,
}

/// Articles that contain every word of `query`: first those with the words in
/// the title, then in category or headings, then anywhere in the text.
fn search(query: &str, locale: &str) -> Vec<SearchHit> {
    let query = fold(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let all_in = |text: &str| words.iter().all(|w| text.contains(w));
    let mut hits: Vec<(u8, SearchHit)> = Vec::new();
    for cat in &CATEGORIES {
        for subject in subjects().iter().filter(|s| s.category == cat) {
            let content = localized(subject, locale);
            let title = fold(&content.title);
            let headings: Vec<String> = content.sections.iter().map(|s| fold(&s.heading)).collect();
            let head = format!("{title} {} {}", fold(&t(locale, cat.title_key)), headings.join(" "));
            let bodies: Vec<String> = content
                .sections
                .iter()
                .zip(&headings)
                .map(|(s, h)| {
                    format!("{h} {} {}", fold(&s.paragraphs.join(" ")), fold(&s.bullets.join(" ")))
                })
                .collect();
            let rest = fold(&format!("{} {}", content.summary, content.key_points.join(" ")));
            let rank = if all_in(&title) {
                0
            } else if all_in(&head) {
                1
            } else if all_in(&format!("{head} {rest} {}", bodies.join(" "))) {
                2
            } else {
                continue;
            };
            let chapter = if rank == 0 {
                None
            } else {
                headings.iter().position(|h| all_in(h)).or_else(|| bodies.iter().position(|b| all_in(b)))
            };
            hits.push((rank, SearchHit { subject, chapter }));
        }
    }
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter().map(|(_, hit)| hit).collect()
}

/// Localized content with graceful fallback to English.
pub fn localized<'a>(subject: &'a LearnSubject, locale: &str) -> &'a LocalizedContent {
    let short = locale.split(['-', '_']).next().unwrap_or(locale);
    subject
        .locales
        .get(locale)
        .or_else(|| subject.locales.get(short))
        .or_else(|| subject.locales.get("en"))
        .unwrap_or_else(|| panic!("Learn subject {} has no 'en' content", subject.id))
}

/// Learn tab: search, topic and info of the day, category carousels.
#[component]
pub fn LearnScreen(
    today: NaiveDate,
    locale: String,
    /// Which info of which day was on show last.
    daily_shown: Signal<(NaiveDate, usize)>,
    on_settings: Callback<()>,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    // Only kept while the tab is open; searches are never stored.
    let mut query = use_signal(String::new);
    let searching = !query.read().trim().is_empty();
    rsx! {
        div { class: "an learn-tints", "data-testid": "learn-screen",
            PageHeader {
                title: t(&locale, "nav.learn"),
                subtitle: t(&locale, "learn.subtitle"),
                settings_label: t(&locale, "menu.settings"),
                on_settings: on_settings,
            }

            div { class: "learn-search", role: "search",
                ProtoIconSvg { icon: ProtoIcon::Search }
                TextField {
                    r#type: "text",
                    "data-testid": "learn-search",
                    aria_label: "{t(&locale, \"learn.search.label\")}",
                    placeholder: "{t(&locale, \"learn.search.label\")}",
                    "enterkeyhint": "search",
                    autocomplete: "off",
                    text: query,
                    on_type: move |typed| query.set(typed),
                    onkeydown: move |ev: KeyboardEvent| {
                        if ev.key() == Key::Escape {
                            query.set(String::new());
                        }
                    },
                }
                if searching {
                    button {
                        "data-testid": "learn-search-clear",
                        aria_label: "{t(&locale, \"learn.search.clear\")}",
                        onclick: move |_| {
                            query.set(String::new());
                            let _ = dioxus::document::eval(
                                "document.querySelector('.learn-search input')?.focus()",
                            );
                        },
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }
            }

            if searching {
                SearchResults { query: query(), locale: locale.clone(), on_open_story: on_open_story }
            } else {
                TopicOfTheDay { today: today, locale: locale.clone(), on_open_story: on_open_story }
                // Starts afresh when the day changes while the page is open.
                for day in [today] {
                    InfosOfTheDay {
                        key: "{day}",
                        today: day,
                        locale: locale.clone(),
                        shown: daily_shown,
                        on_open_story: on_open_story,
                    }
                }
                Carousels { locale: locale.clone(), on_open_story: on_open_story }
            }
        }
    }
}

#[component]
fn SearchResults(query: String, locale: String, on_open_story: Callback<ArticleLink>) -> Element {
    let hits = search(&query, &locale);
    rsx! {
        div { "data-testid": "learn-results", role: "status",
            if hits.is_empty() {
                div { class: "card",
                    p { class: "mu", style: "margin:0;",
                        {t(&locale, "learn.search.none").replace("{query}", query.trim())}
                    }
                }
            }
        }
        for hit in hits {
            {
                let subject = hit.subject;
                let content = localized(subject, &locale);
                rsx! {
                    button {
                        key: "{subject.id}",
                        class: "article-next learn-hit",
                        "data-testid": "learn-hit-{subject.id}",
                        style: "--c:var(--{subject.color});",
                        onclick: move |_| on_open_story.call(ArticleLink::new(subject, hit.chapter)),
                        Illustration { art: subject.art, class: "article-next-art" }
                        span { class: "article-next-text",
                            span { class: "mu", "{t(&locale, subject.category.title_key)}" }
                            span { class: "h", "{content.title}" }
                            if let Some(chapter) = hit.chapter {
                                span { class: "mu", "{content.sections[chapter].heading}" }
                            }
                        }
                        ProtoIconSvg { icon: ProtoIcon::Next }
                    }
                }
            }
        }
    }
}

/// The large article, another one every day.
#[component]
fn TopicOfTheDay(today: NaiveDate, locale: String, on_open_story: Callback<ArticleLink>) -> Element {
    let hero = topic_of_the_day(today);
    rsx! {
        button {
            class: "hero",
            "data-testid": "learn-hero",
            onclick: move |_| on_open_story.call(ArticleLink::new(hero, None)),
            Illustration { art: hero.art, class: "hero-art" }
            span { class: "hero-text",
                span { class: "hero-kicker", "{t(&locale, \"learn.hero.kicker\")}" }
                span { class: "h", "{localized(hero, &locale).title}" }
                span { class: "hero-cta",
                    {t(&locale, "learn.hero.read_sections")
                        .replace("{n}", &localized(hero, &locale).sections.len().to_string())}
                }
            }
        }
    }
}

/// Turns the infos of the day and reports the one on show. After the last
/// comes a copy of the first, so that they go round without running back. They
/// wait while someone touches them or is on them with the keyboard, while an article lies above, and
/// for good when motion is unwanted.
const DAILY_SCRIPT: &str = r#"
const START = __START__, COUNT = __COUNT__, STAY = 10000;
const track = document.querySelector('.daily-track');
if (!track) return;
const step = () => track.children[1].offsetLeft - track.children[0].offsetLeft;
const at = () => Math.round(track.scrollLeft / step());
track.scrollLeft = START * step();
let shown = START, touched = 0, settle;
track.addEventListener('scroll', () => {
  const now = at() % COUNT;
  if (now !== shown) { shown = now; touched = Date.now(); dioxus.send(now); }
  clearTimeout(settle);
  settle = setTimeout(() => { if (at() >= COUNT) track.scrollLeft = 0; }, 160);
}, { passive: true });
for (const kind of ['pointerdown', 'touchmove', 'wheel', 'keydown'])
  track.addEventListener(kind, () => { touched = Date.now(); }, { passive: true });
touched = Date.now();
while (track.isConnected) {
  await new Promise((r) => setTimeout(r, 500));
  if (document.hidden || document.querySelector('.article, .animations-paused')
    || track.querySelector(':focus-visible') || matchMedia('(prefers-reduced-motion: reduce)').matches) {
    touched = Date.now();
  } else if (Date.now() - touched >= STAY) {
    touched = Date.now();
    track.scrollTo({ left: (at() + 1) * step(), behavior: 'smooth' });
  }
}
"#;

/// Five short infos a day that take turns and can be swiped.
#[component]
fn InfosOfTheDay(
    today: NaiveDate,
    locale: String,
    shown: Signal<(NaiveDate, usize)>,
    on_open_story: Callback<ArticleLink>,
) -> Element {
    let mut shown = shown;
    let infos = infos_of_the_day(today, &locale);
    let count = infos.len();
    let current = match shown() {
        (day, i) if day == today && i < count => i,
        _ => 0,
    };
    use_effect(move || {
        if count < 2 {
            return;
        }
        let start = match *shown.peek() {
            (day, i) if day == today && i < count => i,
            _ => 0,
        };
        let mut turns = dioxus::document::eval(
            &DAILY_SCRIPT
                .replace("__START__", &start.to_string())
                .replace("__COUNT__", &count.to_string()),
        );
        spawn(async move {
            while let Ok(i) = turns.recv::<usize>().await {
                shown.set((today, i));
            }
        });
    });
    if infos.is_empty() {
        return rsx! {};
    }
    let title = t(&locale, "learn.daily.title");
    rsx! {
        section { class: "card learn-daily", "data-testid": "learn-daily", aria_label: "{title}",
            div { class: "learn-daily-head",
                span { "{title}" }
                span { class: "learn-daily-dots", aria_hidden: "true",
                    for i in 0..count {
                        i { key: "{i}", class: if i == current { "on" } }
                    }
                }
            }
            div { class: "daily-track",
                for (i, (subject, info)) in infos.iter().copied().chain(infos.first().copied()).enumerate() {
                    button {
                        key: "{i}",
                        "data-testid": "learn-daily-{i}",
                        // The copy of the first one is only there to be seen.
                        aria_hidden: if i == count { "true" },
                        tabindex: if i == count { "-1" },
                        onclick: move |_| on_open_story.call(ArticleLink::new(subject, Some(info.section))),
                        Illustration { art: subject.section_art[info.section], class: "learn-daily-art" }
                        span { "{info.text}" }
                    }
                }
            }
        }
    }
}

#[component]
fn Carousels(locale: String, on_open_story: Callback<ArticleLink>) -> Element {
    rsx! {
            for cat in &CATEGORIES {
                section { key: "{cat.id}", aria_label: "{t(&locale, cat.title_key)}",
                    h2 { class: "h learn-cat",
                        Illustration { art: cat.icon, class: "learn-cat-icon" }
                        "{t(&locale, cat.title_key)}"
                    }
                    div { class: "car",
                        for subject in subjects().iter().filter(|s| s.category == cat) {
                            button {
                                key: "{subject.id}",
                                "data-testid": "learn-card-{subject.id}",
                                style: "--c:var(--{subject.color});",
                                onclick: move |_| on_open_story.call(ArticleLink::new(subject, None)),
                                Illustration { art: subject.art, class: "car-art" }
                                span { class: "car-title", "{localized(subject, &locale).title}" }
                            }
                        }
                    }
                }
            }
    }
}

/// Scroll to a section and move the focus along, so screen readers and the
/// keyboard continue there.
fn jump_to_section(index: usize, smooth: bool) {
    let _ = dioxus::document::eval(&format!(
        r#"(function(){{
  // After the article itself has taken the focus on opening.
  setTimeout(function () {{
  var h = document.getElementById('learn-section-{index}');
  if (!h) return;
  var calm = !{smooth} || document.querySelector('.app-shell.animations-paused') || matchMedia('(prefers-reduced-motion: reduce)').matches;
  h.focus({{ preventScroll: true }});
  h.closest('.article-section').scrollIntoView({{ block: 'start', behavior: calm ? 'auto' : 'smooth' }});
  }}, 0);
}})()"#
    ));
}

/// Full-screen reader for an opened Learn subject. It lies over the Learn tab,
/// which keeps its place for the way back.
#[component]
pub fn StoryViewer(
    article: ArticleLink,
    locale: String,
    on_open: Callback<ArticleLink>,
    on_close: Callback<()>,
) -> Element {
    // Also runs when "Read next" swaps the article in place.
    use_effect(use_reactive!(|article| {
        let _ = dioxus::document::eval(
            "var a = document.querySelector('.article'); if (a) a.scrollTop = 0;",
        );
        crate::focus::open_dialog("[data-testid=\"story-viewer\"]");
        if let Some(chapter) = article.chapter {
            jump_to_section(chapter, false);
        }
    }));

    let Some(subject) = find_subject(&article.id) else {
        return rsx! {};
    };
    let content = localized(subject, &locale);
    let next = next_subject(subject);

    rsx! {
        div {
            class: "full article learn-tints",
            "data-testid": "story-viewer",
            role: "dialog",
            aria_modal: true,
            aria_label: "{content.title}",
            tabindex: "-1",
            style: "--c:var(--{subject.color});",
            onkeydown: move |ev: KeyboardEvent| {
                if ev.key() == Key::Escape {
                    ev.stop_propagation();
                    on_close.call(());
                }
            },

            div { class: "article-bar",
                div { class: "article-bar-inner",
                    Illustration { art: subject.category.icon, class: "learn-cat-icon" }
                    span { class: "article-cat", "{t(&locale, subject.category.title_key)}" }
                    button {
                        class: "article-close",
                        "data-testid": "story-close",
                        aria_label: "{t(&locale, \"a11y.close\")}",
                        onclick: move |_| on_close.call(()),
                        ProtoIconSvg { icon: ProtoIcon::X }
                    }
                }
                div { class: "article-progress", aria_hidden: "true" }
            }

            article { class: "article-body", "data-testid": "story-body",
                Illustration { art: subject.art, class: "article-scene" }
                h1 { class: "hi", "{content.title}" }
                p { class: "article-summary", "{content.summary}" }

                nav { class: "card article-toc", aria_label: "{t(&locale, \"learn.article.contents\")}",
                    div { class: "h", "{t(&locale, \"learn.article.contents\")}" }
                    ol {
                        for (i, (section, art)) in content.sections.iter().zip(&subject.section_art).enumerate() {
                            li { key: "{i}",
                                button {
                                    "data-testid": "learn-toc-{i}",
                                    onclick: move |_| jump_to_section(i, true),
                                    Illustration { art: *art, class: "article-toc-art" }
                                    span { "{section.heading}" }
                                }
                            }
                        }
                    }
                }

                for (i, (section, art)) in content.sections.iter().zip(&subject.section_art).enumerate() {
                    section { key: "{i}", class: "card article-section",
                        div { class: "article-head",
                            Illustration { art: *art, class: "article-spot" }
                            h2 { id: "learn-section-{i}", class: "h", tabindex: "-1", "{section.heading}" }
                        }
                        for (k, paragraph) in section.paragraphs.iter().enumerate() {
                            p { key: "{k}", "{paragraph}" }
                        }
                        if !section.bullets.is_empty() {
                            ul {
                                for (k, bullet) in section.bullets.iter().enumerate() {
                                    li { key: "{k}", "{bullet}" }
                                }
                            }
                        }
                    }
                }

                if !content.key_points.is_empty() {
                    section { class: "article-points",
                        h2 { class: "h", "{t(&locale, \"learn.article.key_points\")}" }
                        ul {
                            for (k, point) in content.key_points.iter().enumerate() {
                                li { key: "{k}", "{point}" }
                            }
                        }
                    }
                }

                if let Some(key) = subject.disclaimer.text_key() {
                    p { class: "article-disc", "{t(&locale, key)}" }
                }

                if let Some(next) = next {
                    button {
                        class: "article-next",
                        "data-testid": "story-next",
                        style: "--c:var(--{next.color});",
                        onclick: move |_| on_open.call(ArticleLink::new(next, None)),
                        Illustration { art: next.art, class: "article-next-art" }
                        span { class: "article-next-text",
                            span { class: "mu", "{t(&locale, \"learn.article.next\")}" }
                            span { class: "h", "{localized(next, &locale).title}" }
                        }
                        ProtoIconSvg { icon: ProtoIcon::Next }
                    }
                }
                button {
                    class: "btn-proto",
                    "data-testid": "story-close-bottom",
                    onclick: move |_| on_close.call(()),
                    "{t(&locale, \"nav.close\")}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_subject_has_complete_content_in_all_languages() {
        let all = subjects();
        assert!(all.len() >= 29, "expected at least 29 subjects, got {}", all.len());
        for subject in all {
            let en = subject
                .locales
                .get("en")
                .unwrap_or_else(|| panic!("{}: missing en", subject.id));
            for info in crate::i18n::SUPPORTED_LOCALES {
                let loc = info.code;
                let content = subject
                    .locales
                    .get(loc)
                    .unwrap_or_else(|| panic!("{}: missing {loc}", subject.id));
                assert!(!content.title.trim().is_empty(), "{}: empty {loc} title", subject.id);
                assert!(!content.summary.trim().is_empty(), "{}: empty {loc} summary", subject.id);
                assert!(content.sections.len() >= 4, "{}: too few {loc} sections", subject.id);
                assert!(content.key_points.len() >= 3, "{}: too few {loc} key points", subject.id);
                assert_eq!(
                    content.sections.len(),
                    en.sections.len(),
                    "{} {loc}: section count differs from en",
                    subject.id
                );
                assert_eq!(
                    content.key_points.len(),
                    en.key_points.len(),
                    "{} {loc}: key_points count differs from en",
                    subject.id
                );
                for (i, (section, en_sec)) in content.sections.iter().zip(&en.sections).enumerate() {
                    assert!(!section.heading.trim().is_empty(), "{} {loc} s{i}: empty heading", subject.id);
                    assert!(!section.paragraphs.is_empty(), "{} {loc} s{i}: empty paragraphs", subject.id);
                    assert_eq!(
                        section.paragraphs.len(),
                        en_sec.paragraphs.len(),
                        "{} {loc} s{i}: paragraph count differs from en",
                        subject.id
                    );
                    assert_eq!(
                        section.bullets.len(),
                        en_sec.bullets.len(),
                        "{} {loc} s{i}: bullet count differs from en",
                        subject.id
                    );
                    for p in &section.paragraphs {
                        assert!(!p.trim().is_empty(), "{} {loc} s{i}: empty paragraph", subject.id);
                    }
                    for b in &section.bullets {
                        assert!(!b.trim().is_empty(), "{} {loc} s{i}: empty bullet", subject.id);
                    }
                }
                for kp in &content.key_points {
                    assert!(!kp.trim().is_empty(), "{} {loc}: empty key point", subject.id);
                }
            }
        }
    }

    #[test]
    fn every_subject_has_its_own_scene_and_every_section_a_spot() {
        let mut scenes = HashSet::new();
        for subject in subjects() {
            let id = &subject.id;
            assert!(subject.art.file().starts_with("illustrations/scene-"), "{id}");
            assert!(scenes.insert(subject.art), "{id} shares its scene");
            for (loc, content) in &subject.locales {
                assert_eq!(subject.section_art.len(), content.sections.len(), "{id} {loc}");
            }
            let spots: HashSet<_> = subject.section_art.iter().collect();
            assert_eq!(spots.len(), subject.section_art.len(), "{id} repeats a picture");
            for art in &subject.section_art {
                assert!(art.file().starts_with("illustrations/spot-"), "{id}: {}", art.file());
            }
        }
    }

    #[test]
    fn no_picture_and_no_category_is_left_unused() {
        let used: HashSet<Art> = subjects()
            .iter()
            .flat_map(|s| s.section_art.iter().copied().chain([s.art]))
            .collect();
        for art in Art::ALL.iter().filter(|a| {
            a.file().starts_with("illustrations/scene-")
                || a.file().starts_with("illustrations/spot-")
        }) {
            assert!(used.contains(art), "{} is not shown anywhere", art.file());
        }
        for cat in &CATEGORIES {
            assert!(subjects().iter().any(|s| s.category == cat), "{} is empty", cat.id);
        }
    }

    #[test]
    fn read_next_leads_through_all_offered_subjects_and_back() {
        let first = &subjects()[0];
        let mut seen = HashSet::new();
        let mut current = first;
        while seen.insert(current.id.as_str()) {
            current = next_subject(current).expect("offered articles go on");
        }
        assert_eq!(seen.len(), offered().count());
        assert_eq!(current.id, first.id);
    }

    /// Texts that touch pregnancy must carry the note that calendar methods
    /// are not reliable contraception.
    #[test]
    fn fertility_and_contraception_subjects_carry_the_fertility_note() {
        for id in [
            "b02-fertile-window",
            "b03-tracking-fertility",
            "b04-trying-to-conceive",
            "b05-fertility-awareness",
            "d02-sex-cycle-pleasure",
            "d03-contraception",
        ] {
            let subject = find_subject(id).unwrap_or_else(|| panic!("{id} is missing"));
            assert_eq!(subject.disclaimer, DisclaimerTier::FertilityOrSexualHealth, "{id}");
        }
    }

    #[test]
    fn every_offered_article_is_topic_of_the_day_in_turn_and_differs_from_the_info() {
        let first = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let n = offered().count();
        let days: Vec<_> = (0..n as i64).map(|i| first + chrono::Duration::days(i)).collect();
        let topics: HashSet<_> = days.iter().map(|d| &topic_of_the_day(*d).id).collect();
        assert_eq!(topics.len(), n);
        for pair in days.windows(2) {
            let [a, b] = [topic_of_the_day(pair[0]), topic_of_the_day(pair[1])];
            assert_ne!(a.category, b.category, "{} then {}", a.id, b.id);
        }
        for d in days {
            for loc in ["de", "en"] {
                let infos = infos_of_the_day(d, loc);
                let mut ids: HashSet<_> = infos.iter().map(|(s, _)| &s.id).collect();
                assert_eq!(ids.len(), DAILY_INFOS, "five different articles");
                assert!(ids.insert(&topic_of_the_day(d).id), "and not the large one");
            }
            let chapters = |loc| -> Vec<_> {
                infos_of_the_day(d, loc).iter().map(|(s, i)| (&s.id, i.section)).collect()
            };
            assert_eq!(chapters("de"), chapters("en"), "the same all day, in any language");
        }
        let next = first + chrono::Duration::days(1);
        let texts = |d| infos_of_the_day(d, "de").iter().map(|(_, i)| &i.text).collect::<Vec<_>>();
        assert_ne!(texts(first), texts(next));
    }

    /// Nobody should meet these topics by chance, least of all after a loss.
    #[test]
    fn abortion_and_pregnancy_are_only_read_by_choice() {
        for id in ["c05-abortion", "c06-pregnancy"] {
            let article = find_subject(id).expect("the article is bundled");
            assert!(article.quiet && next_subject(article).is_none());
            let first = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
            for d in 0..400 {
                let day = first + chrono::Duration::days(d);
                assert_ne!(topic_of_the_day(day).id, article.id);
                assert!(infos_of_the_day(day, "de").iter().all(|(s, _)| s.id != article.id));
            }
        }
    }

    #[test]
    fn daily_infos_match_in_german_and_english() {
        for subject in subjects() {
            let [de, en] = ["de", "en"].map(|l| &subject.locales[l].daily);
            if subject.quiet {
                assert!(de.is_empty() && en.is_empty(), "{} is never info of the day", subject.id);
                continue;
            }
            assert_eq!(de.len(), 3, "{}", subject.id);
            let chapters = |infos: &[DailyInfo]| infos.iter().map(|i| i.section).collect::<Vec<_>>();
            assert_eq!(chapters(de), chapters(en), "{}", subject.id);
            for info in de.iter().chain(en) {
                assert!(info.section < subject.section_art.len(), "{}", subject.id);
                assert!((20..=160).contains(&info.text.chars().count()), "{}", info.text);
            }
        }
    }

    #[test]
    fn search_finds_titles_first_and_ignores_case_and_accents() {
        let ids = |q: &str, l: &str| -> Vec<&str> {
            search(q, l).iter().map(|h| h.subject.id.as_str()).collect()
        };
        assert_eq!(ids("EISPRUNG", "de")[0], "b01-what-is-ovulation");
        assert_eq!(ids("unregelmassige zyklen", "de")[0], "c03-irregular-cycles");
        assert_eq!(ids("privacy", "en")[0], "f01-your-data-privacy");
        assert!(ids("  ", "de").is_empty());
        assert!(ids("eisprung xyzzy", "de").is_empty());
        for info in crate::i18n::SUPPORTED_LOCALES {
            for subject in subjects() {
                let title = &localized(subject, info.code).title;
                assert_eq!(ids(&title.to_uppercase(), info.code)[0], subject.id, "{title}");
            }
        }
    }

    #[test]
    fn localized_falls_back_to_english_for_unknown_locales() {
        let subject = &subjects()[0];
        assert_eq!(localized(subject, "xx").title, subject.locales["en"].title);
        assert_eq!(localized(subject, "de-DE").title, subject.locales["de"].title);
        for info in crate::i18n::SUPPORTED_LOCALES {
            assert_eq!(
                localized(subject, info.code).title,
                subject.locales[info.code].title
            );
        }
    }
}
