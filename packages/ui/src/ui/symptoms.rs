//! Everything logged under "Symptoms": the tiles in the daily entry, and the name
//! and icon of each entry, also for Insights.

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::model::{DayLog, Flow};
use menstrual_core::patterns::repeated_vomiting;
use menstrual_core::purpose::{Aim, Purpose};
use menstrual_core::symptom::{tiles, Group, Severity, Symptom};

use crate::i18n::t;
use crate::ui::art::{Art, Illustration};
use crate::ui::contacts::CallButtons;
use crate::ui::pregnancy::BleedingText;

fn group_name(locale: &str, group: Group) -> String {
    match group {
        Group::PregnancyTest => t(locale, "conceive.test"),
        _ => t(locale, &format!("group.{}", group.id())),
    }
}

/// Name on the tile of its group, where a positive test is just "Positive".
fn chip_name(locale: &str, symptom: Symptom) -> String {
    match symptom {
        Symptom::OvulationPositive | Symptom::PregnancyPositive => t(locale, "test.positive"),
        Symptom::OvulationNegative | Symptom::PregnancyNegative => t(locale, "test.negative"),
        Symptom::PregnancyFaint => t(locale, "test.faint"),
        _ => t(locale, &format!("item.{}", symptom.id())),
    }
}

/// Name where the group is not around it.
pub(crate) fn symptom_name(locale: &str, symptom: Symptom) -> String {
    match symptom {
        Symptom::Breasts => t(locale, "symptom.breasts"),
        Symptom::Cravings => t(locale, "symptom.cravings"),
        Symptom::ItchyBreasts | Symptom::LeakingBreasts => {
            format!("{}: {}", group_name(locale, Group::Breasts), chip_name(locale, symptom))
        }
        _ => match Group::ALL.iter().find(|group| group.base() == Some(symptom)) {
            Some(group) => group_name(locale, *group),
            None => chip_name(locale, symptom),
        },
    }
}

fn group_art(group: Group) -> Art {
    match group {
        Group::Bleeding => Art::FlowDrop,
        Group::Contraception => Art::SymContraception,
        Group::Sex => Art::SymSex,
        Group::OvulationTest => Art::SymTestsOvulation,
        Group::PregnancyTest => Art::SymTestsPregnancy,
        Group::OvulationPain => Art::SymCrampsOvulation,
        Group::Nausea => Art::SymNausea,
        Group::Baby => Art::SymBaby,
        Group::Pains => Art::SymPains,
        Group::Swelling => Art::SymSwelling,
        Group::Cramps => Art::SymCramps,
        Group::Headache => Art::SymHeadache,
        Group::Fatigue => Art::SymFatigue,
        Group::Digestion => Art::SymDigestion,
        Group::Breasts => Art::SymBreasts,
        Group::Skin => Art::SymSkin,
        Group::Cravings => Art::SymCravings,
        Group::Discharge => Art::SymDischarge,
        Group::Libido => Art::SymLibido,
        Group::Feelings => Art::SymMoodSwings,
    }
}

pub(crate) fn symptom_art(symptom: Symptom) -> Art {
    match symptom {
        Symptom::Cramps => Art::SymCramps,
        Symptom::OvulationPain => Art::SymCrampsOvulation,
        Symptom::Pains => Art::SymPains,
        Symptom::Headache => Art::SymHeadache,
        Symptom::Fatigue => Art::SymFatigue,
        Symptom::Digestion => Art::SymDigestion,
        Symptom::Nausea => Art::SymNausea,
        Symptom::Breasts => Art::SymBreasts,
        Symptom::Skin => Art::SymSkin,
        Symptom::Cravings => Art::SymCravings,
        Symptom::Swelling => Art::SymSwelling,
        Symptom::Sex => Art::SymSex,
        Symptom::PelvicCramps => Art::SymCrampsPelvic,
        Symptom::LowerBackPain => Art::SymCrampsBack,
        Symptom::LegAche => Art::SymCrampsLeg,
        Symptom::OvulationPainLeft => Art::SymOvulationLeft,
        Symptom::OvulationPainRight => Art::SymOvulationRight,
        Symptom::RoundLigamentPain => Art::SymPainsLigament,
        Symptom::PelvicPressure => Art::SymPainsPressure,
        Symptom::PracticeContractions => Art::SymPainsPractice,
        Symptom::LegCramps => Art::SymSwellingLegCramps,
        Symptom::TensionHeadache => Art::SymHeadacheTension,
        Symptom::Migraine => Art::SymHeadacheMigraine,
        Symptom::Dizziness => Art::SymHeadacheDizzy,
        Symptom::BrainFog => Art::SymHeadacheFog,
        Symptom::LowEnergy => Art::SymFatigueLow,
        Symptom::Exhausted => Art::SymFatigueExhausted,
        Symptom::PoorSleep => Art::SymFatigueSleep,
        Symptom::VividDreams => Art::SymFatigueDreams,
        Symptom::HotFlashes => Art::SymHeadacheHot,
        Symptom::ShortBreath => Art::SymFatigueBreath,
        Symptom::Bloating => Art::SymBloating,
        Symptom::Gas => Art::SymDigestionGas,
        Symptom::Constipation => Art::SymDigestionConstipation,
        Symptom::Diarrhea => Art::SymDigestionDiarrhea,
        Symptom::Heartburn => Art::SymDigestionHeartburn,
        Symptom::Vomiting => Art::SymNauseaVomiting,
        Symptom::FoodAversion => Art::SymNauseaAversion,
        Symptom::BreastSoreness => Art::SymBreastsSore,
        Symptom::BreastSwelling => Art::SymBreastsSwelling,
        Symptom::SensitiveNipples => Art::SymBreastsNipples,
        Symptom::LeakingBreasts => Art::SymBreastsLeaking,
        Symptom::HeavyBreasts => Art::SymBreastsHeavy,
        Symptom::ItchyBreasts => Art::SymBreastsItchy,
        Symptom::Acne => Art::SymAcne,
        Symptom::OilySkin => Art::SymSkinOily,
        Symptom::DrySkin => Art::SymSkinDry,
        Symptom::HairChanges => Art::SymSkinHair,
        Symptom::CravingSweet => Art::SymCravingsSweet,
        Symptom::CravingSalty => Art::SymCravingsSalty,
        Symptom::CravingCarbs => Art::SymCravingsCarbs,
        Symptom::CravingSour => Art::SymCravingsSour,
        Symptom::CravingOther => Art::SymCravingsOther,
        Symptom::NoAppetite => Art::SymCravingsNone,
        Symptom::MucusDry => Art::SymDischargeDry,
        Symptom::MucusSticky => Art::SymDischargeSticky,
        Symptom::MucusCreamy => Art::SymDischargeCreamy,
        Symptom::MucusWatery => Art::SymDischargeWatery,
        Symptom::MucusStretchy => Art::SymDischargeStretchy,
        Symptom::DischargeMilky => Art::SymDischargeNormal,
        Symptom::DischargeMore => Art::SymDischargeMore,
        Symptom::DischargeLeaking => Art::SymDischargeLeaking,
        Symptom::LibidoHigh => Art::SymLibidoHigh,
        Symptom::LibidoLow => Art::SymLibidoLow,
        Symptom::VaginalDryness => Art::SymLibidoDryness,
        Symptom::Calm => Art::SymFeelingsCalm,
        Symptom::Hopeful => Art::SymFeelingsHopeful,
        Symptom::Sensitive => Art::SymFeelingsSensitive,
        Symptom::Irritable => Art::SymFeelingsIrritable,
        Symptom::Anxious => Art::SymFeelingsAnxious,
        Symptom::MoodSwings => Art::SymFeelingsSwings,
        Symptom::PillOnTime => Art::SymContraceptionTaken,
        Symptom::PillLate => Art::SymContraceptionLate,
        Symptom::PillMissed => Art::SymContraceptionMissed,
        Symptom::PatchChanged => Art::SymContraceptionChanged,
        Symptom::SexProtected => Art::SymSexProtected,
        Symptom::SexUnprotected => Art::SymSexUnprotected,
        Symptom::SexWithdrawal => Art::SymSexWithdrawal,
        Symptom::EmergencyContraception => Art::SymSexEmergency,
        Symptom::Insemination => Art::SymSexInsemination,
        Symptom::OvulationPositive => Art::SymTestsOvulationPositive,
        Symptom::OvulationNegative => Art::SymTestsOvulationNegative,
        Symptom::PregnancyPositive => Art::SymTestsPregnancyPositive,
        Symptom::PregnancyNegative => Art::SymTestsPregnancyNegative,
        Symptom::PregnancyFaint => Art::SymTestsPregnancyFaint,
        Symptom::SwollenFeet => Art::SymSwellingFeet,
        Symptom::SwollenHands => Art::SymSwellingHands,
        Symptom::SwollenFace => Art::SymSwellingFace,
        Symptom::BabyMoves => Art::SymBabyMoves,
        Symptom::BabyHiccups => Art::SymBabyHiccups,
        Symptom::BabyMovesLess => Art::SymBabyLess,
        Symptom::ClotsSmall => Art::SymClotsSmall,
        Symptom::ClotsLarge => Art::SymClotsLarge,
        Symptom::ClotsAny => Art::SymClots,
    }
}

fn severity_art(severity: Severity) -> Art {
    match severity {
        Severity::Mild => Art::SymSeverityMild,
        Severity::Moderate => Art::SymSeverityModerate,
        Severity::Severe => Art::SymSeveritySevere,
    }
}

/// So many days back a note that asks to act at once still helps.
const URGENT_DAYS: i64 = 7;

/// Something to know about what was just entered, next to one of the tiles.
struct Note {
    key: &'static str,
    at: &'static [Group],
    urgent: bool,
}

fn notes(log: &DayLog, history: &[DayLog], purpose: Purpose, today: NaiveDate) -> Vec<Note> {
    let mut found = Vec::new();
    let mut add = |key, at, urgent| found.push(Note { key, at, urgent });
    if (today - log.date).num_days() <= URGENT_DAYS {
        if purpose == Purpose::Pregnant {
            if log.has(Symptom::BabyMovesLess) {
                add("pregnant_less_movement", &[Group::Baby][..], true);
            }
            if log.has(Symptom::DischargeLeaking) {
                add("pregnant_leaking_fluid", &[Group::Discharge], true);
            }
            if log.has_any(&[Symptom::SwollenHands, Symptom::SwollenFace])
                && log.counted().contains(&Symptom::Headache)
            {
                add("pregnant_swelling_headache", &[Group::Swelling, Group::Headache], true);
            }
            let days: Vec<DayLog> =
                history.iter().filter(|l| l.date != log.date).chain([log]).cloned().collect();
            if log.has(Symptom::Vomiting) && repeated_vomiting(&days, log.date) {
                add("pregnant_vomiting", &[Group::Nausea], true);
            }
        } else if log.has(Symptom::SexUnprotected) && log.has_any(&[Symptom::PillLate, Symptom::PillMissed]) {
            add("missed_pill_unprotected", &[Group::Contraception, Group::Sex], true);
        }
    }
    if log.has(Symptom::PregnancyPositive) {
        add("positive_pregnancy_test", &[Group::PregnancyTest], false);
    }
    found
}

#[component]
fn LogNote(locale: String, id: &'static str, urgent: bool) -> Element {
    let text = |part: &str| t(&locale, &format!("note.{id}.{part}"));
    let (title, body) = (text("title"), text("body"));
    rsx! {
        div { class: "log-note", role: "status", "data-urgent": urgent, "data-testid": "log-note-{id}",
            b { "{title}" }
            p { "{body}" }
            if urgent {
                CallButtons { locale: locale.clone() }
            }
        }
    }
}

/// Clots below the bleeding, asked for only from a moderate flow on.
#[component]
pub fn ClotChips(locale: String, draft: Signal<Option<DayLog>>, on_edit: Callback<()>) -> Element {
    let mut draft = draft;
    let Some(log) = draft() else { return rsx! {} };
    let offered = [Symptom::ClotsSmall, Symptom::ClotsLarge]
        .into_iter()
        .filter(|_| log.flow.may_have_clots())
        .chain(log.has(Symptom::ClotsAny).then_some(Symptom::ClotsAny));
    let offered: Vec<Symptom> = offered.collect();
    if offered.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "chips log-clots", role: "group", aria_label: t(&locale, "group.clots"),
            for symptom in offered {
                button {
                    key: "{symptom.id()}",
                    "data-testid": "log-{symptom.id()}",
                    aria_pressed: log.has(symptom),
                    onclick: move |_| {
                        on_edit.call(());
                        if let Some(log) = draft.write().as_mut() {
                            log.toggle(symptom);
                        }
                    },
                    Illustration { art: symptom_art(symptom), class: "sym-art" }
                    "{chip_name(&locale, symptom)}"
                }
            }
        }
        if log.has(Symptom::ClotsLarge) {
            p { class: "mu log-hint", "{t(&locale, \"log.clots_large_hint\")}" }
        }
    }
}

/// The purpose whose tiles a day gets, and the week of pregnancy. Days before a
/// pregnancy are entered like any other cycle.
pub(crate) fn purpose_on(aim: &Aim, date: NaiveDate) -> (Purpose, Option<u32>) {
    match (aim.purpose, aim.pregnant()) {
        (_, Some(pregnancy)) if date >= pregnancy.paused_from() => {
            (Purpose::Pregnant, pregnancy.day(date).map(|day| (day / 7) as u32))
        }
        (Purpose::Pregnant, _) => (Purpose::Cycle, None),
        (purpose, _) => (purpose, None),
    }
}

/// The tiles. A tap logs the symptom and opens its details, a second one takes
/// everything on the tile back.
#[component]
pub fn SymptomTiles(
    locale: String,
    date: NaiveDate,
    today: NaiveDate,
    aim: Aim,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    draft: Signal<Option<DayLog>>,
    on_edit: Callback<()>,
) -> Element {
    let mut draft = draft;
    let mut open = use_signal(|| None::<Group>);
    use_effect(use_reactive!(|date| {
        let _ = date;
        open.set(None);
    }));
    let Some(log) = draft() else { return rsx! {} };
    let (purpose, week) = purpose_on(&aim, date);
    let method = aim.preventing().and_then(|p| p.method);
    let tiles = tiles(&log, purpose, week, method);
    let count = tiles.iter().filter(|(group, details)| log.logged(*group, details)).count();
    let notes = notes(&log, &logs.read(), purpose, today);
    // In the open tile if it is about it, else below all of them.
    let below = |note: &&Note| !open().is_some_and(|group| note.at.contains(&group));

    rsx! {
        div { class: "lab",
            "{t(&locale, \"day.detail.symptoms\")}"
            span { if count > 0 { "{count}" } }
        }
        p { class: "mu log-hint", "{t(&locale, \"log.detail_hint\")}" }
        div { class: "sym-tiles", role: "group", aria_label: t(&locale, "day.detail.symptoms"),
            for (group, details) in tiles {
                Fragment { key: "{group.id()}",
                    {
                        let name = group_name(&locale, group);
                        let logged = log.logged(group, &details);
                        let is_open = open() == Some(group);
                        let summary = if is_open { String::new() } else { summary(&locale, &log, group, &details) };
                        let clear = details.clone();
                        rsx! {
                            button {
                                class: "sym-tile",
                                r#type: "button",
                                "data-testid": "tile-{group.id()}",
                                aria_pressed: logged,
                                aria_expanded: is_open,
                                onclick: move |_| {
                                    let mut draft = draft.write();
                                    let Some(log) = draft.as_mut() else { return };
                                    if is_open {
                                        if logged {
                                            on_edit.call(());
                                            log.clear_group(group, &clear);
                                        }
                                        open.set(None);
                                        return;
                                    }
                                    if let (false, Some(base)) = (logged, group.base()) {
                                        on_edit.call(());
                                        log.toggle(base);
                                    }
                                    open.set(Some(group));
                                },
                                Illustration { art: group_art(group), class: "sym-art" }
                                span {
                                    "{name}"
                                    if !summary.is_empty() { small { "{summary}" } }
                                }
                            }
                            if is_open {
                                div {
                                    class: "sym-panel",
                                    role: "group",
                                    aria_label: "{name}",
                                    "data-testid": "panel-{group.id()}",
                                    onmounted: move |panel| async move {
                                        let _ = panel.data().scroll_to_with_options(ScrollToOptions {
                                            behavior: ScrollBehavior::Instant,
                                            vertical: ScrollLogicalPosition::Nearest,
                                            horizontal: ScrollLogicalPosition::Nearest,
                                        }).await;
                                    },
                                    // Many look for it by this name.
                                    if group == Group::Nausea && purpose == Purpose::Pregnant {
                                        p { class: "mu log-hint", "data-testid": "morning-sickness-hint", "{t(&locale, \"log.morning_sickness_hint\")}" }
                                    }
                                    Details { locale: locale.clone(), group, details, draft, on_edit }
                                    if group == Group::Bleeding && log.bleeding
                                        && (today - date).num_days() <= URGENT_DAYS
                                    {
                                        div { class: "log-note", role: "status", "data-urgent": true, "data-testid": "log-note-bleeding",
                                            BleedingText { locale: locale.clone() }
                                            CallButtons { locale: locale.clone() }
                                        }
                                    }
                                    for note in notes.iter().filter(|note| note.at.contains(&group)) {
                                        LogNote { key: "{note.key}", locale: locale.clone(), id: note.key, urgent: note.urgent }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for note in notes.iter().filter(below) {
            LogNote { key: "{note.key}", locale: locale.clone(), id: note.key, urgent: note.urgent }
        }
    }
}

/// What was chosen on a closed tile.
fn summary(locale: &str, log: &DayLog, group: Group, details: &[Symptom]) -> String {
    let flow = (group == Group::Bleeding).then(|| flow_key(log.flow)).flatten().map(|key| t(locale, key));
    let chosen = details.iter().filter(|s| log.has(**s)).map(|s| chip_name(locale, *s));
    let strength = strength_of(log, group)
        .and_then(|group| log.severity(group))
        .map(|severity| t(locale, &format!("log.severity.{}", severity.id())));
    flow.into_iter().chain(chosen).chain(strength).collect::<Vec<_>>().join(", ")
}

/// The two strengths of bleeding in a pregnancy.
fn flow_key(flow: Flow) -> Option<&'static str> {
    match flow {
        Flow::None => None,
        Flow::Spotting => Some("item.pregnant_spotting"),
        _ => Some("item.pregnant_bleeding"),
    }
}

/// Whose strength a tile asks for. Outside a pregnancy nausea is part of
/// "Digestion".
fn strength_of(log: &DayLog, group: Group) -> Option<Group> {
    match group {
        Group::Digestion => log.has(Symptom::Nausea).then_some(Group::Nausea),
        _ => group.has_severity().then_some(group),
    }
}

#[component]
fn Details(
    locale: String,
    group: Group,
    details: Vec<Symptom>,
    draft: Signal<Option<DayLog>>,
    on_edit: Callback<()>,
) -> Element {
    let mut draft = draft;
    let Some(log) = draft() else { return rsx! {} };
    let strength = strength_of(&log, group);
    rsx! {
        div { class: "chips",
            if group == Group::Bleeding {
                for (flow, art) in [(Flow::Spotting, Art::SymBleedingSpotting), (Flow::Moderate, Art::SymBleedingFlow)] {
                    {
                        let name = flow_key(flow).unwrap_or_default();
                        let chosen = flow_key(log.flow) == Some(name);
                        rsx! {
                            button {
                                key: "{name}",
                                "data-testid": "log-{name}",
                                aria_pressed: chosen,
                                onclick: move |_| {
                                    on_edit.call(());
                                    if let Some(log) = draft.write().as_mut() {
                                        log.set_flow(if chosen { Flow::None } else { flow });
                                    }
                                },
                                Illustration { art, class: "sym-art" }
                                "{t(&locale, name)}"
                            }
                        }
                    }
                }
            }
            for symptom in details {
                button {
                    key: "{symptom.id()}",
                    "data-testid": "log-{symptom.id()}",
                    aria_pressed: log.has(symptom),
                    onclick: move |_| {
                        on_edit.call(());
                        if let Some(log) = draft.write().as_mut() {
                            log.toggle(symptom);
                        }
                    },
                    Illustration { art: symptom_art(symptom), class: "sym-art" }
                    "{chip_name(&locale, symptom)}"
                }
            }
        }
        if let Some(strength) = strength {
            div { class: "lab lab-sub", "{t(&locale, \"log.severity.label\")}" }
            div { class: "sev", role: "group", aria_label: t(&locale, "log.severity.label"),
                for severity in Severity::ALL.iter().copied() {
                    {
                        let chosen = log.severity(strength) == Some(severity);
                        rsx! {
                            button {
                                key: "{severity.id()}",
                                r#type: "button",
                                "data-testid": "severity-{severity.id()}",
                                aria_pressed: chosen,
                                onclick: move |_| {
                                    on_edit.call(());
                                    if let Some(log) = draft.write().as_mut() {
                                        log.set_severity(strength, (!chosen).then_some(severity));
                                    }
                                },
                                Illustration { art: severity_art(severity), class: "sym-art" }
                                {t(&locale, &format!("log.severity.{}", severity.id()))}
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use menstrual_core::pregnancy::Pregnancy;
    use Symptom::*;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn log(date: NaiveDate, symptoms: &[Symptom]) -> DayLog {
        let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
        log.symptoms = symptoms.to_vec();
        log
    }

    fn keys(log: &DayLog, history: &[DayLog], purpose: Purpose, today: NaiveDate) -> Vec<&'static str> {
        notes(log, history, purpose, today).into_iter().map(|note| note.key).collect()
    }

    #[test]
    fn every_entry_has_a_name_in_every_language() {
        for locale in crate::i18n::LOCALES {
            let known = |name: String| assert!(!name.contains('.') && !name.contains('_'), "{locale}: {name}");
            for s in Symptom::ALL {
                known(symptom_name(locale, *s));
                if !Group::ALL.iter().any(|group| group.base() == Some(*s)) {
                    known(chip_name(locale, *s));
                }
            }
            // Tiles that are a detail of another one, too.
            [Nausea, OvulationPain].into_iter().for_each(|s| known(chip_name(locale, s)));
            for group in Group::ALL {
                assert!(!group_name(locale, *group).contains('.'), "{locale}: {group:?}");
            }
            for severity in Severity::ALL {
                let key = format!("log.severity.{}", severity.id());
                assert_ne!(t(locale, &key), key);
            }
        }
        assert_eq!(symptom_name("en", ItchyBreasts), "Breasts: Itching");
        assert_eq!(symptom_name("en", Headache), "Headache");
    }

    #[test]
    fn notes_come_with_what_was_entered() {
        let today = day(5, 10);
        let pregnant = |symptoms: &[Symptom]| keys(&log(today, symptoms), &[], Purpose::Pregnant, today);
        assert_eq!(pregnant(&[BabyMovesLess]), ["pregnant_less_movement"]);
        assert_eq!(pregnant(&[DischargeLeaking]), ["pregnant_leaking_fluid"]);
        assert_eq!(pregnant(&[SwollenFace, Headache]), ["pregnant_swelling_headache"]);
        assert!(pregnant(&[SwollenFeet, Headache]).is_empty());
        assert!(pregnant(&[SwollenFace, Headache, Dizziness]).is_empty(), "no headache");
        assert!(pregnant(&[Nausea, Vomiting]).is_empty(), "once");
        let before = [log(today - Duration::days(1), &[Vomiting])];
        assert_eq!(
            keys(&log(today, &[Vomiting]), &before, Purpose::Pregnant, today),
            ["pregnant_vomiting"]
        );

        let pill = log(today, &[PillLate, Sex, SexUnprotected]);
        assert_eq!(keys(&pill, &[], Purpose::Prevent, today), ["missed_pill_unprotected"]);
        assert!(keys(&pill, &[], Purpose::Prevent, today + Duration::days(8)).is_empty());
        assert_eq!(
            keys(&log(today, &[PregnancyPositive]), &[], Purpose::Conceive, today),
            ["positive_pregnancy_test"]
        );
        for locale in crate::i18n::LOCALES {
            for key in ["pregnant_less_movement", "pregnant_leaking_fluid", "pregnant_swelling_headache",
                "pregnant_vomiting", "missed_pill_unprotected", "positive_pregnancy_test"]
            {
                for part in ["title", "body"] {
                    let key = format!("note.{key}.{part}");
                    assert_ne!(t(locale, &key), key);
                }
            }
        }
    }

    #[test]
    fn days_before_a_pregnancy_belong_to_a_cycle() {
        let pregnancy = Some(Pregnancy::new(day(5, 10), Some(day(4, 1))));
        let aim = Aim { purpose: Purpose::Pregnant, pregnancy, ..Aim::default() };
        assert_eq!(purpose_on(&aim, day(5, 14)), (Purpose::Pregnant, Some(6)));
        assert_eq!(purpose_on(&aim, day(4, 1)), (Purpose::Cycle, None));
        assert_eq!(purpose_on(&aim.ended(day(5, 20)), day(5, 21)), (Purpose::Cycle, None));
        assert_eq!(purpose_on(&Aim::default(), day(5, 14)), (Purpose::Cycle, None));
    }

    #[test]
    fn a_closed_tile_says_what_was_chosen() {
        let mut entry = log(day(5, 1), &[Digestion, Nausea, Gas]);
        entry.set_severity(Group::Nausea, Some(Severity::Mild));
        let details = Group::Digestion.details(Purpose::Cycle, None);
        assert_eq!(summary("en", &entry, Group::Digestion, &details), "Gas, Nausea, Mild");
        let mut entry = log(day(5, 1), &[]);
        entry.set_flow(Flow::Heavy);
        entry.toggle(ClotsAny);
        assert_eq!(summary("en", &entry, Group::Bleeding, &[ClotsAny]), "Bleeding, Clots");
    }
}
