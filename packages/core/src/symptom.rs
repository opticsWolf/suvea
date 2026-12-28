//! Everything that can be logged under "Symptoms", and what is offered for which
//! purpose.
//!
//! A [`Group`] is a tile on the logging screen, a [`Symptom`] one entry. A tap on
//! a tile logs its [`Group::base`]; details are optional and stored next to it.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::model::{DayLog, Flow};
use crate::purpose::{Method, Purpose};

/// Fieldless enum whose variants have a fixed name for files, sync and texts.
macro_rules! named {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $id:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $id)] $variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn id(self) -> &'static str {
                match self { $($name::$variant => $id),+ }
            }

            pub fn from_id(id: &str) -> Option<Self> {
                match id { $($id => Some($name::$variant),)+ _ => None }
            }
        }
    };
}

named! {
    /// One entry. The names are stored, so they never change.
    Symptom {
        // Logged with a tap on the tile.
        Cramps = "cramps",
        OvulationPain = "ovulation_pain",
        Pains = "pains",
        Headache = "headache",
        Fatigue = "fatigue",
        Digestion = "digestion",
        Nausea = "nausea",
        Breasts = "breasts",
        Skin = "skin",
        Cravings = "cravings",
        Swelling = "swelling",
        Sex = "sex",
        // Details.
        PelvicCramps = "pelvic_cramps",
        LowerBackPain = "lower_back_pain",
        LegAche = "leg_ache",
        OvulationPainLeft = "ovulation_pain_left",
        OvulationPainRight = "ovulation_pain_right",
        RoundLigamentPain = "round_ligament_pain",
        PelvicPressure = "pelvic_pressure",
        PracticeContractions = "practice_contractions",
        LegCramps = "leg_cramps",
        TensionHeadache = "tension_headache",
        Migraine = "migraine",
        Dizziness = "dizziness",
        BrainFog = "brain_fog",
        LowEnergy = "low_energy",
        Exhausted = "exhausted",
        PoorSleep = "poor_sleep",
        VividDreams = "vivid_dreams",
        HotFlashes = "hot_flashes",
        ShortBreath = "short_breath",
        Bloating = "bloating",
        Gas = "gas",
        Constipation = "constipation",
        Diarrhea = "diarrhea",
        Heartburn = "heartburn",
        Vomiting = "vomiting",
        FoodAversion = "food_aversion",
        BreastSoreness = "breast_soreness",
        BreastSwelling = "breast_swelling",
        SensitiveNipples = "sensitive_nipples",
        LeakingBreasts = "leaking_breasts",
        HeavyBreasts = "heavy_breasts",
        ItchyBreasts = "itchy_breasts",
        Acne = "acne",
        OilySkin = "oily_skin",
        DrySkin = "dry_skin",
        HairChanges = "hair_changes",
        CravingSweet = "craving_sweet",
        CravingSalty = "craving_salty",
        CravingCarbs = "craving_carbs",
        CravingSour = "craving_sour",
        CravingOther = "craving_other",
        NoAppetite = "no_appetite",
        MucusDry = "mucus_dry",
        MucusSticky = "mucus_sticky",
        MucusCreamy = "mucus_creamy",
        MucusWatery = "mucus_watery",
        MucusStretchy = "mucus_stretchy",
        DischargeMilky = "discharge_normal",
        DischargeMore = "discharge_more",
        DischargeLeaking = "discharge_leaking",
        LibidoHigh = "libido_high",
        LibidoLow = "libido_low",
        VaginalDryness = "vaginal_dryness",
        Calm = "calm",
        Hopeful = "hopeful",
        Sensitive = "sensitive",
        Irritable = "irritable",
        Anxious = "anxious",
        MoodSwings = "mood_swings",
        PillOnTime = "pill_on_time",
        PillLate = "pill_late",
        PillMissed = "pill_missed",
        PatchChanged = "patch_changed",
        SexProtected = "sex_protected",
        SexUnprotected = "sex_unprotected",
        SexWithdrawal = "sex_withdrawal",
        EmergencyContraception = "emergency_contraception",
        Insemination = "insemination",
        OvulationPositive = "ovulation_positive",
        OvulationNegative = "ovulation_negative",
        PregnancyPositive = "pregnancy_positive",
        PregnancyNegative = "pregnancy_negative",
        PregnancyFaint = "pregnancy_faint",
        SwollenFeet = "swollen_feet",
        SwollenHands = "swollen_hands",
        SwollenFace = "swollen_face",
        BabyMoves = "baby_moves",
        BabyHiccups = "baby_hiccups",
        BabyMovesLess = "baby_moves_less",
        ClotsSmall = "clots_small",
        ClotsLarge = "clots_large",
        ClotsAny = "clots_any",
    }
}

named! {
    /// A tile on the logging screen.
    Group {
        Bleeding = "bleeding_pregnant",
        Contraception = "contraception",
        Sex = "sex",
        OvulationTest = "ovulation_test",
        PregnancyTest = "pregnancy_test",
        OvulationPain = "ovulation_pain",
        Nausea = "nausea",
        Baby = "baby",
        Pains = "pains",
        Swelling = "swelling",
        Cramps = "cramps",
        Headache = "headache",
        Fatigue = "fatigue",
        Digestion = "digestion",
        Breasts = "breasts",
        Skin = "skin",
        Cravings = "cravings",
        Discharge = "discharge",
        Libido = "libido",
        Feelings = "feelings",
    }
}

named! {
    /// How strong pain or nausea is.
    Severity {
        Mild = "mild",
        Moderate = "moderate",
        Severe = "severe",
    }
}

use Symptom::*;

/// The tiles that every purpose has, in this order.
const SHARED: [Group; 10] = [
    Group::Cramps,
    Group::Headache,
    Group::Fatigue,
    Group::Digestion,
    Group::Breasts,
    Group::Skin,
    Group::Cravings,
    Group::Discharge,
    Group::Libido,
    Group::Feelings,
];

/// Entries of which a day has one at most.
const ONE_OF: [&[Symptom]; 6] = [
    &[ClotsSmall, ClotsLarge],
    &[MucusDry, MucusSticky, MucusCreamy, MucusWatery, MucusStretchy],
    &[LibidoHigh, LibidoLow],
    &[PillOnTime, PillLate, PillMissed],
    &[OvulationPositive, OvulationNegative],
    &[PregnancyPositive, PregnancyNegative, PregnancyFaint],
];

/// Pregnancy weeks from which movements can be felt, and from which fewer of
/// them have to be checked at once (NHS, RCOG).
const MOVES_FROM_WEEK: u32 = 16;
const MOVES_LESS_FROM_WEEK: u32 = 24;

impl Group {
    /// The tiles for a purpose: its own first, then the shared ones.
    pub fn offered(purpose: Purpose) -> Vec<Group> {
        let own: &[Group] = match purpose {
            Purpose::Cycle => &[Group::Sex, Group::OvulationTest],
            Purpose::Prevent => &[Group::Contraception, Group::Sex],
            Purpose::Conceive => {
                &[Group::Sex, Group::OvulationTest, Group::PregnancyTest, Group::OvulationPain]
            }
            Purpose::Pregnant => {
                &[Group::Bleeding, Group::Nausea, Group::Baby, Group::Pains, Group::Swelling]
            }
        };
        let shared = SHARED.into_iter().filter(|g| purpose != Purpose::Pregnant || *g != Group::Cramps);
        own.iter().copied().chain(shared).collect()
    }

    /// What a tap on the tile logs. `None` for tiles that say nothing without a
    /// detail.
    pub fn base(self) -> Option<Symptom> {
        Some(match self {
            Group::Sex => Sex,
            Group::OvulationPain => OvulationPain,
            Group::Nausea => Nausea,
            Group::Pains => Pains,
            Group::Swelling => Swelling,
            Group::Cramps => Cramps,
            Group::Headache => Headache,
            Group::Digestion => Digestion,
            Group::Breasts => Breasts,
            Group::Skin => Skin,
            Group::Cravings => Cravings,
            _ => return None,
        })
    }

    /// The details for a purpose. `week` is the week of pregnancy, if known.
    pub fn details(self, purpose: Purpose, week: Option<u32>) -> Vec<Symptom> {
        let pregnant = purpose == Purpose::Pregnant;
        let list: &[Symptom] = match self {
            Group::Bleeding => &[ClotsAny],
            Group::Contraception => &[PillOnTime, PillLate, PillMissed, PatchChanged],
            Group::Sex => match purpose {
                Purpose::Prevent => {
                    &[SexProtected, SexUnprotected, SexWithdrawal, EmergencyContraception]
                }
                Purpose::Conceive => &[SexUnprotected, SexProtected, SexWithdrawal, Insemination],
                _ => &[SexProtected, SexUnprotected, SexWithdrawal],
            },
            Group::OvulationTest => &[OvulationPositive, OvulationNegative],
            Group::PregnancyTest => &[PregnancyPositive, PregnancyNegative, PregnancyFaint],
            Group::OvulationPain => &[OvulationPainLeft, OvulationPainRight],
            Group::Nausea => &[Vomiting, FoodAversion],
            Group::Baby => &[BabyMoves, BabyHiccups, BabyMovesLess],
            Group::Pains => {
                &[LowerBackPain, RoundLigamentPain, PelvicPressure, PracticeContractions, LegCramps]
            }
            Group::Swelling => &[SwollenFeet, SwollenHands, SwollenFace],
            // Ovulation pain has a tile of its own there.
            Group::Cramps if purpose == Purpose::Conceive => &[PelvicCramps, LowerBackPain, LegAche],
            Group::Cramps => &[PelvicCramps, LowerBackPain, LegAche, OvulationPain],
            Group::Headache => &[TensionHeadache, Migraine, Dizziness, BrainFog],
            Group::Fatigue if pregnant => {
                &[LowEnergy, Exhausted, PoorSleep, VividDreams, HotFlashes, ShortBreath]
            }
            Group::Fatigue => &[LowEnergy, Exhausted, PoorSleep, VividDreams, HotFlashes],
            // Nausea has a tile of its own there.
            Group::Digestion if pregnant => &[Bloating, Gas, Constipation, Diarrhea, Heartburn],
            Group::Digestion => &[Bloating, Gas, Constipation, Diarrhea, Nausea],
            Group::Breasts if pregnant => &[
                BreastSoreness, BreastSwelling, SensitiveNipples, LeakingBreasts, HeavyBreasts, ItchyBreasts,
            ],
            Group::Breasts => &[BreastSoreness, BreastSwelling, SensitiveNipples],
            Group::Skin => &[Acne, OilySkin, DrySkin, HairChanges],
            Group::Cravings => {
                &[CravingSweet, CravingSalty, CravingCarbs, CravingSour, CravingOther, NoAppetite]
            }
            Group::Discharge if pregnant => &[DischargeMilky, DischargeMore, DischargeLeaking],
            Group::Discharge => &[MucusDry, MucusSticky, MucusCreamy, MucusWatery, MucusStretchy],
            Group::Libido => &[LibidoHigh, LibidoLow, VaginalDryness],
            Group::Feelings => &[Calm, Hopeful, Sensitive, Irritable, Anxious, MoodSwings],
        };
        let reached = |from| week.map_or(true, |week| week >= from);
        list.iter()
            .copied()
            .filter(|s| match s {
                BabyMoves | BabyHiccups => reached(MOVES_FROM_WEEK),
                BabyMovesLess => reached(MOVES_LESS_FROM_WEEK),
                _ => true,
            })
            .collect()
    }

    /// Every detail the tile has for any purpose.
    fn all_details(self) -> BTreeSet<Symptom> {
        [Purpose::Cycle, Purpose::Prevent, Purpose::Conceive, Purpose::Pregnant]
            .into_iter()
            .flat_map(|purpose| self.details(purpose, None))
            .collect()
    }

    /// Pain and nausea have a strength.
    pub fn has_severity(self) -> bool {
        matches!(
            self,
            Group::Cramps | Group::Headache | Group::Pains | Group::Nausea | Group::OvulationPain
        )
    }

    fn severity_key(self) -> String {
        format!("severity_{}", self.id())
    }
}

/// The tiles for a day and their details: what `purpose` offers, and whatever was
/// logged on that day under another one, so it can be seen and taken back. Clots
/// are asked for next to the flow, except in a pregnancy.
pub fn tiles(
    log: &DayLog,
    purpose: Purpose,
    week: Option<u32>,
    method: Option<Method>,
) -> Vec<(Group, Vec<Symptom>)> {
    let fits = |s: &Symptom| match s {
        PillOnTime | PillLate | PillMissed => method.map_or(true, Method::daily),
        PatchChanged => method.map_or(true, |m| matches!(m, Method::Patch | Method::Ring)),
        _ => true,
    };
    let mut tiles: Vec<(Group, Vec<Symptom>)> = Group::offered(purpose)
        .into_iter()
        .map(|group| (group, group.details(purpose, week).into_iter().filter(fits).collect()))
        .filter(|(group, details): &(Group, Vec<_>)| group.base().is_some() || !details.is_empty())
        .collect();
    for &symptom in &log.symptoms {
        let shown = |(group, details): &(Group, Vec<Symptom>)| {
            group.base() == Some(symptom) || details.contains(&symptom)
        };
        let clots = matches!(symptom, ClotsSmall | ClotsLarge | ClotsAny);
        if tiles.iter().any(shown) || (clots && purpose != Purpose::Pregnant) {
            continue;
        }
        let belongs = |group: Group| {
            group.base() == Some(symptom)
                || group.all_details().contains(&symptom)
                || (clots && group == Group::Bleeding)
                || (symptom == Fatigue && group == Group::Fatigue)
        };
        if let Some((_, details)) = tiles.iter_mut().find(|(group, _)| belongs(*group)) {
            details.push(symptom);
        } else if let Some(&group) = Group::ALL.iter().find(|group| belongs(**group)) {
            let details = if group.base() == Some(symptom) { vec![] } else { vec![symptom] };
            tiles.push((group, details));
        }
    }
    tiles
}

impl Symptom {
    /// The entry this is a kind of: a migraine is a headache, dizziness is not.
    pub(crate) fn kind_of(self) -> Self {
        match self {
            PelvicCramps => Cramps,
            OvulationPainLeft | OvulationPainRight => OvulationPain,
            TensionHeadache | Migraine => Headache,
            LowEnergy | Exhausted => Fatigue,
            Vomiting => Nausea,
            BreastSoreness | BreastSwelling | SensitiveNipples | HeavyBreasts => Breasts,
            CravingSweet | CravingSalty | CravingCarbs | CravingSour | CravingOther => Cravings,
            SwollenFeet | SwollenHands | SwollenFace => Swelling,
            other => other,
        }
    }

    /// Whether Insights look for a pattern in it. Feelings have a card of their
    /// own, and sex, tests, discharge and movements are no symptoms.
    pub(crate) fn is_bodily(self) -> bool {
        const GROUPS: [Group; 11] = [
            Group::Cramps, Group::OvulationPain, Group::Pains, Group::Headache, Group::Fatigue,
            Group::Digestion, Group::Nausea, Group::Breasts, Group::Skin, Group::Cravings, Group::Swelling,
        ];
        matches!(self, Fatigue | LibidoHigh | LibidoLow | VaginalDryness)
            || GROUPS.iter().any(|g| g.base() == Some(self) || g.all_details().contains(&self))
    }

    /// Whether it belongs to the card about feelings and energy.
    pub fn is_feeling(self) -> bool {
        self == LowEnergy || Group::Feelings.details(Purpose::Cycle, None).contains(&self)
    }
}

impl DayLog {
    pub fn has(&self, symptom: Symptom) -> bool {
        self.symptoms.contains(&symptom)
    }

    pub fn has_any(&self, symptoms: &[Symptom]) -> bool {
        symptoms.iter().any(|s| self.has(*s))
    }

    /// Add an entry, in place of one that rules it out, or take it back.
    pub fn toggle(&mut self, symptom: Symptom) {
        let had = self.has(symptom);
        let one_of = ONE_OF.iter().find(|set| set.contains(&symptom)).copied().unwrap_or(&[]);
        self.symptoms.retain(|s| *s != symptom && !one_of.contains(s));
        if had {
            self.forget_severity(symptom);
        } else {
            self.symptoms.push(symptom);
            // Clots in a pregnancy are bleeding, also if only they were chosen.
            if symptom == ClotsAny && !self.bleeding {
                self.set_flow(Flow::Moderate);
            }
        }
    }

    /// Without the entry itself nothing says how strong it was.
    fn forget_severity(&mut self, symptom: Symptom) {
        if let Some(group) = Group::ALL.iter().find(|group| group.base() == Some(symptom)) {
            self.set_severity(*group, None);
        }
    }

    /// Set the bleeding. Clots go with a flow in which they are not offered.
    pub fn set_flow(&mut self, flow: Flow) {
        self.flow = flow;
        self.bleeding = flow != Flow::None;
        if !flow.may_have_clots() {
            self.symptoms.retain(|s| !matches!(s, ClotsSmall | ClotsLarge));
        }
        if !self.bleeding {
            self.symptoms.retain(|s| *s != ClotsAny);
        }
    }

    /// Whether anything on this tile was logged.
    pub fn logged(&self, group: Group, details: &[Symptom]) -> bool {
        group.base().is_some_and(|base| self.has(base))
            || self.has_any(details)
            || (group == Group::Bleeding && self.bleeding)
    }

    /// Take back everything on a tile.
    pub fn clear_group(&mut self, group: Group, details: &[Symptom]) {
        self.symptoms.retain(|s| group.base() != Some(*s) && !details.contains(s));
        self.set_severity(group, None);
        details.iter().for_each(|s| self.forget_severity(*s));
        if group == Group::Bleeding {
            self.set_flow(Flow::None);
        }
    }

    pub fn severity(&self, group: Group) -> Option<Severity> {
        Severity::from_id(self.extra.get(&group.severity_key())?.as_str()?)
    }

    pub fn set_severity(&mut self, group: Group, severity: Option<Severity>) {
        match severity {
            Some(severity) => self.set_attr(group.severity_key(), severity.id().into()),
            None => {
                self.extra.remove(&group.severity_key());
            }
        }
    }

    /// The symptoms of the day as Insights count them, each once. A kind counts
    /// as what it is a kind of. Who opens "Headache" only to pick "Dizziness" had
    /// no headache, unless its strength was entered.
    pub fn counted(&self) -> BTreeSet<Symptom> {
        let stands_alone = |base: Symptom| {
            let Some(group) = Group::ALL.iter().copied().find(|g| g.base() == Some(base)) else {
                return true;
            };
            let details = group.all_details();
            let mut picked = self.symptoms.iter().filter(|s| **s != base && details.contains(s)).peekable();
            group == Group::Nausea
                || self.severity(group).is_some()
                || picked.peek().is_none()
                || picked.any(|s| s.kind_of() == base)
        };
        self.symptoms
            .iter()
            .filter(|s| s.is_bodily())
            .map(|s| s.kind_of())
            .filter(|s| !self.has(*s) || stands_alone(*s))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    const PURPOSES: [Purpose; 4] =
        [Purpose::Cycle, Purpose::Prevent, Purpose::Conceive, Purpose::Pregnant];

    fn log(symptoms: &[Symptom]) -> DayLog {
        let date = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let mut log = DayLog::new(date, date.and_hms_opt(12, 0, 0).unwrap());
        log.symptoms = symptoms.to_vec();
        log
    }

    #[test]
    fn names_are_unique_and_read_back() {
        let ids: BTreeSet<_> = Symptom::ALL.iter().map(|s| s.id()).collect();
        assert_eq!(ids.len(), Symptom::ALL.len());
        for s in Symptom::ALL {
            assert_eq!(Symptom::from_id(s.id()), Some(*s));
            assert_eq!(serde_json::to_value(s).unwrap(), s.id());
        }
    }

    #[test]
    fn everything_can_be_logged_somewhere_and_only_once() {
        let mut offered = BTreeSet::from([ClotsSmall, ClotsLarge, Fatigue]);
        for purpose in PURPOSES {
            let groups = Group::offered(purpose);
            let mut here = Vec::new();
            for group in &groups {
                here.extend(group.base());
                here.extend(group.details(purpose, None));
            }
            let unique: BTreeSet<_> = here.iter().copied().collect();
            assert_eq!(unique.len(), here.len(), "{purpose:?}");
            // The same order everywhere.
            let shared: Vec<_> = groups.iter().filter(|g| SHARED.contains(g)).collect();
            assert!(shared.windows(2).all(|w| w[0] < w[1]), "{purpose:?}");
            offered.extend(unique);
        }
        assert_eq!(offered.len(), Symptom::ALL.len());
    }

    #[test]
    fn movements_come_with_the_weeks() {
        let baby = |week| Group::Baby.details(Purpose::Pregnant, week);
        assert!(baby(Some(15)).is_empty());
        assert_eq!(baby(Some(16)), [BabyMoves, BabyHiccups]);
        assert_eq!(baby(Some(24)).len(), 3);
        assert_eq!(baby(None).len(), 3, "without a date nothing is held back");
    }

    #[test]
    fn a_day_has_one_result_and_clots_need_a_flow() {
        let mut day = log(&[]);
        day.toggle(OvulationNegative);
        day.toggle(OvulationPositive);
        assert_eq!(day.symptoms, [OvulationPositive]);
        day.toggle(OvulationPositive);
        assert!(day.symptoms.is_empty());

        day.set_flow(Flow::Heavy);
        day.toggle(ClotsLarge);
        day.set_flow(Flow::Moderate);
        assert!(day.has(ClotsLarge));
        day.set_flow(Flow::Light);
        assert!(day.bleeding && !day.has(ClotsLarge));
    }

    #[test]
    fn a_tile_is_cleared_with_its_details() {
        let details = Group::Headache.details(Purpose::Cycle, None);
        let mut day = log(&[Cramps, Headache, Migraine]);
        day.set_severity(Group::Headache, Some(Severity::Severe));
        assert!(day.logged(Group::Headache, &details));
        assert_eq!(day.severity(Group::Headache), Some(Severity::Severe));
        day.clear_group(Group::Headache, &details);
        assert!(!day.logged(Group::Headache, &details));
        assert_eq!(day, log(&[Cramps]));
    }

    #[test]
    fn nausea_takes_its_strength_along() {
        let details = Group::Digestion.details(Purpose::Cycle, None);
        let mut day = log(&[Digestion, Nausea]);
        for clear in [true, false] {
            day.set_severity(Group::Nausea, Some(Severity::Mild));
            if clear {
                day.clear_group(Group::Digestion, &details);
            } else {
                day.toggle(Nausea);
            }
            assert!(day.extra.is_empty());
            day.symptoms = vec![Nausea];
        }
    }

    #[test]
    fn a_day_shows_what_was_logged_for_another_goal() {
        let shown = |symptoms: &[Symptom], purpose| tiles(&log(symptoms), purpose, None, None);
        let of = |tiles: &[(Group, Vec<Symptom>)], group| {
            tiles.iter().find(|(g, _)| *g == group).map(|(_, details)| details.clone())
        };
        let plain = shown(&[], Purpose::Cycle);
        assert_eq!(plain.len(), Group::offered(Purpose::Cycle).len());

        let baby = shown(&[BabyHiccups, BabyMoves, ItchyBreasts], Purpose::Cycle);
        assert_eq!(baby.len(), plain.len() + 1);
        assert_eq!(of(&baby, Group::Baby).unwrap(), [BabyHiccups, BabyMoves]);
        assert!(of(&baby, Group::Breasts).unwrap().contains(&ItchyBreasts));

        // Fatigue is what Insights call low energy, not a choice of its own.
        assert!(!of(&plain, Group::Fatigue).unwrap().contains(&Fatigue));
        assert!(of(&shown(&[Fatigue], Purpose::Cycle), Group::Fatigue).unwrap().contains(&Fatigue));
        assert_eq!(log(&[LowEnergy, HotFlashes]).counted(), BTreeSet::from([Fatigue, HotFlashes]));

        // Nausea is a detail here and a tile there.
        assert_eq!(of(&shown(&[Nausea], Purpose::Cycle), Group::Nausea), None);
        assert_eq!(of(&shown(&[Cramps], Purpose::Pregnant), Group::Cramps).unwrap(), []);
        assert_eq!(of(&shown(&[ClotsLarge], Purpose::Pregnant), Group::Bleeding).unwrap(), [ClotsAny, ClotsLarge]);
        assert_eq!(shown(&[ClotsAny], Purpose::Cycle).len(), plain.len());
        for symptom in Symptom::ALL {
            for purpose in PURPOSES {
                let found = shown(&[*symptom], purpose)
                    .iter()
                    .filter(|(g, d)| g.base() == Some(*symptom) || d.contains(symptom))
                    .count();
                let clots = matches!(symptom, ClotsSmall | ClotsLarge | ClotsAny);
                let expected = usize::from(!clots || purpose == Purpose::Pregnant);
                assert_eq!(found, expected, "{symptom:?} {purpose:?}");
            }
        }
    }

    #[test]
    fn contraception_asks_what_the_method_needs() {
        let asked = |method| {
            tiles(&log(&[]), Purpose::Prevent, None, method)
                .into_iter()
                .find(|(g, _)| *g == Group::Contraception)
                .map(|(_, details)| details)
        };
        assert_eq!(asked(None).unwrap().len(), 4);
        assert_eq!(asked(Some(Method::Minipill)).unwrap(), [PillOnTime, PillLate, PillMissed]);
        assert_eq!(asked(Some(Method::Ring)).unwrap(), [PatchChanged]);
        assert_eq!(asked(Some(Method::CopperIud)), None);
    }

    #[test]
    fn clots_in_a_pregnancy_are_bleeding() {
        let mut day = log(&[]);
        day.toggle(ClotsAny);
        assert_eq!(day.flow, Flow::Moderate);
        day.set_flow(Flow::Spotting);
        assert!(day.has(ClotsAny));
        day.set_flow(Flow::None);
        assert_eq!(day, log(&[]));
    }

    #[test]
    fn insights_count_what_was_meant() {
        let counted = |list: &[Symptom]| log(list).counted().into_iter().collect::<Vec<_>>();
        assert_eq!(counted(&[Headache]), [Headache]);
        assert_eq!(counted(&[Headache, Migraine]), [Headache]);
        assert_eq!(counted(&[Headache, Dizziness]), [Dizziness]);
        assert_eq!(counted(&[Headache, Migraine, Dizziness]), [Headache, Dizziness]);
        assert_eq!(counted(&[Digestion, Nausea]), [Nausea]);
        assert_eq!(counted(&[Nausea, FoodAversion]), [Nausea, FoodAversion]);
        assert_eq!(counted(&[Sex, SexProtected, Calm, MucusDry, BabyMoves, PillMissed]), []);
        let mut strong = log(&[Headache, Dizziness]);
        strong.set_severity(Group::Headache, Some(Severity::Mild));
        assert!(strong.counted().contains(&Headache));
    }
}
