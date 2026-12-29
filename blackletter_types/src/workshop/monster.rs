//! The Workshop's monster data model and balance evaluator.
//!
//! A `MonsterSpec` is the editor's document: the same fields a stat
//! block prints, but every trait that affects balance arrives as a
//! typed [`TraitEffect`] lever rather than prose, so the evaluator can
//! price it without parsing English. Prose-only traits survive as
//! `CustomProseOnly` and surface in the report as an `UnpricedTrait`
//! warning — the Workshop never silently prices what it cannot see.
//!
//! `evaluate_monster` is a pure function: spec in, weights in, party
//! snapshot in (possibly empty), `BalanceReport` out. No RNG, no IO,
//! no mutation — the GUI calls it on every keystroke, the CLI and MCP
//! server call it headless, and the calibration pipeline reuses its
//! core-stat math to build the regression features.

use std::str::FromStr;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::sheet::condition::ConditionKind;
use crate::sheet::damage::DamageType;
use crate::sheet::roll::Roll;
use crate::sheet::{AbilityScores, Score};

/// One defense line. The 13 SRD damage types plus the weapon-damage
/// qualifiers the corpus spells as prose ("bludgeoning, piercing, and
/// slashing from nonmagical weapons", "...that aren't silvered",
/// "damage from spells"). The Workshop types them because their EHP
/// value differs by tier and by party — a flat multiplier would price
/// poison immunity like nonmagical BPS resistance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum DamageDefense {
    Type(DamageType),
    /// "bludgeoning, piercing, and slashing from nonmagical attacks"
    NonmagicalBps,
    /// "...from nonmagical attacks that aren't silvered"
    NonmagicalBpsUnsilvered,
    /// "...from nonmagical attacks that aren't adamantine"
    NonmagicalBpsUnadamantine,
    /// "damage from spells" (the demon/resistance-to-spells line)
    DamageFromSpells,
}

impl DamageDefense {
    /// Parse one SRD resistance/immunity string
    /// ("bludgeoning, piercing, and slashing from nonmagical weapons",
    /// "poison", "psychic; bludgeoning from magic silvered weapons"...).
    /// Unrecognized text returns `None` so the importer can keep the
    /// raw string and flag it, never guess.
    #[must_use]
    pub fn parse_srd(text: &str) -> Option<Self> {
        let lower = text.trim().to_lowercase();
        // SRD rows join compound lines with ';' or 'and'; the BPS
        // phrases themselves contain "and", so match the whole phrase.
        if lower.contains("bludgeoning, piercing, and slashing") {
            if lower.contains("silvered") {
                return Some(Self::NonmagicalBpsUnsilvered);
            }
            if lower.contains("adamantine") {
                return Some(Self::NonmagicalBpsUnadamantine);
            }
            return Some(Self::NonmagicalBps);
        }
        if lower.contains("damage from spells") {
            return Some(Self::DamageFromSpells);
        }
        DamageType::ALL
            .iter()
            .find(|t| format!("{t:?}").eq_ignore_ascii_case(&lower))
            .map(|t| Self::Type(*t))
    }

    /// The damage types this line covers (BPS covers three).
    #[must_use]
    pub fn covers(&self) -> Vec<DamageType> {
        match self {
            Self::Type(t) => vec![*t],
            Self::NonmagicalBps
            | Self::NonmagicalBpsUnsilvered
            | Self::NonmagicalBpsUnadamantine => {
                vec![
                    DamageType::Bludgeoning,
                    DamageType::Piercing,
                    DamageType::Slashing,
                ]
            }
            Self::DamageFromSpells => vec![],
        }
    }
}

/// Resistances, immunities, vulnerabilities, condition immunities, and
/// save proficiencies — the defensive half of the block.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct DefenseProfile {
    pub resistances: Vec<DamageDefense>,
    pub immunities: Vec<DamageDefense>,
    pub vulnerabilities: Vec<DamageDefense>,
    pub condition_immunities: Vec<ConditionKind>,
    pub save_proficiencies: Vec<Score>,
    /// Skill proficiencies by SRD skill name ("Perception",
    /// "Stealth"). The printed bonus is derived (ability modifier +
    /// the CR's proficiency bonus), never stored.
    pub skill_proficiencies: Vec<String>,
}

/// Movement modes, in feet. `hover` is the SRD's `true` speed.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Speeds {
    pub walk: Option<i64>,
    pub climb: Option<i64>,
    pub swim: Option<i64>,
    pub fly: Option<i64>,
    pub burrow: Option<i64>,
    pub hover: bool,
}

impl Default for Speeds {
    fn default() -> Self {
        Self {
            walk: Some(30),
            climb: None,
            swim: None,
            fly: None,
            burrow: None,
            hover: false,
        }
    }
}

impl Speeds {
    /// The speed the block prints in its Speed line (fly if present,
    /// else walk) — the mockup's "Speed: 40 ft" cell.
    #[must_use]
    pub fn headline(&self) -> i64 {
        self.fly.or(self.walk).unwrap_or(0)
    }
}

/// A priced mechanical lever. Every trait the Workshop knows about
/// decomposes into these; the calibration pipeline (plan Phase 2) fits
/// one coefficient per lever against official SRD CRs, so the numbers
/// here are learned, not hand-waved.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TraitEffect {
    /// Pack Tactics, Reckless, Blood Frenzy: attacks land as if ~+3.5
    /// higher (the standard advantage value at average AC).
    AdvantageOnAttacks,
    /// Shadow Stealth, Flyby, Nimble Escape: a named effective-AC bump.
    EffectiveAcBonus(f32),
    /// Magic Resistance: advantage on saves against spells.
    MagicResistance,
    /// Legendary Resistance (n charges).
    LegendaryResistance(u8),
    /// Regeneration / Undead Fortitude-style sustain: hp per round over
    /// the 3-round baseline, with what suppresses it.
    Regeneration {
        hp_per_round: u16,
        suppressed_by: Vec<DamageType>,
    },
    /// Death Burst (Death Burst, Exploding Corpse): a save-or-half
    /// payload on the monster's death.
    DeathBurst {
        dice: Roll,
        dc: u8,
        targets_assumed: f32,
    },
    Flight,
    Burrow,
    Swim,
    /// Hard control the monster can impose (Stun, Paralyze, Restrain,
    /// Petrify riders) — priced as a lethality bump, flagged when the
    /// swinginess reads as a rocket tag.
    HardControlRider,
    /// Anything the Workshop carries but cannot price. The telemetry
    /// rail shows it as an `UNPRICED` pill so the author sees exactly
    /// what the CR math ignored.
    CustomProseOnly,
}

/// A named trait: prose for the block, typed effects for the engine.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct MonsterTrait {
    pub name: String,
    pub desc: String,
    pub effects: Vec<TraitEffect>,
}

/// What an action mechanically is. Multiattack is a container: its
/// `components` name other actions it chains (the evaluator sums those,
/// never the Multiattack line itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ActionKind {
    MeleeAttack,
    RangedAttack,
    SaveAoe,
    Multiattack,
    /// A no-damage effect (Grapple, Frightful Presence's fear rider
    /// alone). Priced through its rider, not its damage.
    Control,
}

/// One action / legendary action / recharge ability.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct MonsterAction {
    pub name: String,
    pub kind: ActionKind,
    /// Attack-roll bonus (attack actions).
    pub to_hit: Option<i8>,
    /// Save action: (ability, DC).
    pub save: Option<(Score, u8)>,
    pub damage: Option<Roll>,
    /// Damage type, for prevalence-weighted EHP math.
    pub damage_type: Option<DamageType>,
    /// "Recharge 5-6" -> Some(6): usable with probability 2/6 per round.
    pub recharge: Option<u8>,
    /// 1.0 single target; 2.0 is the default assumed for AoEs.
    pub targets_assumed: f32,
    /// Condition the action imposes (the swinginess/lethality flag).
    pub rider: Option<ConditionKind>,
    /// Multiattack only: names of the actions it chains.
    pub components: Vec<String>,
}

/// The editor's document: everything the Workshop knows about the
/// monster under construction.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct MonsterSpec {
    pub index: String,
    pub name: String,
    /// The CR the author is aiming for; the report compares against it.
    pub target_cr: f32,
    pub size: String,
    pub creature_type: String,
    pub abilities: AbilityScores,
    pub ac: u8,
    /// What sets the AC ("natural armor") — printed, never computed.
    pub ac_source: String,
    /// The HP dice expression (`10d10 + 30`); `sheet::Roll` is the
    /// engine's existing dice type and round-trips as its display text.
    pub hp_dice: Roll,
    pub speeds: Speeds,
    pub defenses: DefenseProfile,
    pub traits: Vec<MonsterTrait>,
    pub actions: Vec<MonsterAction>,
    pub legendary_actions: u8,
}

impl Default for MonsterSpec {
    fn default() -> Self {
        Self {
            index: String::new(),
            name: String::new(),
            target_cr: 1.0,
            size: "Medium".into(),
            creature_type: "beast".into(),
            abilities: AbilityScores::default(),
            ac: 13,
            ac_source: "natural armor".into(),
            hp_dice: Roll::from_str("1d8 + 0").unwrap_or_default(),
            speeds: Speeds::default(),
            defenses: DefenseProfile::default(),
            traits: Vec::new(),
            actions: Vec::new(),
            legendary_actions: 0,
        }
    }
}

impl MonsterSpec {
    /// Raw average HP from the dice expression (the mockup's "85").
    #[must_use]
    pub fn average_hp(&self) -> f32 {
        average_roll(&self.hp_dice)
    }

    /// The printed proficiency bonus for a CR (DMG Monster Proficiency
    /// by CR): the Workshop derives it instead of storing it.
    #[must_use]
    pub fn proficiency_for_cr(cr: f32) -> i8 {
        match cr {
            cr if cr < 5.0 => 2,
            cr if cr < 13.0 => 3,
            cr if cr < 17.0 => 4,
            cr if cr < 22.0 => 5,
            cr if cr < 26.0 => 6,
            cr if cr < 30.0 => 7,
            _ => 8,
        }
    }

    /// Every effect the traits carry, flattened.
    #[must_use]
    pub fn effects(&self) -> impl Iterator<Item = &TraitEffect> {
        self.traits.iter().flat_map(|t| t.effects.iter())
    }
}

/// Average value of a dice expression (`2d6+3` -> 10.0).
#[must_use]
mod evaluate;
pub use evaluate::*;
mod offense;
pub use offense::*;
#[cfg(all(test, feature = "serde"))]
mod band_tests;
#[cfg(all(test, feature = "serde"))]
mod fitted_tests;
#[cfg(all(test, feature = "serde"))]
mod party_offense_tests;
#[cfg(test)]
mod tests;

impl MonsterSpec {
    /// The stage-2 learned adjustment: the fitted CR budget for every
    /// tag the spec carries, split into the offensive and defensive
    /// log-space halves. Counts, not booleans — two legendary
    /// resistances are worth twice one. Defense tags (resistances,
    /// immunities, condition immunities, save profs) ride the
    /// defensive half; action/trait tags ride the offensive half.
    #[must_use]
    pub fn tag_log_adjustments(
        &self,
        weights: &crate::workshop::weights::BalanceWeights,
    ) -> (f32, f32) {
        let mut off = 0.0f32;
        let mut def = 0.0f32;
        // Mobility tags count once per monster: the max of the trait
        // count and the speed flag, matching the calibration
        // extractor (Spider Climb + a burrow speed is one burrow tag,
        // not two).
        let mut fly_tags = 0.0f32;
        let mut burrow_tags = 0.0f32;
        let mut swim_tags = 0.0f32;
        for effect in self.effects() {
            off += match effect {
                TraitEffect::AdvantageOnAttacks => weights.tag_advantage,
                TraitEffect::LegendaryResistance(n) => f32::from(*n) * weights.tag_legendary_res,
                TraitEffect::Regeneration { .. } => weights.tag_regeneration,
                TraitEffect::DeathBurst { .. } => weights.tag_death_burst,
                TraitEffect::Flight => {
                    fly_tags += 1.0;
                    0.0
                }
                TraitEffect::Burrow => {
                    burrow_tags += 1.0;
                    0.0
                }
                TraitEffect::Swim => {
                    swim_tags += 1.0;
                    0.0
                }
                TraitEffect::HardControlRider => weights.tag_hard_rider,
                _ => 0.0,
            };
        }
        // Defense tags: the corpus fit prices them per line.
        for d in &self.defenses.resistances {
            def += weights.tag_resistance(d);
        }
        for d in &self.defenses.immunities {
            def += weights.tag_immunity(d);
        }
        for d in &self.defenses.vulnerabilities {
            def -= weights.tag_resistance(d);
        }
        def += f32::from(self.defenses.condition_immunities.len() as u8)
            * weights.tag_condition_immunity;
        def += f32::from(self.defenses.save_proficiencies.len() as u8) * weights.tag_save_prof;
        // Mobility tags come from SPEEDS as well as trait prose — the
        // same rule the calibration extractor uses (a flying block
        // pays the flight budget whether or not it names a "Flight"
        // trait), and the same max(): one tag per monster.
        if self.speeds.fly.is_some() {
            fly_tags = fly_tags.max(1.0);
        }
        if self.speeds.burrow.is_some() {
            burrow_tags = burrow_tags.max(1.0);
        }
        if self.speeds.swim.is_some() {
            swim_tags = swim_tags.max(1.0);
        }
        off += fly_tags * weights.tag_flight
            + burrow_tags * weights.tag_burrow
            + swim_tags * weights.tag_swim;
        (off, def)
    }
}

/// CR -> tier index (0 = Tier 1, 1 = Tier 2, 2 = Tier 3+). Tier decay
/// is why the same resistance is a monster-slayer at CR 3 and nearly
/// free at CR 15.
#[must_use]
pub fn cr_to_tier(cr: f32) -> usize {
    match cr {
        cr if cr < 5.0 => 0,
        cr if cr < 11.0 => 1,
        _ => 2,
    }
}

/// Re-read the defenses against the party's actual damage output and
/// check one-shot risk against the squishiest member.
impl MonsterSpec {
    /// The biggest single-hit expected damage the block can put on one
    /// target in one action (recharge abilities included at full value
    /// — the guardrail cares about the worst round, not the average).
    #[must_use]
    pub fn max_single_hit_avg(&self) -> Option<(String, f32)> {
        self.actions
            .iter()
            .filter_map(|a| {
                let avg = a.damage.as_ref().map_or(0.0, |d| average_roll(d)) * a.targets_assumed;
                if avg > 0.0 {
                    Some((a.name.clone(), avg))
                } else {
                    None
                }
            })
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    }
}
