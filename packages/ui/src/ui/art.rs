//! Our own pictures: Learn scenes, story spots, mood faces, symptom and tile icons.
//!
//! The files are bundled and put inline, because only inline SVG can read the
//! `--il-*` colours each style defines in `style.css`. This is the one place
//! that hands them to `dangerous_inner_html`; it takes an [`Art`], never text.

use dioxus::prelude::*;

macro_rules! arts {
    ($($name:ident => $file:literal,)+) => {
        /// Every bundled picture.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Art { $($name,)+ }

        impl Art {
            pub const ALL: &'static [Art] = &[$(Art::$name,)+];

            /// SVG source.
            fn svg(self) -> &'static str {
                match self { $(Art::$name => include_str!(concat!("../../assets/", $file)),)+ }
            }

            /// Path below `assets/`.
            pub fn file(self) -> &'static str {
                match self { $(Art::$name => $file,)+ }
            }
        }
    };
}

arts! {
    SceneSelfCare => "illustrations/scene-self-care.svg",
    ScenePeriod => "illustrations/scene-period.svg",
    ScenePhases => "illustrations/scene-phases.svg",
    SceneOvulation => "illustrations/scene-ovulation.svg",
    SceneNormalCycle => "illustrations/scene-normal-cycle.svg",
    SceneFertileWindow => "illustrations/scene-fertile-window.svg",
    SceneMood => "illustrations/scene-mood.svg",
    SceneLibido => "illustrations/scene-libido.svg",
    SceneDoctor => "illustrations/scene-doctor.svg",
    SceneAboutSuvea => "illustrations/scene-about-suvea.svg",
    SceneFlowClots => "illustrations/scene-flow-clots.svg",
    ScenePeriodProducts => "illustrations/scene-period-products.svg",
    ScenePmsPmdd => "illustrations/scene-pms-pmdd.svg",
    SceneSpotting => "illustrations/scene-spotting.svg",
    SceneTrackingFertility => "illustrations/scene-tracking-fertility.svg",
    SceneTryingToConceive => "illustrations/scene-trying-to-conceive.svg",
    SceneFertilityAwareness => "illustrations/scene-fertility-awareness.svg",
    SceneFertilityOverTime => "illustrations/scene-fertility-over-time.svg",
    SceneConditions => "illustrations/scene-conditions.svg",
    SceneIrregularCycles => "illustrations/scene-irregular-cycles.svg",
    SceneLifeStages => "illustrations/scene-life-stages.svg",
    SceneYourDecision => "illustrations/scene-your-decision.svg",
    ScenePregnancy => "illustrations/scene-pregnancy.svg",
    SceneSexPleasure => "illustrations/scene-sex-pleasure.svg",
    SceneContraception => "illustrations/scene-contraception.svg",
    SceneSexualHealth => "illustrations/scene-sexual-health.svg",
    SceneConsent => "illustrations/scene-consent.svg",
    SceneBodyImage => "illustrations/scene-body-image.svg",
    SceneSelfCareDays => "illustrations/scene-self-care-days.svg",
    SceneBodyPositivity => "illustrations/scene-body-positivity.svg",
    SceneCycleAwareLiving => "illustrations/scene-cycle-aware-living.svg",
    SpotHeat => "illustrations/spot-heat.svg",
    SpotStethoscope => "illustrations/spot-stethoscope.svg",
    SpotCalendar => "illustrations/spot-calendar.svg",
    SpotProducts => "illustrations/spot-products.svg",
    SpotMoon => "illustrations/spot-moon.svg",
    SpotWave => "illustrations/spot-wave.svg",
    SpotBeads => "illustrations/spot-beads.svg",
    SpotCompass => "illustrations/spot-compass.svg",
    SpotSuitcase => "illustrations/spot-suitcase.svg",
    SpotFlowers => "illustrations/spot-flowers.svg",
    SpotJournal => "illustrations/spot-journal.svg",
    SpotSupport => "illustrations/spot-support.svg",
    SpotBouquet => "illustrations/spot-bouquet.svg",
    SpotTalk => "illustrations/spot-talk.svg",
    SpotClipboard => "illustrations/spot-clipboard.svg",
    SpotLock => "illustrations/spot-lock.svg",
    Locking => "illustrations/locking.svg",
    SpotBook => "illustrations/spot-book.svg",
    SpotCare => "illustrations/spot-care.svg",
    SpotTwoWays => "illustrations/spot-two-ways.svg",
    SpotRecovery => "illustrations/spot-recovery.svg",
    SpotCall => "illustrations/spot-call.svg",
    SpotCompany => "illustrations/spot-company.svg",
    SpotArchive => "illustrations/spot-archive.svg",
    SpotBoundary => "illustrations/spot-boundary.svg",
    SpotButterfly => "illustrations/spot-butterfly.svg",
    SpotCandle => "illustrations/spot-candle.svg",
    SpotChart => "illustrations/spot-chart.svg",
    SpotCoins => "illustrations/spot-coins.svg",
    SpotCondom => "illustrations/spot-condom.svg",
    SpotCup => "illustrations/spot-cup.svg",
    SpotDandelion => "illustrations/spot-dandelion.svg",
    SpotDew => "illustrations/spot-dew.svg",
    SpotDrop => "illustrations/spot-drop.svg",
    SpotEgg => "illustrations/spot-egg.svg",
    SpotEnergy => "illustrations/spot-energy.svg",
    SpotFirstaid => "illustrations/spot-firstaid.svg",
    SpotFood => "illustrations/spot-food.svg",
    SpotHands => "illustrations/spot-hands.svg",
    SpotHormones => "illustrations/spot-hormones.svg",
    SpotIud => "illustrations/spot-iud.svg",
    SpotKey => "illustrations/spot-key.svg",
    SpotMagnifier => "illustrations/spot-magnifier.svg",
    SpotMirror => "illustrations/spot-mirror.svg",
    SpotMovement => "illustrations/spot-movement.svg",
    SpotPeople => "illustrations/spot-people.svg",
    SpotPetals => "illustrations/spot-petals.svg",
    SpotPhone => "illustrations/spot-phone.svg",
    SpotPills => "illustrations/spot-pills.svg",
    SpotSignpost => "illustrations/spot-signpost.svg",
    SpotSleep => "illustrations/spot-sleep.svg",
    SpotSoap => "illustrations/spot-soap.svg",
    SpotSprout => "illustrations/spot-sprout.svg",
    SpotTea => "illustrations/spot-tea.svg",
    SpotTest => "illustrations/spot-test.svg",
    SpotThermometer => "illustrations/spot-thermometer.svg",
    SpotTime => "illustrations/spot-time.svg",
    SpotUnderwear => "illustrations/spot-underwear.svg",
    SpotUterus => "illustrations/spot-uterus.svg",
    SpotWeather => "illustrations/spot-weather.svg",
    MoodGood => "icons/mood-good.svg",
    MoodOkay => "icons/mood-okay.svg",
    MoodNeutral => "icons/mood-neutral.svg",
    MoodLow => "icons/mood-low.svg",
    MoodSad => "icons/mood-sad.svg",
    SymCramps => "icons/sym-cramps.svg",
    SymHeadache => "icons/sym-headache.svg",
    SymBreasts => "icons/sym-breasts.svg",
    SymNausea => "icons/sym-nausea.svg",
    SymFatigue => "icons/sym-fatigue.svg",
    SymCravings => "icons/sym-cravings.svg",
    SymAcne => "icons/sym-acne.svg",
    SymBloating => "icons/sym-bloating.svg",
    SymMoodSwings => "icons/sym-mood-swings.svg",
    SymLibido => "icons/sym-libido.svg",
    SymBaby => "icons/sym-baby.svg",
    SymBabyHiccups => "icons/sym-baby-hiccups.svg",
    SymBabyLess => "icons/sym-baby-less.svg",
    SymBabyMoves => "icons/sym-baby-moves.svg",
    SymBleedingFlow => "icons/sym-bleeding-flow.svg",
    SymBleedingSpotting => "icons/sym-bleeding-spotting.svg",
    SymBreastsHeavy => "icons/sym-breasts-heavy.svg",
    SymBreastsItchy => "icons/sym-breasts-itchy.svg",
    SymBreastsLeaking => "icons/sym-breasts-leaking.svg",
    SymBreastsNipples => "icons/sym-breasts-nipples.svg",
    SymBreastsSore => "icons/sym-breasts-sore.svg",
    SymBreastsSwelling => "icons/sym-breasts-swelling.svg",
    SymClots => "icons/sym-clots.svg",
    SymClotsLarge => "icons/sym-clots-large.svg",
    SymClotsSmall => "icons/sym-clots-small.svg",
    SymContraception => "icons/sym-contraception.svg",
    SymContraceptionChanged => "icons/sym-contraception-changed.svg",
    SymContraceptionLate => "icons/sym-contraception-late.svg",
    SymContraceptionMissed => "icons/sym-contraception-missed.svg",
    SymContraceptionTaken => "icons/sym-contraception-taken.svg",
    SymCrampsBack => "icons/sym-cramps-back.svg",
    SymCrampsLeg => "icons/sym-cramps-leg.svg",
    SymCrampsOvulation => "icons/sym-cramps-ovulation.svg",
    SymCrampsPelvic => "icons/sym-cramps-pelvic.svg",
    SymCravingsCarbs => "icons/sym-cravings-carbs.svg",
    SymCravingsNone => "icons/sym-cravings-none.svg",
    SymCravingsOther => "icons/sym-cravings-other.svg",
    SymCravingsSalty => "icons/sym-cravings-salty.svg",
    SymCravingsSour => "icons/sym-cravings-sour.svg",
    SymCravingsSweet => "icons/sym-cravings-sweet.svg",
    SymDigestion => "icons/sym-digestion.svg",
    SymDigestionConstipation => "icons/sym-digestion-constipation.svg",
    SymDigestionDiarrhea => "icons/sym-digestion-diarrhea.svg",
    SymDigestionGas => "icons/sym-digestion-gas.svg",
    SymDigestionHeartburn => "icons/sym-digestion-heartburn.svg",
    SymDischarge => "icons/sym-discharge.svg",
    SymDischargeCreamy => "icons/sym-discharge-creamy.svg",
    SymDischargeDry => "icons/sym-discharge-dry.svg",
    SymDischargeLeaking => "icons/sym-discharge-leaking.svg",
    SymDischargeMore => "icons/sym-discharge-more.svg",
    SymDischargeNormal => "icons/sym-discharge-normal.svg",
    SymDischargeSticky => "icons/sym-discharge-sticky.svg",
    SymDischargeStretchy => "icons/sym-discharge-stretchy.svg",
    SymDischargeWatery => "icons/sym-discharge-watery.svg",
    SymFatigueBreath => "icons/sym-fatigue-breath.svg",
    SymFatigueDreams => "icons/sym-fatigue-dreams.svg",
    SymFatigueExhausted => "icons/sym-fatigue-exhausted.svg",
    SymFatigueLow => "icons/sym-fatigue-low.svg",
    SymFatigueSleep => "icons/sym-fatigue-sleep.svg",
    SymFeelingsAnxious => "icons/sym-feelings-anxious.svg",
    SymFeelingsCalm => "icons/sym-feelings-calm.svg",
    SymFeelingsHopeful => "icons/sym-feelings-hopeful.svg",
    SymFeelingsIrritable => "icons/sym-feelings-irritable.svg",
    SymFeelingsSensitive => "icons/sym-feelings-sensitive.svg",
    SymFeelingsSwings => "icons/sym-feelings-swings.svg",
    SymHeadacheDizzy => "icons/sym-headache-dizzy.svg",
    SymHeadacheFog => "icons/sym-headache-fog.svg",
    SymHeadacheHot => "icons/sym-headache-hot.svg",
    SymHeadacheMigraine => "icons/sym-headache-migraine.svg",
    SymHeadacheTension => "icons/sym-headache-tension.svg",
    SymLibidoDryness => "icons/sym-libido-dryness.svg",
    SymLibidoHigh => "icons/sym-libido-high.svg",
    SymLibidoLow => "icons/sym-libido-low.svg",
    SymNauseaAversion => "icons/sym-nausea-aversion.svg",
    SymNauseaVomiting => "icons/sym-nausea-vomiting.svg",
    SymOvulationLeft => "icons/sym-ovulation-left.svg",
    SymOvulationRight => "icons/sym-ovulation-right.svg",
    SymPains => "icons/sym-pains.svg",
    SymPainsLigament => "icons/sym-pains-ligament.svg",
    SymPainsPractice => "icons/sym-pains-practice.svg",
    SymPainsPressure => "icons/sym-pains-pressure.svg",
    SymSeverityMild => "icons/sym-severity-mild.svg",
    SymSeverityModerate => "icons/sym-severity-moderate.svg",
    SymSeveritySevere => "icons/sym-severity-severe.svg",
    SymSex => "icons/sym-sex.svg",
    SymSexEmergency => "icons/sym-sex-emergency.svg",
    SymSexInsemination => "icons/sym-sex-insemination.svg",
    SymSexProtected => "icons/sym-sex-protected.svg",
    SymSexUnprotected => "icons/sym-sex-unprotected.svg",
    SymSexWithdrawal => "icons/sym-sex-withdrawal.svg",
    SymSkin => "icons/sym-skin.svg",
    SymSkinDry => "icons/sym-skin-dry.svg",
    SymSkinHair => "icons/sym-skin-hair.svg",
    SymSkinOily => "icons/sym-skin-oily.svg",
    SymSwelling => "icons/sym-swelling.svg",
    SymSwellingFace => "icons/sym-swelling-face.svg",
    SymSwellingFeet => "icons/sym-swelling-feet.svg",
    SymSwellingHands => "icons/sym-swelling-hands.svg",
    SymSwellingLegCramps => "icons/sym-swelling-leg-cramps.svg",
    SymTestsOvulation => "icons/sym-tests-ovulation.svg",
    SymTestsOvulationNegative => "icons/sym-tests-ovulation-negative.svg",
    SymTestsOvulationPositive => "icons/sym-tests-ovulation-positive.svg",
    SymTestsPregnancy => "icons/sym-tests-pregnancy.svg",
    SymTestsPregnancyFaint => "icons/sym-tests-pregnancy-faint.svg",
    SymTestsPregnancyNegative => "icons/sym-tests-pregnancy-negative.svg",
    SymTestsPregnancyPositive => "icons/sym-tests-pregnancy-positive.svg",
    MethodPill => "icons/method-pill.svg",
    MethodMinipill => "icons/method-minipill.svg",
    MethodPatch => "icons/method-patch.svg",
    MethodRing => "icons/method-ring.svg",
    MethodInjection => "icons/method-injection.svg",
    MethodImplant => "icons/method-implant.svg",
    MethodHormonalIud => "icons/method-hormonal-iud.svg",
    MethodCopperIud => "icons/method-copper-iud.svg",
    MethodSterilization => "icons/method-sterilization.svg",
    MethodCondom => "icons/method-condom.svg",
    MethodDiaphragm => "icons/method-diaphragm.svg",
    MethodFam => "icons/method-fam.svg",
    MethodOther => "icons/method-other.svg",
    MethodNone => "icons/method-none.svg",
    FlowNone => "icons/flow-none.svg",
    FlowDrop => "icons/flow-drop.svg",
    TileExport => "icons/tile-export.svg",
    TileReport => "icons/tile-report.svg",
    TileImport => "icons/tile-import.svg",
    ContactPractice => "icons/contact-practice.svg",
    ContactMidwife => "icons/contact-midwife.svg",
    ContactClinic => "icons/contact-clinic.svg",
    TileDemo => "icons/tile-demo.svg",
    TileDays => "icons/tile-days.svg",
    CatMenstruation => "icons/cat-menstruation.svg",
    CatFertility => "icons/cat-fertility.svg",
    CatHealth => "icons/cat-health.svg",
    CatSexualWellbeing => "icons/cat-sexual-wellbeing.svg",
    CatWellbeing => "icons/cat-wellbeing.svg",
    CatPrivacy => "icons/cat-privacy.svg",
    LangEn => "illustrations/lang-en.svg",
    LangDe => "illustrations/lang-de.svg",
    LangIt => "illustrations/lang-it.svg",
    LangEs => "illustrations/lang-es.svg",
    LangFr => "illustrations/lang-fr.svg",
    LangTr => "illustrations/lang-tr.svg",
    LangRu => "illustrations/lang-ru.svg",
    LangPt => "illustrations/lang-pt.svg",
    LangEl => "illustrations/lang-el.svg",
    LangPl => "illustrations/lang-pl.svg",
    LangHu => "illustrations/lang-hu.svg",
    LangDa => "illustrations/lang-da.svg",
    LangNb => "illustrations/lang-nb.svg",
    LangFi => "illustrations/lang-fi.svg",
    LangJa => "illustrations/lang-ja.svg",
    LangKo => "illustrations/lang-ko.svg",
    LangZh => "illustrations/lang-zh.svg",
    LangMore => "illustrations/lang-more.svg",
}

impl Art {
    /// Resolve an illustration by its file name, such as `scene-period` or `spot-lock`.
    pub fn from_slug(slug: &str) -> Option<Art> {
        let file = format!("illustrations/{slug}.svg");
        Art::ALL.iter().copied().find(|art| art.file() == file)
    }

    /// Decorative flower picture for a language code.
    pub fn for_locale(code: &str) -> Art {
        match code {
            "de" => Art::LangDe,
            "it" => Art::LangIt,
            "es" => Art::LangEs,
            "fr" => Art::LangFr,
            "tr" => Art::LangTr,
            "ru" => Art::LangRu,
            "pt" => Art::LangPt,
            "el" => Art::LangEl,
            "pl" => Art::LangPl,
            "hu" => Art::LangHu,
            "da" => Art::LangDa,
            "nb" => Art::LangNb,
            "fi" => Art::LangFi,
            "ja" => Art::LangJa,
            "ko" => Art::LangKo,
            "zh" => Art::LangZh,
            _ => Art::LangEn,
        }
    }
}

/// One decorative picture; `class` sets its size. Labels stay in the text around it.
#[component]
pub fn Illustration(art: Art, class: &'static str) -> Element {
    rsx! {
        span { class: "il {class}", aria_hidden: "true", dangerous_inner_html: art.svg() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// `--il-*` names in `text` that are followed by `end`.
    fn il_names(text: &str, end: char) -> BTreeSet<String> {
        text.match_indices("--il-")
            .filter_map(|(i, _)| {
                let rest = &text[i..];
                let len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))?;
                rest[len..].starts_with(end).then(|| rest[..len].to_string())
            })
            .collect()
    }

    #[test]
    fn svg_files_are_plain_local_and_small() {
        for art in Art::ALL {
            let (svg, file) = (art.svg(), art.file());
            assert!(svg.contains("viewBox=\""), "{file}: viewBox");
            let body = svg.replacen("xmlns=\"http://www.w3.org/2000/svg\"", "", 1).to_lowercase();
            for bad in [
                "<script", "<text", "<image", "<style", "<foreignobject", "<use", "<!", "href", "http",
                "url(", "data:", "javascript", " id=", " style=", "#",
            ] {
                assert!(!body.contains(bad), "{file}: {bad}");
            }
            // No event handler (` onload=` and friends).
            for (i, _) in body.match_indices(" on") {
                let name = body[i + 1..].split(['=', ' ', '>']).next().unwrap();
                assert!(!body[i + 1 + name.len()..].starts_with('='), "{file}: {name}");
            }
            let max = match file {
                f if f.contains("/scene-") => 12 * 1024,
                f if f.contains("/spot-") => 4 * 1024,
                _ => 2 * 1024,
            };
            assert!(svg.len() <= max, "{file}: {} bytes > {max}", svg.len());
        }
    }

    #[test]
    fn svg_colours_are_variables_that_all_three_styles_define() {
        let blocks: Vec<BTreeSet<String>> = ["aurora", "bloom", "midnight"]
            .iter()
            .map(|s| {
                let css = crate::ui::APP_CSS;
                let start = css.find(&format!(".app-shell[data-s=\"{s}\"] {{")).unwrap();
                let len = css[start..].find('}').unwrap();
                il_names(&css[start..start + len], ':')
            })
            .collect();
        assert!(!blocks[0].is_empty());
        assert_eq!(blocks[0], blocks[1]);
        assert_eq!(blocks[0], blocks[2]);
        for art in Art::ALL {
            let svg = art.svg();
            for name in il_names(svg, ')') {
                assert!(blocks[0].contains(&name), "{}: {name}", art.file());
            }
            for attr in ["fill=\"", "stroke=\""] {
                for part in svg.split(attr).skip(1) {
                    let value = part.split('"').next().unwrap();
                    assert!(value == "none" || value.starts_with("var(--il-"), "{}: {value}", art.file());
                }
            }
        }
    }

    #[test]
    fn every_svg_file_is_used() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let used: BTreeSet<String> = Art::ALL.iter().map(|a| a.file().to_string()).collect();
        let mut found = BTreeSet::new();
        for dir in ["illustrations", "icons"] {
            for entry in std::fs::read_dir(assets.join(dir)).unwrap() {
                found.insert(format!("{dir}/{}", entry.unwrap().file_name().to_string_lossy()));
            }
        }
        assert_eq!(found, used);
    }

    fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if matches!(path.extension().and_then(|e| e.to_str()), Some("rs" | "json" | "css")) {
                out.push(path);
            }
        }
    }

    #[test]
    fn no_emoji_left_in_the_ui() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for dir in ["src", "i18n", "assets", "content"] {
            sources(&root.join(dir), &mut files);
        }
        assert!(files.len() > 20);
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            for c in text.chars() {
                let emoji = matches!(c as u32, 0x2139 | 0x2300..=0x23FF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xFE0F | 0x1F000..=0x1FAFF);
                assert!(!emoji || matches!(c, '✓' | '✦'), "{}: {c:?}", file.display());
            }
            // Emoji written as an escape.
            assert!(!text.contains(&format!("{}{{1F", "\\u")), "{}", file.display());
        }
    }
}
