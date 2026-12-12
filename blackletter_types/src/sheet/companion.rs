//! Sheet-side companion state: what a companion IS on the sheet, and the
//! derived view of what its numbers ARE right now.
//!
//! The split is deliberate. Only identity, hit points, summon state and the
//! companion's own resource meters are stored — everything else (AC, max HP,
//! saves, skills, attack bonuses) is a formula over the owner and is
//! recomputed on demand, exactly like `Modifiers` treats expertise and
//! senses. That keeps a level-up, an ASI that moves the artificer's
//! Intelligence, or a level-down from ever leaving a stale number behind.

use std::collections::HashMap;

#[cfg(feature = "rhai")]
use rhai::CustomType;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::sheet::{Character, Score, damage::DamageType, meter::Meters, skills::Skill};

/// A companion as it stands on the sheet.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
pub struct Companion {
    /// Definition row index (`drake-companion`).
    pub index: String,
    pub name: String,
    /// Class index whose levels scale this companion (`ranger`). Every
    /// formula reads through this, so a ranger 6/wizard 4 drake scales off
    /// 6, matching the SRD's per-class phrasing.
    pub owner_class: String,
    /// Set when a SPELL keeps this minion in service (`find-familiar`):
    /// the companion exists because the owner can cast that spell and the
    /// build named this form. Pruned when the spell stops being castable.
    /// `None` means a class feature grants it (drake, steel defender).
    #[cfg_attr(feature = "serde", serde(default))]
    pub spell: Option<String>,
    /// The drake's Draconic Essence, chosen at summon; drives its damage
    /// immunity and its essence dice.
    pub essence: Option<DamageType>,
    /// Mutable state: damage the companion has taken since it last
    /// reformed. Current hit points are DERIVED (`hp_max - damage_taken`)
    /// rather than stored, so a level-up grows the pool without ever
    /// leaving a stale maximum behind, and a damaged drake stays damaged
    /// by the same amount across its owner's level gain.
    pub damage_taken: i64,
    /// False while a summon-gated companion is off the field.
    pub summoned: bool,
    /// How many of this minion the owner controls. One for a familiar, a
    /// drake, a steel defender; animate dead's thralls share one row and
    /// this counts the horde ("up to four creatures" — the cap is the
    /// definition row's `max_count`, enforced across every minion granted
    /// by the same spell).
    #[cfg_attr(feature = "serde", serde(default = "default_count"))]
    pub count: i64,
    /// A familiar's spirit type — celestial, fey, or fiend — chosen each
    /// time find familiar is cast. Runtime choice like the drake's
    /// essence, not a build choice; `None` means the default (celestial).
    #[cfg_attr(feature = "serde", serde(default))]
    pub spirit_type: Option<String>,
    /// Companion-scoped resources (Repair 3/day, Summon 1/long rest).
    pub meters: Meters,
}

/// `count` defaults to one, so `Default` is written by hand rather than
/// derived (a derived default would read a fresh companion as a horde of
/// zero).
impl Default for Companion {
    fn default() -> Self {
        Self {
            index: String::new(),
            name: String::new(),
            owner_class: String::new(),
            spell: None,
            essence: None,
            damage_taken: 0,
            summoned: false,
            count: 1,
            spirit_type: None,
            meters: Meters::default(),
        }
    }
}

fn default_count() -> i64 {
    1
}

/// The sheet's companions.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Companions {
    pub companions: Vec<Companion>,
}

impl Companions {
    #[must_use]
    pub fn get(&self, index: &str) -> Option<&Companion> {
        self.companions.iter().find(|c| c.index == index)
    }

    pub fn get_mut(&mut self, index: &str) -> Option<&mut Companion> {
        self.companions.iter_mut().find(|c| c.index == index)
    }
}

/// A companion's numbers as they stand right now. Never stored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompanionStats {
    pub ac: i64,
    pub hp_max: i64,
    /// `hp_max - damage_taken`, floored at 0. Derived so a level-up can
    /// never leave a stale pool behind.
    pub hp_current: i64,
    pub speed: i64,
    pub fly: Option<i64>,
    pub swim: Option<i64>,
    pub climb: Option<i64>,
    /// The creature's checks and saves take the owner's PB (primal
    /// bond) even though its block lists no saves.
    pub primal_bond: bool,
    pub size: String,
    /// What the creature IS right now: the monster row's type, the row's
    /// own type, or the familiar's chosen spirit type when the row says
    /// the type is the caster's choice.
    pub creature_type: String,
    pub pb: i64,
    /// Definition order (deterministic): `Skill` and `Score` are not
    /// `Ord`, so these stay vectors rather than maps.
    pub ability_scores: Vec<(Score, i64)>,
    pub saves: Vec<(Score, i64)>,
    pub skills: Vec<(Skill, i64)>,
    pub passive_perception: i64,
    /// Damage types immune to right now (the row's list plus the chosen
    /// essence when the row says the essence determines it).
    pub damage_immunities: Vec<DamageType>,
    pub condition_immunities: Vec<crate::sheet::condition::ConditionKind>,
    pub darkvision_ft: i64,
}

/// A familiar is a spirit wearing an animal shape: the caster chooses
/// celestial, fey, or fiend each time the spell is cast, and that choice
/// replaces the block's type. Rows that don't offer the choice keep the
/// type printed on their block.
fn spirit_type(
    def: &crate::database::companion::DatabaseCompanion,
    c: &Companion,
    printed: &str,
) -> String {
    if !def.spirit_choice {
        return printed.to_string();
    }
    if let Some(chosen) = &c.spirit_type {
        return chosen.clone();
    }
    // No choice recorded yet: an imp's block already says fiend, so keep
    // it; a beast block (owl, cat) can't stand, and the spirit's neutral
    // default is celestial.
    if ["celestial", "fey", "fiend"]
        .iter()
        .any(|k| k.eq_ignore_ascii_case(printed))
    {
        printed.to_string()
    } else {
        "Celestial".to_string()
    }
}

/// The actions this companion has at its owner's current level (the
/// drake's Magic Fang lands at 7, Drake's Breath at 11). A
/// monster-backed companion plays its monster row's actions.
#[cfg(feature = "serde")]
#[must_use]
pub fn actions_available(
    corpus: &crate::database::corpus::Corpus,
    def: &crate::database::companion::DatabaseCompanion,
    companion: &Companion,
    owner: &Character,
) -> Vec<crate::database::companion::CompanionAction> {
    use crate::database::companion::{ActionKind, CompanionAction, StatBlock, StatTerm};
    // A familiar can't attack — the bat's Bite stays off the sheet even
    // though the monster row lists it.
    if def.cannot_attack {
        return Vec::new();
    }
    if let StatBlock::Monster(index) = &def.stat_block
        && let Some(m) = corpus.monster(index)
    {
        return m
            .actions
            .iter()
            .map(|a| CompanionAction {
                name: a.name.clone(),
                desc: a.desc.clone(),
                kind: ActionKind::Action,
                to_hit: a.attack_bonus.map(|b| vec![StatTerm::Flat(b)]),
                damage: a
                    .damage
                    .iter()
                    .map(|d| crate::database::companion::CompanionDamage {
                        dice: d.damage_dice.clone(),
                        bonus: Vec::new(),
                        damage_type: d.damage_type.name.parse().ok(),
                        essence: false,
                        save: None,
                        healing: false,
                        dice_table: Vec::new(),
                    })
                    .collect(),
                meter: None,
                at_level: None,
            })
            .collect();
    }
    let level = owner_class_level(owner, &companion.owner_class);
    def.actions
        .iter()
        .filter(|a| a.at_level.is_none_or(|at| level >= at))
        .cloned()
        .collect()
}

/// The class level at which a companion meter becomes usable: the
/// earliest `at_level` among the actions that spend it. `None` when no
/// action names the meter, which means it is always available (the
/// drake's free-summon charge).
#[cfg(feature = "serde")]
#[must_use]
pub fn meter_gate(def: &crate::database::companion::DatabaseCompanion, meter: &str) -> Option<i64> {
    def.actions
        .iter()
        .filter(|a| a.meter.as_deref() == Some(meter))
        .filter_map(|a| a.at_level)
        .min()
}

/// The levels the owner has in the class this companion scales with.
#[must_use]
pub fn owner_class_level(owner: &Character, class_index: &str) -> i64 {
    owner
        .classes
        .classes
        .iter()
        .filter(|c| c.class.index() == class_index)
        .map(|c| c.get_level())
        .sum()
}

/// The ability this companion's owner casts with — the class the companion
/// belongs to, not the sheet's general fallback (a multiclass's other class
/// must not leak into the defender's rend).
fn casting_ability(owner: &Character, class_index: &str) -> Score {
    owner
        .classes
        .classes
        .iter()
        .find(|c| c.class.index() == class_index)
        .and_then(|c| c.spellcasting_ability)
        .unwrap_or(owner.ability_modifier)
}

fn parse_score_key(key: &str) -> Option<Score> {
    Score::ALL
        .iter()
        .zip(Score::ALL_STR)
        .find(|(_, name)| name.eq_ignore_ascii_case(key))
        .map(|(s, _)| *s)
}

#[cfg(feature = "serde")]
impl CompanionStats {
    /// Evaluate one formula term against the owner.
    fn term(
        term: &crate::database::companion::StatTerm,
        owner: &Character,
        class_index: &str,
        level: i64,
        pb: i64,
    ) -> i64 {
        use crate::database::companion::StatTerm;
        match term {
            StatTerm::Flat(v) => *v,
            StatTerm::OwnerClassLevel { per } => per * level,
            StatTerm::OwnerProficiency => pb,
            StatTerm::OwnerProficiencyTimes(n) => n * pb,
            StatTerm::OwnerAbility(score) => owner.ability_modifier_for(*score),
            StatTerm::OwnerSpellSaveDc => {
                8 + pb + owner.ability_modifier_for(casting_ability(owner, class_index))
            }
            StatTerm::OwnerSpellAttack => {
                pb + owner.ability_modifier_for(casting_ability(owner, class_index))
            }
        }
    }

    /// Evaluate a summed formula against the owner.
    #[must_use]
    pub fn eval(
        formula: &crate::database::companion::StatFormula,
        c: &Companion,
        owner: &Character,
    ) -> i64 {
        let level = owner_class_level(owner, &c.owner_class);
        let pb = owner.skills.proficiency_bonus;
        formula
            .iter()
            .map(|t| Self::term(t, owner, &c.owner_class, level, pb))
            .sum()
    }

    /// The companion's numbers as they stand for this owner right now.
    #[must_use]
    pub fn compute(
        corpus: &crate::database::corpus::Corpus,
        def: &crate::database::companion::DatabaseCompanion,
        c: &Companion,
        owner: &Character,
    ) -> Self {
        // A monster-backed minion plays its monster row; the companion
        // row still owns the command rule, the meters and the level
        // gates. A missing row falls through to the row's own formulas
        // rather than inventing numbers.
        if let crate::database::companion::StatBlock::Monster(index) = &def.stat_block
            && let Some(m) = corpus.monster(index)
        {
            let mut stats = Self::from_monster(m, c, owner);
            // The caster's spirit-type choice overrides the block's type;
            // the block still supplies everything else.
            let printed = stats.creature_type.clone();
            stats.creature_type = spirit_type(def, c, &printed);
            return stats;
        }
        let level = owner_class_level(owner, &c.owner_class);
        let pb = owner.skills.proficiency_bonus;
        let eval = |f: &crate::database::companion::StatFormula| -> i64 {
            f.iter()
                .map(|t| Self::term(t, owner, &c.owner_class, level, pb))
                .sum()
        };
        let ability_scores: Vec<(Score, i64)> = def
            .ability_scores
            .iter()
            .filter_map(|(k, v)| parse_score_key(k).map(|s| (s, *v)))
            .collect();
        let saves = def
            .saves
            .iter()
            .map(|s| (s.score, s.base + i64::from(s.plus_pb) * pb))
            .collect();
        let multiple = |m: i64| if m == 2 { 2 } else { 1 };
        let skills = def
            .skills
            .iter()
            .map(|s| (s.skill, s.base + multiple(s.pb_multiple) * pb))
            .collect();
        let mut damage_immunities = def.damage_immunities.clone();
        if def.essence_determines_immunity
            && let Some(e) = c.essence
            && !damage_immunities.contains(&e)
        {
            damage_immunities.push(e);
        }
        let hp_max = eval(&def.hp);
        CompanionStats {
            ac: eval(&def.ac),
            hp_max,
            hp_current: (hp_max - c.damage_taken).max(0),
            speed: def.speed,
            swim: def.swim,
            climb: def.climb,
            primal_bond: def.primal_bond,
            fly: def.fly.or_else(|| {
                def.fly_at_level
                    .filter(|&at| level >= at)
                    .map(|_| def.speed)
            }),
            size: if def.grows_to_medium_at_level.is_some_and(|at| level >= at) {
                "Medium".to_string()
            } else {
                def.size.clone()
            },
            creature_type: spirit_type(def, c, &def.creature_type),
            pb,
            ability_scores,
            saves,
            skills,
            passive_perception: eval(&def.passive_perception),
            damage_immunities,
            condition_immunities: def.condition_immunities.clone(),
            darkvision_ft: def.darkvision_ft,
        }
    }

    /// A monster-backed minion: every number comes straight off the
    /// monster row. The row's to-hit and damage lines already bake in
    /// the monster's own proficiency bonus, so the owner's PB is
    /// reported for reference but never added to them.
    fn from_monster(
        m: &crate::database::monster::DatabaseMonster,
        c: &Companion,
        owner: &Character,
    ) -> Self {
        use std::str::FromStr;
        let score_of = |s: Score| match s {
            Score::Str => m.strength,
            Score::Dex => m.dexterity,
            Score::Con => m.constitution,
            Score::Int => m.intelligence,
            Score::Wis => m.wisdom,
            Score::Cha => m.charisma,
        };
        let mut saves = Vec::new();
        let mut skills = Vec::new();
        for p in &m.proficiencies {
            let idx = p.proficiency.index.as_str();
            if let Some(key) = idx.strip_prefix("saving-throw-") {
                if let Some(s) = parse_score_key(key) {
                    saves.push((s, p.value));
                }
            } else if let Some(key) = idx.strip_prefix("skill-") {
                // `skill-sleight-of-hand` -> the enum spelling.
                let key: String = key.chars().filter(|ch| *ch != '-' && *ch != '_').collect();
                if let Ok(sk) = crate::sheet::skills::Skill::from_str(&key) {
                    skills.push((sk, p.value));
                }
            }
        }
        let mod_of = |score: Score| (score_of(score) - 10) / 2;
        let passive_perception = m
            .senses
            .get("passive_perception")
            .and_then(|v| v.as_ft())
            .unwrap_or_else(|| 10 + mod_of(Score::Wis));
        CompanionStats {
            // Conditional AC lines (a burrow, hiding) are listed too; the
            // highest value is the one that stands in the open.
            ac: m.armor_class.iter().map(|a| a.value).max().unwrap_or(10),
            hp_max: m.hit_points,
            hp_current: (m.hit_points - c.damage_taken).max(0),
            speed: m.speed.get("walk").and_then(|v| v.as_ft()).unwrap_or(0),
            fly: m.speed.get("fly").and_then(|v| v.as_ft()),
            swim: m.speed.get("swim").and_then(|v| v.as_ft()),
            climb: m.speed.get("climb").and_then(|v| v.as_ft()),
            primal_bond: false,
            size: m.size.clone(),
            creature_type: m.r#type.clone(),
            pb: owner.skills.proficiency_bonus,
            ability_scores: Score::ALL.iter().map(|s| (*s, score_of(*s))).collect(),
            saves,
            skills,
            passive_perception,
            damage_immunities: m
                .damage_immunities
                .iter()
                .filter_map(|d| d.parse().ok())
                .collect(),
            condition_immunities: m
                .condition_immunities
                .iter()
                .filter_map(|c| c.index.parse().ok())
                .collect(),
            darkvision_ft: m
                .senses
                .get("darkvision")
                .and_then(|v| v.as_ft())
                .unwrap_or(0),
        }
    }
}

impl Character {
    /// The companion definitions this sheet's features grant. Provenance
    /// for `refresh_companions`: a revoked or leveled-out-of feature drops
    /// its companion the same way `prune_grant_meters` drops an orphaned
    /// meter.
    #[must_use]
    pub fn companion_grants(&self) -> Vec<String> {
        self.features
            .inner
            .iter()
            .flat_map(|f| f.effects.iter())
            .filter_map(|e| match e {
                crate::sheet::feature::Effect::Companion { index } => Some(index.clone()),
                _ => None,
            })
            .collect()
    }

    #[must_use]
    pub fn companion(&self, index: &str) -> Option<&Companion> {
        self.companions.get(index)
    }

    /// Companion-scoped meters, keyed by name (Repair, Summon).
    #[must_use]
    pub fn companion_meters(
        &self,
        index: &str,
    ) -> Option<&HashMap<String, crate::sheet::meter::Meter>> {
        self.companions.get(index).map(|c| &c.meters.meters)
    }
}

#[cfg(all(test, feature = "serde"))]
mod tests {
    use super::*;
    use crate::database::companion::{
        ActionKind, CommandRule, CompanionAction, CompanionDamage, CompanionSave, CompanionSaveDc,
        CompanionSkill, DatabaseCompanion, StatTerm, SummonRule,
    };
    use crate::database::reference::Reference;
    use crate::sheet::class::ClassType;
    use crate::sheet::{AbilityScores, HitPoints};

    /// The synthetic defs below are all `StatBlock::Own`, so an empty
    /// corpus is enough; monster-backed defs get a real one.
    fn empty_corpus() -> crate::database::corpus::Corpus {
        crate::database::corpus::Corpus::default()
    }

    fn reference(index: &str, name: &str) -> Reference {
        Reference {
            index: index.into(),
            name: name.into(),
            url: format!("/api/2014/classes/{index}"),
        }
    }

    /// The Fizban's drake, as the pack row spells it.
    fn drake() -> DatabaseCompanion {
        DatabaseCompanion {
            index: "drake-companion".into(),
            name: "Drake Companion".into(),
            class: reference("ranger", "Ranger"),
            level: 3,
            url: "fiz:p16".into(),
            size: "Small".into(),
            creature_type: "dragon".into(),
            ac: vec![StatTerm::Flat(14), StatTerm::OwnerProficiency],
            hp: vec![StatTerm::Flat(5), StatTerm::OwnerClassLevel { per: 5 }],
            speed: 40,
            fly_at_level: Some(7),
            grows_to_medium_at_level: Some(7),
            essence_determines_immunity: true,
            passive_perception: vec![StatTerm::Flat(12)],
            actions: vec![
                CompanionAction {
                    name: "Bite".into(),
                    desc: String::new(),
                    kind: ActionKind::Action,
                    to_hit: Some(vec![StatTerm::Flat(3), StatTerm::OwnerProficiency]),
                    damage: vec![CompanionDamage {
                        dice: "1d6".into(),
                        bonus: vec![StatTerm::OwnerProficiency],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                CompanionAction {
                    name: "Drake's Breath".into(),
                    desc: String::new(),
                    kind: ActionKind::Action,
                    damage: vec![CompanionDamage {
                        dice: "8d6".into(),
                        essence: true,
                        save: Some(CompanionSaveDc {
                            score: Score::Dex,
                            formula: vec![StatTerm::OwnerSpellSaveDc],
                        }),
                        dice_table: vec![crate::database::companion::CompanionDiceTier {
                            at_level: 15,
                            dice: "10d6".into(),
                        }],
                        ..Default::default()
                    }],
                    meter: Some("Drake's Breath".into()),
                    at_level: Some(11),
                    ..Default::default()
                },
            ],
            command: CommandRule::LeashAfterOwner,
            summon: Some(SummonRule {
                action: ActionKind::Action,
                range_ft: 30,
                meter: Some("Summon Drake".into()),
                slot_override: Some(1),
                recreate_on_long_rest: false,
            }),
            meters: vec![
                crate::sheet::meter::Meter::new("Summon Drake".into(), 1, Default::default()),
                crate::sheet::meter::Meter::new("Drake's Breath".into(), 1, Default::default()),
            ],
            ..Default::default()
        }
    }

    /// The TCE p.19 steel defender.
    fn defender() -> DatabaseCompanion {
        DatabaseCompanion {
            index: "steel-defender".into(),
            name: "Steel Defender".into(),
            class: reference("artificer", "Artificer"),
            level: 3,
            url: "tce:p19".into(),
            size: "Medium".into(),
            creature_type: "construct".into(),
            ac: vec![StatTerm::Flat(15)],
            hp: vec![
                StatTerm::Flat(2),
                StatTerm::OwnerAbility(Score::Int),
                StatTerm::OwnerClassLevel { per: 5 },
            ],
            speed: 40,
            skills: vec![
                CompanionSkill {
                    skill: Skill::Athletics,
                    base: 2,
                    pb_multiple: 1,
                },
                CompanionSkill {
                    skill: Skill::Perception,
                    base: 0,
                    pb_multiple: 2,
                },
            ],
            saves: vec![
                CompanionSave {
                    score: Score::Dex,
                    base: 1,
                    plus_pb: true,
                },
                CompanionSave {
                    score: Score::Con,
                    base: 2,
                    plus_pb: true,
                },
            ],
            passive_perception: vec![StatTerm::Flat(10), StatTerm::OwnerProficiencyTimes(2)],
            actions: vec![CompanionAction {
                name: "Force-Empowered Rend".into(),
                desc: String::new(),
                kind: ActionKind::Action,
                to_hit: Some(vec![StatTerm::OwnerSpellAttack]),
                damage: vec![CompanionDamage {
                    dice: "1d8".into(),
                    bonus: vec![StatTerm::OwnerProficiency],
                    damage_type: Some(crate::sheet::damage::DamageType::Force),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            command: CommandRule::LeashAfterOwner,
            summon: Some(SummonRule {
                action: ActionKind::Action,
                range_ft: 5,
                meter: None,
                slot_override: Some(1),
                recreate_on_long_rest: true,
            }),
            meters: vec![crate::sheet::meter::Meter::new(
                "Repair".into(),
                3,
                Default::default(),
            )],
            ..Default::default()
        }
    }

    fn owner(class: &str, level: i64) -> Character {
        let mut c = Character::new(
            "Owner".into(),
            level,
            HitPoints {
                current: 30,
                max: 30,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Ranger,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class(class);
        c.sync_proficiency_bonus();
        c
    }

    fn state(def: &DatabaseCompanion) -> Companion {
        Companion {
            index: def.index.clone(),
            name: def.name.clone(),
            owner_class: def.class.index.clone(),
            ..Default::default()
        }
    }

    #[test]
    fn drake_numbers_scale_with_the_owners_ranger_level() {
        let def = drake();

        let ranger8 = owner("ranger", 8);
        let s = CompanionStats::compute(&empty_corpus(), &def, &state(&def), &ranger8);
        assert_eq!(s.ac, 17, "AC 14 + PB (3)");
        assert_eq!(s.hp_max, 45, "5 + 5 x ranger level");
        assert_eq!(s.size, "Medium", "bond of fang and scale at 7th");
        assert_eq!(s.fly, Some(40), "wings at 7th: fly equals walk");

        let ranger6 = owner("ranger", 6);
        let s = CompanionStats::compute(&empty_corpus(), &def, &state(&def), &ranger6);
        assert_eq!(s.size, "Small", "no wings before 7th");
        assert_eq!(s.fly, None);

        let ranger20 = owner("ranger", 20);
        let s = CompanionStats::compute(&empty_corpus(), &def, &state(&def), &ranger20);
        assert_eq!(s.ac, 20, "AC 14 + PB (6)");
        assert_eq!(s.hp_max, 105, "5 + 5 x 20");
        assert_eq!(s.size, "Medium", "bond of fang and scale at 7");
        assert_eq!(s.fly, Some(40), "wings at 7: fly equals walk");
    }

    #[test]
    fn scaling_is_per_class_not_per_character() {
        // SRD phrasing is "five times your ranger level": a ranger 6 /
        // wizard 4 drake has 35 HP, not 55.
        let def = drake();
        let mut c = owner("ranger", 6);
        c.classes.classes.push(crate::sheet::class::Class::new(
            crate::sheet::class::Level(4),
            "wizard",
        ));
        c.sync_proficiency_bonus();
        let s = CompanionStats::compute(&empty_corpus(), &def, &state(&def), &c);
        assert_eq!(s.hp_max, 35);
    }

    #[test]
    fn defender_hp_reads_the_artificers_intelligence() {
        let def = defender();

        let mut c20 = owner("artificer", 20);
        c20.ability_scores.int.base = 20; // +5
        let s = CompanionStats::compute(&empty_corpus(), &def, &state(&def), &c20);
        assert_eq!(s.hp_max, 107, "2 + Int mod + 5 x artificer level");
        assert_eq!(s.ac, 15, "flat natural armor");
        assert_eq!(s.passive_perception, 22, "10 + PB x 2");
        assert_eq!(
            s.skills
                .iter()
                .find(|(sk, _)| *sk == Skill::Perception)
                .map(|(_, v)| *v),
            Some(12),
            "Perception +0 plus PB x 2"
        );
        assert_eq!(
            s.saves
                .iter()
                .find(|(sc, _)| *sc == Score::Con)
                .map(|(_, v)| *v),
            Some(8),
            "Con +2 plus PB"
        );

        let mut dumb = owner("artificer", 20);
        dumb.ability_scores.int.base = 10; // +0
        let s = CompanionStats::compute(&empty_corpus(), &def, &state(&def), &dumb);
        assert_eq!(s.hp_max, 102, "the Int term is the OWNER's modifier");
    }

    #[test]
    fn rend_uses_the_owning_classs_spell_attack_not_the_sheets_general_one() {
        let def = defender();
        let mut c = owner("artificer", 20);
        c.ability_scores.int.base = 20;
        c.ability_scores.str.base = 20;
        c.ability_modifier = Score::Str; // a sheet pinned to a melee modifier
        c.classes.classes[0].spellcasting_ability = Some(Score::Int);
        let to_hit = def.actions[0].to_hit.as_ref().expect("rend has an attack");
        assert_eq!(
            CompanionStats::eval(to_hit, &state(&def), &c),
            6 + 5,
            "PB + Int, not PB + Str"
        );
    }

    #[test]
    fn essence_drives_the_immunity() {
        let def = drake();
        let mut companion = state(&def);
        let ranger = owner("ranger", 8);
        assert!(
            CompanionStats::compute(&empty_corpus(), &def, &companion, &ranger)
                .damage_immunities
                .is_empty(),
            "no essence chosen yet"
        );
        companion.essence = Some(crate::sheet::damage::DamageType::Fire);
        assert_eq!(
            CompanionStats::compute(&empty_corpus(), &def, &companion, &ranger).damage_immunities,
            vec![crate::sheet::damage::DamageType::Fire]
        );
    }

    #[test]
    fn a_monster_backed_minion_plays_its_monster_row() {
        use crate::database::companion::StatBlock;
        use crate::database::reference::Edition;
        use std::path::Path;
        let corpus = crate::database::corpus::Corpus::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            Edition::Y2014,
        )
        .expect("vendored corpus loads");

        let def = DatabaseCompanion {
            index: "beast-masters-wolf".into(),
            name: "Wolf Companion".into(),
            class: reference("ranger", "Ranger"),
            level: 3,
            stat_block: StatBlock::Monster("wolf".into()),
            ..Default::default()
        };
        let mut companion = state(&def);
        let ranger = owner("ranger", 8);
        let s = CompanionStats::compute(&corpus, &def, &companion, &ranger);
        assert_eq!((s.ac, s.hp_max), (13, 11), "straight off the wolf block");
        assert_eq!((s.speed, s.size.as_str()), (40, "Medium"));
        assert_eq!(s.passive_perception, 13, "the row's own passive");
        assert_eq!(
            s.skills,
            vec![(Skill::Perception, 3), (Skill::Stealth, 4),],
            "the row's own skill totals, PB already baked in"
        );

        // Damage still rides the sheet's stored state.
        companion.damage_taken = 5;
        let s = CompanionStats::compute(&corpus, &def, &companion, &ranger);
        assert_eq!(s.hp_current, 6);

        // Its actions come from the monster row.
        let acts = actions_available(&corpus, &def, &companion, &ranger);
        assert_eq!(
            acts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            vec!["Bite"]
        );
        assert_eq!(acts[0].to_hit, Some(vec![StatTerm::Flat(4)]));
        assert_eq!(
            acts[0].damage[0].dice, "2d4+2",
            "the row's dice string rides verbatim"
        );

        // A zombie's immunities and senses come through too.
        let zombie = DatabaseCompanion {
            index: "thrall".into(),
            name: "Zombie Thrall".into(),
            class: reference("wizard", "Wizard"),
            level: 3,
            stat_block: StatBlock::Monster("zombie".into()),
            ..Default::default()
        };
        let s = CompanionStats::compute(&corpus, &zombie, &state(&zombie), &owner("wizard", 9));
        assert_eq!(s.darkvision_ft, 60);
        assert_eq!(
            s.damage_immunities,
            vec![crate::sheet::damage::DamageType::Poison]
        );
        assert_eq!(
            s.condition_immunities,
            vec![crate::sheet::condition::ConditionKind::Poisoned]
        );
    }

    #[test]
    fn gated_actions_and_meters_unlock_at_the_class_level() {
        let def = drake();
        assert_eq!(meter_gate(&def, "Summon Drake"), None, "always available");
        assert_eq!(meter_gate(&def, "Drake's Breath"), Some(11));

        let companion = state(&def);
        let names = |level: i64| -> Vec<String> {
            let c = owner("ranger", level);
            actions_available(&empty_corpus(), &def, &companion, &c)
                .iter()
                .map(|a| a.name.clone())
                .collect()
        };
        assert_eq!(names(8), vec!["Bite".to_string()]);
        assert_eq!(
            names(11),
            vec!["Bite".to_string(), "Drake's Breath".to_string()]
        );
    }
}
