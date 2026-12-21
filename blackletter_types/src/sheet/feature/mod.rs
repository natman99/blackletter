use std::fmt::Display;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "rhai")]
use rhai::CustomType;

use crate::{
    Score,
    condition::{Condition, ConditionKind},
    damage::DamageType,
    meter::Meter,
    senses::Sense,
    sheet::source::{HasSource, Source},
    skills::Skill,
    spells::Spell,
};

pub mod triggers;
pub use triggers::{RollTrigger, RollTriggerWindow};

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
pub struct Feature {
    pub name: String,
    pub source: Option<Source>,
    pub effects: Vec<Effect>,
    /// When this feature may fire as a reaction (VTT plan Phase 0).
    /// Authored on corpus/pack rows or library overrides — never
    /// inferred from prose. Empty = not a roll trigger.
    #[cfg_attr(feature = "serde", serde(default))]
    pub roll_triggers: Vec<triggers::RollTrigger>,
}

/// SRD features named "X (N uses)" are limited-use resources (Action
/// Surge, Indomitable); the SRD also phrases recharge as "X (N/rest)"
/// (Channel Divinity). Parse the use count from the name and the
/// recovery from the description: "short or long rest" restores on a
/// short rest, otherwise long rest only. Returns `None` for features
/// without a charge phrasing.
pub fn charge_meter(name: &str, desc: &str) -> Option<crate::sheet::meter::Meter> {
    use crate::sheet::meter::{Meter, RestoreTime};
    if !name.ends_with(')') {
        return None;
    }
    let open = name.rfind(" (")?;
    let tail = &name[open + 2..name.len() - 1];
    let (num, word) = tail.split_once(' ').or_else(|| tail.split_once('/'))?;
    if word != "use" && word != "uses" && word != "rest" {
        return None;
    }
    let count: u32 = num.parse().ok()?;
    let short = desc.to_lowercase().contains("short or long rest");
    Some(Meter::new(
        name.to_string(),
        count,
        RestoreTime {
            short_rest: short,
            long_rest: true,
        },
    ))
}

impl HasSource for Feature {
    fn source(&self) -> Option<&Source> {
        self.source.as_ref()
    }

    fn add_source(&mut self, source: Source) {
        self.source = Some(source)
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
/// The effect the feature has. Effects are never applied by mutation:
/// they are aggregated into `Modifiers` and read at query time, so a
/// grant carrying them can be added or removed losslessly.
pub enum Effect {
    /// Flat armor class (ac) bonus.
    AcBonus(i64),
    /// Add a spell.
    Spell(Spell),
    /// Add a meter. e.g. spell slots or other limited resources.
    Meter(Meter),
    /// Bonus max health that is applied per level.
    HealthBonusPerLevel(i64),
    /// Ability score bonus (raw stat bonus).
    AbilityScoreBonus(AbilityScoreBonus),
    /// An extra sense type.
    Sense(Sense),
    /// Proficiency in a skill.
    AddProficiency(Skill),
    /// Bonus to initiative.
    InitiativeBonus(i64),
    /// A condition effect for the conditions page
    Condition(Condition),
    /// Expertise in a skill (proficiency doubled).
    Expertise(Skill),
    /// Marker: this grant lets the bearer choose `count` skills for a
    /// proficiency (Skill Expert's "proficiency in one skill"). The
    /// build spec's `choices.feat_skills` fills the choice; the marker
    /// itself applies nothing.
    ChooseSkill { count: i64 },
    /// Marker: this grant lets the bearer choose `count` proficient
    /// skills whose proficiency bonus is doubled (bard/rogue Expertise,
    /// Skill Expert's expertise clause). Filled by `choices.expertise`;
    /// the marker itself applies nothing.
    ChooseExpertise { count: i64 },
    /// Bonus to walking speed in feet.
    SpeedBonus(i64),
    /// Flat bonus to a specific skill check.
    SkillBonus { skill: Skill, bonus: i64 },
    /// Flat bonus to a specific saving throw.
    SaveBonus { score: Score, bonus: i64 },
    /// The creature can't be subjected to this condition.
    ConditionImmunity(ConditionKind),
    /// Resistant to a damage type (half damage).
    Resistance(DamageType),
    /// Immune to a damage type (no damage).
    Immunity(DamageType),
    /// Vulnerable to a damage type (double damage).
    Vulnerability(DamageType),
    /// Resistance to bludgeoning, piercing, and slashing from nonmagical
    /// attacks (the common SRD trait).
    NonmagicalWeaponResistance,
    /// Sets an armor-class formula: base AC + Dex modifier capped by
    /// `dex_cap` (`None` = uncapped, `Some(0)` = heavy armor). Worn armor,
    /// Mage Armor, and similar features all grant this; highest base wins.
    ArmorClassBase { base: i64, dex_cap: Option<i64> },
    /// The modifier of this score adds to AC (Barbarian: Con, Monk: Wis).
    AbilityAcBonus(Score),
    /// Homebrew effect with no mechanical interpretation; shown, not computed.
    Custom(String),
    /// Grant an owner-linked companion (`5e-SRD-Companions.json` row).
    /// Not a modifier: the creature lands on the sheet as an entity via
    /// `build::refresh_companions`, which also prunes it when the granting
    /// feature goes away (level-down, revoked feature).
    Companion { index: String },
    /// The companion is CHOSEN from a set of definition indexes (the TCE
    /// primal companion picks Beast of the Land, of the Sea or of the
    /// Sky). The build spec names the pick in `choices.companions`; the
    /// executor resolves it into a concrete `Companion` feature, the
    /// same way expertise picks materialize as named features.
    CompanionChoice { options: Vec<String> },
}

impl Display for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Effect::AcBonus(a) => format!("AC: {a:+}"),
            Effect::Spell(spell) => format!("Spell {}", spell.name),
            Effect::Meter(meter) => format!("Meter {}", meter.name),
            Effect::HealthBonusPerLevel(h) => format!("Hp/lvl {h}"),
            Effect::AbilityScoreBonus(ability_score_bonus) => format!(
                "Score {} {:+}",
                ability_score_bonus.score, ability_score_bonus.bonus
            ),
            Effect::Sense(sense) => format!("{sense}"),
            Effect::AddProficiency(skill) => format!("{skill}"),
            Effect::InitiativeBonus(b) => format!("Initiative {:+}", b),
            Effect::Condition(condition) => format!("{}", condition.kind),
            Effect::Expertise(skill) => format!("Expertise {skill}"),
            Effect::ChooseSkill { count } => format!(
                "Choose {count} skill proficienc{}",
                if *count == 1 { "y" } else { "ies" }
            ),
            Effect::ChooseExpertise { count } => format!(
                "Choose {count} skill expertise{}",
                if *count == 1 { "" } else { "s" }
            ),
            Effect::SpeedBonus(b) => format!("Speed {b:+} ft"),
            Effect::SkillBonus { skill, bonus } => format!("{skill} {bonus:+}"),
            Effect::SaveBonus { score, bonus } => format!("{score} save {bonus:+}"),
            Effect::ConditionImmunity(kind) => format!("Immune to {kind}"),
            Effect::Resistance(kind) => format!("Resistant to {kind:?}"),
            Effect::Immunity(kind) => format!("Immune to {kind:?}"),
            Effect::Vulnerability(kind) => format!("Vulnerable to {kind:?}"),
            Effect::NonmagicalWeaponResistance => {
                "Resistant to nonmagical weapon damage".to_string()
            }
            Effect::ArmorClassBase { base, dex_cap } => match dex_cap {
                Some(cap) => format!("AC {base} + Dex (max {cap})"),
                None => format!("AC {base} + Dex"),
            },
            Effect::AbilityAcBonus(score) => {
                format!("AC includes {score} modifier")
            }
            Effect::Custom(s) => s.clone(),
            Effect::Companion { index } => format!("Companion {index}"),
            Effect::CompanionChoice { options } => {
                format!("Companion choice ({})", options.join(", "))
            }
        };
        write!(f, "{}", s)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
pub struct Features {
    pub inner: Vec<Feature>,
}

#[derive(Debug, Clone, PartialEq, Copy, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct AbilityScoreBonus {
    /// The abilty score to boost.
    pub score: Score,
    /// The amount to increase by.
    pub bonus: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "serde")]
    #[test]
    fn features_predate_roll_triggers() {
        // Phase 0 back-compat: feature JSON saved before roll_triggers
        // existed loads with no triggers.
        let f = Feature {
            name: "Riposte".into(),
            source: None,
            effects: vec![],
            roll_triggers: vec![RollTrigger {
                window: RollTriggerWindow::OnAttackAgainstYou,
                cost_meter: None,
            }],
        };
        let mut json = serde_json::to_value(&f).expect("feature serializes");
        let obj = json.as_object_mut().expect("feature is an object");
        obj.remove("roll_triggers");
        let loaded: Feature = serde_json::from_value(json).expect("legacy feature loads");
        assert!(loaded.roll_triggers.is_empty());
        // And the tagged form round-trips.
        let back: Feature =
            serde_json::from_value(serde_json::to_value(&f).unwrap()).unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn test_effect_display() {
        assert_eq!(Effect::AcBonus(2).to_string(), "AC: +2");
        assert_eq!(Effect::SpeedBonus(10).to_string(), "Speed +10 ft");
        assert_eq!(
            Effect::ConditionImmunity(ConditionKind::Poisoned).to_string(),
            "Immune to Poisoned"
        );
        assert_eq!(
            Effect::Custom("Your soul glows on Tuesdays".to_string()).to_string(),
            "Your soul glows on Tuesdays"
        );
    }

    #[test]
    fn charge_meter_parses_srd_use_phrasings() {
        let m = charge_meter(
            "Action Surge (1 use)",
            "...until the end of a short or long rest.",
        )
        .expect("action surge has charges");
        assert_eq!(m.name, "Action Surge (1 use)");
        assert_eq!(m.slot_number, 1);
        assert!(m.restore.short_rest && m.restore.long_rest);
        let m = charge_meter("Indomitable (2 uses)", "...finish a long rest.")
            .expect("indomitable has charges");
        assert_eq!(m.slot_number, 2);
        assert!(!m.restore.short_rest && m.restore.long_rest);
        assert!(charge_meter("Second Wind", "You take a short or long rest.").is_none());
        assert!(charge_meter("Fighting Style", "no charges here").is_none());
        assert!(charge_meter("Weird (3 apples)", "no").is_none());
    }
}
