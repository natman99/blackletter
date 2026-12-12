//! Raw `5e-SRD-Companions.json`: owner-linked creature definitions.
//!
//! A companion is not a monster on the field and not a character on the
//! sheet: it is a creature whose numbers are FORMULAS over its owner. The
//! drake companion is AC `14 + PB` and HP `5 + 5 x ranger level`; the
//! steel defender adds the artificer's Intelligence modifier to its HP and
//! uses the artificer's spell attack bonus for its rend. So the row stores
//! [`StatFormula`]s rather than values, and the sheet layer
//! (`sheet::companion`) recomputes them at query time — the same
//! derived-not-stored discipline `Modifiers` uses for expertise and senses.
//!
//! Rows live in their own index space (a companion named `drake-companion`
//! sits next to the FEATURE named `drake-companion`), so `Corpus` keeps
//! them out of the global `by_index`.

use std::collections::BTreeMap;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::sheet::{
    Score, condition::ConditionKind, damage::DamageType, meter::Meter, skills::Skill,
};

#[cfg(feature = "serde")]
use super::reference::Reference;

/// One term of a companion stat formula.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatTerm {
    /// A constant (`AC 14 + PB` -> `Flat(14)`).
    Flat(i64),
    /// `per` x the owner's levels in the COMPANION'S OWN class — the SRD
    /// phrases these per-class, not per-character ("5 + 5e your ranger
    /// level"), so a ranger 6/wizard 4 drake has 35 HP, not 55.
    OwnerClassLevel { per: i64 },
    /// The owner's proficiency bonus (companions always share it).
    OwnerProficiency,
    /// The proficiency bonus counted `n` times — the SRD's doubled
    /// skill line ("Perception +0 plus PB x 2").
    OwnerProficiencyTimes(i64),
    /// The owner's modifier for that score (defender HP: Int).
    OwnerAbility(Score),
    /// `8 + PB + the owning class's spellcasting modifier`.
    OwnerSpellSaveDc,
    /// `PB + the owning class's spellcasting modifier` (the defender's
    /// Force-Empowered Rend attacks with the artificer's spell attack).
    OwnerSpellAttack,
}

/// A summed stat formula. Empty means zero.
#[cfg(feature = "serde")]
pub type StatFormula = Vec<StatTerm>;

/// Where the creature's numbers come from.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StatBlock {
    /// The row's own formulas: the drake and the steel defender spell
    /// their AC and HP as terms over the owner.
    #[default]
    Own,
    /// A `5e-SRD-Monsters.json` row by index (a familiar, a beast
    /// companion, a zombie). AC, HP, speed, sizes, ability scores,
    /// saves, skills, senses and immunities come from that block; the
    /// companion row still supplies the owner link, the command rule,
    /// the meters, and any level gates. The monster's own to-hit and
    /// damage numbers already bake in its proficiency, so the owner's
    /// PB is NOT added to them.
    Monster(String),
}

/// A companion saving throw (`Dex +1 + PB`).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionSave {
    pub score: Score,
    pub base: i64,
    pub plus_pb: bool,
}

/// A companion skill (`Perception +0 + PB twice` — the defender's Vigilant
/// trait doubles it).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CompanionSkill {
    pub skill: Skill,
    #[serde(default)]
    pub base: i64,
    /// 1 = normal, 2 = doubled (the SRD's "Proficiency +2" line).
    #[serde(default)]
    pub pb_multiple: i64,
}

/// How an action is taken.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ActionKind {
    #[default]
    Action,
    Bonus,
    Reaction,
    /// A trait with no action cost (Mending's cast, Vigilant).
    Special,
}

/// The save a save-based action forces (Drake's Breath: Dex vs the owner's
/// spell save DC).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionSaveDc {
    pub score: Score,
    pub formula: StatFormula,
}

/// One damage line of an action. `dice` is the die string ("1d8"); `bonus`
/// is a formula added to it; `essence` marks dice whose die/type follow the
/// companion's chosen essence (the drake's Infused Strikes, Magic Fang).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionDamage {
    pub dice: String,
    pub bonus: StatFormula,
    pub damage_type: Option<DamageType>,
    pub essence: bool,
    pub save: Option<CompanionSaveDc>,
    /// Healing rather than damage (the defender's Repair, Mending).
    pub healing: bool,
    /// Level-tiered dice when one line grows (Drake's Breath is 8d6 at 11,
    /// 10d6 at 15): the last tier the owner's class level reaches wins.
    pub dice_table: Vec<CompanionDiceTier>,
}

/// One tier of a level-grown dice line.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionDiceTier {
    pub at_level: i64,
    pub dice: String,
}

/// A companion action, reaction, or special ability.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionAction {
    pub name: String,
    pub desc: String,
    pub kind: ActionKind,
    /// Attack-roll bonus; `None` = save-based or no attack.
    pub to_hit: Option<StatFormula>,
    pub damage: Vec<CompanionDamage>,
    /// Meter this action spends (the defender's Repair, 3/day).
    pub meter: Option<String>,
    /// The owner's class level the creature gains this action at (the
    /// drake's Magic Fang at 7, Drake's Breath at 11). `None` = from the
    /// moment the companion exists.
    pub at_level: Option<i64>,
}

/// The action economy the creature obeys. Both SRD/owned-book companions
/// (drake, steel defender, PHB beast companion, find familiar) share the
/// leash wording; it is not a per-companion special case.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CommandRule {
    /// Shares the owner's initiative and acts immediately after it; takes
    /// the Dodge action unless the owner spends a bonus action on its own
    /// turn to command another action; acts freely while the owner is
    /// incapacitated.
    #[default]
    LeashAfterOwner,
    /// Rolls its own initiative and acts on its own turn.
    OwnInitiative,
    /// Rolls its own initiative, and the owner can use a bonus action on
    /// their own turn to command any or all of them within `range_ft`
    /// (animate dead: 60 ft., "if you control multiple creatures, you can
    /// command any or all of them at the same time, issuing the same
    /// command to each one"). Uncommanded, it defends itself.
    BonusActionCommand { range_ft: i64 },
}

/// How the creature is put on the field.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SummonRule {
    /// The action cost of summoning (drake: an action).
    pub action: ActionKind,
    pub range_ft: i64,
    /// Meter gating the free summon (drake: 1 per long rest).
    pub meter: Option<String>,
    /// Casting a spell slot of this level or higher grants an extra
    /// summon beyond the meter (drake: a 1st-level slot).
    pub slot_override: Option<i64>,
    /// No summon action: the creature exists, and a fresh one appears at
    /// the end of a long rest (steel defender).
    pub recreate_on_long_rest: bool,
}

/// A trait line (Vigilant, Mending, Form Strike) — prose plus the typed
/// flag when the engine can do something with it.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionTrait {
    pub name: String,
    pub desc: String,
}

/// Raw `5e-SRD-Companions.json` entry.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseCompanion {
    pub index: String,
    pub name: String,
    /// The class whose levels the companion scales with (and whose
    /// spellcasting ability its attacks use).
    pub class: Reference,
    /// The level at which the granting feature lands.
    pub level: i64,
    /// Citation: `tce:p19`, `fiz:p16`.
    pub url: String,
    /// The spell that creates this minion (`find-familiar`). Every row
    /// sharing a spell index forms that spell's FORM CHOICE: a familiar
    /// is one of the bats/cats/owls, not all of them. Spell-granted
    /// minions are opt-in — a wizard who has never cast the ritual has
    /// no familiar — unlike a feature-granted companion, which arrives
    /// with the feature.
    #[serde(default)]
    pub spell: Option<String>,
    /// Features that also let the owner cast the granting spell, in this
    /// form (Pact of the Chain: "You cast find familiar..."). A row with
    /// only this route is available to a character who has the feature
    /// even when the spell isn't on any of their class lists.
    #[serde(default)]
    pub cast_via: Vec<String>,
    /// A RESTRICTED form: only this feature opens it. The imp, quasit,
    /// sprite and pseudodragon familiar forms belong to a warlock with
    /// Pact of the Chain; a wizard never sees them.
    #[serde(default)]
    pub requires_feature: Option<String>,
    /// How many of this minion one caster may control at once. animate
    /// dead's maintenance clause: "This use of the spell reasserts your
    /// control over up to four creatures you have animated with this
    /// spell". `None` = one (a familiar, a drake, a steel defender).
    /// The cap is enforced across every minion granted by the same spell,
    /// so a horde of skeletons and zombies together still stops at four.
    #[serde(default)]
    pub max_count: Option<i64>,
    /// The creature's type is the caster's choice of celestial, fey, or
    /// fiend each time the spell is cast (a familiar is a spirit wearing
    /// an animal shape), so the stored `spirit_type` overrides the block's
    /// beast type.
    #[serde(default)]
    pub spirit_choice: bool,
    pub size: String,
    pub creature_type: String,
    /// Own formulas (the default) or a monster-table row to read.
    #[serde(default)]
    pub stat_block: StatBlock,
    pub ac: StatFormula,
    pub hp: StatFormula,
    pub speed: i64,
    /// A swim speed the block lists separately (TCE Beast of the Sea:
    /// 5 ft. walk, 60 ft. swim).
    #[serde(default)]
    pub swim: Option<i64>,
    /// A climb speed the block lists separately (TCE Beast of the Land:
    /// 40 ft. both).
    #[serde(default)]
    pub climb: Option<i64>,
    /// A flying speed the block lists outright, unlike `fly_at_level`
    /// (TCE Beast of the Sky: 10 ft. walk, 60 ft. fly from the start).
    #[serde(default)]
    pub fly: Option<i64>,
    /// A familiar "can't attack, but it can take other actions as
    /// normal": the action list is suppressed even though the underlying
    /// monster block has Bite and Claw.
    #[serde(default)]
    pub cannot_attack: bool,
    /// "You can add your proficiency bonus to any ability check or
    /// saving throw the creature makes" (TCE primal companion). The
    /// creature's own block lists no saves; the bond is what adds PB.
    #[serde(default)]
    pub primal_bond: bool,
    /// The level the creature gains a flying speed equal to its walk
    /// speed (drake at drakewarden 7).
    pub fly_at_level: Option<i64>,
    /// The level the creature grows to Medium (drake at 7).
    pub grows_to_medium_at_level: Option<i64>,
    pub ability_scores: BTreeMap<String, i64>,
    pub saves: Vec<CompanionSave>,
    pub skills: Vec<CompanionSkill>,
    pub damage_immunities: Vec<DamageType>,
    /// The immunity comes from the chosen essence rather than the list.
    pub essence_determines_immunity: bool,
    pub condition_immunities: Vec<ConditionKind>,
    pub darkvision_ft: i64,
    pub passive_perception: StatFormula,
    pub languages: Vec<String>,
    pub traits: Vec<CompanionTrait>,
    pub actions: Vec<CompanionAction>,
    pub reactions: Vec<CompanionAction>,
    pub command: CommandRule,
    pub summon: Option<SummonRule>,
    /// Companion-scoped resources (Repair 3/day, Summon 1/long rest).
    pub meters: Vec<Meter>,
}
