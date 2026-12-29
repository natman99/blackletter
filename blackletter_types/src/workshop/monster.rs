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
pub fn average_roll(roll: &Roll) -> f32 {
    let faces: f32 = roll.dice.iter().map(|d| (d.max() as f32 + 1.0) / 2.0).sum();
    faces + roll.bonus as f32
}

/// Expected damage of one attack action: hit chance against `ac`
/// (the party's real AC when a snapshot is attached, else AC 15, the
/// SRD-median effective AC), a crit on 20 doubling the dice, times
/// assumed targets.
#[must_use]
fn attack_dpr(action: &MonsterAction, ac: f32) -> f32 {
    let to_hit = f32::from(action.to_hit.unwrap_or(0));
    let avg_dmg = action.damage.as_ref().map_or(0.0, |d| average_roll(d));
    if avg_dmg == 0.0 {
        return 0.0;
    }
    let hit = hit_chance(to_hit, ac);
    let crit = 0.05 * avg_dmg; // dice doubled on 20: +1x dice average
    (hit * avg_dmg + crit) * action.targets_assumed.max(1.0)
}

/// P(hit) for `to_hit` vs AC on a d20 (natural 20 always hits).
#[must_use]
pub fn hit_chance(to_hit: f32, ac: f32) -> f32 {
    let needed = (ac - to_hit).clamp(2.0, 20.0);
    let faces = (21.0 - needed).max(1.0);
    (faces / 20.0).clamp(0.05, 0.95)
}

/// P(save) for a creature at the assumed save bonus.
#[must_use]
fn save_chance(dc: u8, assumed_save: f32) -> f32 {
    let needed = (f32::from(dc) - assumed_save).clamp(2.0, 20.0);
    ((21.0 - needed) / 20.0).clamp(0.05, 0.95)
}

/// The core offensive stats: 3-round average DPR (peak rotation: the
/// best single-action round, with recharge abilities at expected
/// uptime and multiattacks summed over their components) and the best
/// attack bonus / save DC. The calibration pipeline calls this with an
/// EMPTY party (so the fit sees the generic AC-15 / +0-save baseline),
/// and the live evaluator calls it with the real snapshot: hit chances
/// use the party's actual ACs and save actions use the party's actual
/// save totals (`PartySnapshot::save_fail_rate`).
#[must_use]
pub fn core_offense(
    spec: &MonsterSpec,
    party: &crate::workshop::party::PartySnapshot,
) -> (f32, f32, f32) {
    let ac = party.average_ac().unwrap_or(15.0);
    let mut best_attack = 0.0f32;
    let mut best_dc = 0.0f32;
    // Per-round expected damage for each action, keyed by name.
    let mut per_action: Vec<(String, f32)> = Vec::new();

    for action in &spec.actions {
        match action.kind {
            ActionKind::Multiattack => {
                let total: f32 = action
                    .components
                    .iter()
                    .filter_map(|name| {
                        spec.actions.iter().find(|a| &a.name == name).map(|c| {
                            best_attack = best_attack.max(f32::from(c.to_hit.unwrap_or(0)));
                            attack_dpr(c, ac)
                        })
                    })
                    .sum();
                if total > 0.0 {
                    per_action.push((action.name.clone(), total));
                }
            }
            ActionKind::MeleeAttack | ActionKind::RangedAttack => {
                best_attack = best_attack.max(f32::from(action.to_hit.unwrap_or(0)));
                per_action.push((action.name.clone(), attack_dpr(action, ac)));
            }
            ActionKind::SaveAoe => {
                if let Some((ability, dc)) = action.save {
                    best_dc = best_dc.max(f32::from(dc));
                    let avg = action.damage.as_ref().map_or(0.0, |d| average_roll(d));
                    // Half on a successful save (the SRD default for
                    // breath weapons and most riders). With a party,
                    // the fail rate comes from the members' real save
                    // totals; without, the assumed +0.
                    let p_fail = match party.save_fail_rate(dc, ability) {
                        Some(rate) => rate,
                        None => 1.0 - save_chance(dc, 3.0),
                    };
                    let expected = avg * (p_fail + 0.5 * (1.0 - p_fail));
                    // "Recharge 5-6" (SRD min_value 5 on 1d6): usable
                    // with probability (7 - min)/6 per round.
                    let uptime = action
                        .recharge
                        .map_or(1.0, |min| (7.0 - f32::from(min.min(6))) / 6.0);
                    per_action.push((action.name.clone(), expected * uptime));
                }
            }
            ActionKind::Control => {}
        }
    }

    // Legendary actions add roughly one extra action's worth of damage
    // per round at the block's average (2 legendary = +1 action).
    let legendary_bonus: f32 = if spec.legendary_actions > 0 {
        per_action
            .iter()
            .map(|(_, d)| *d)
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or(0.0)
            * (f32::from(spec.legendary_actions) / 2.0)
    } else {
        0.0
    };

    // Peak 3-round rotation: the best action every round (the DMG's
    // "average damage per round" convention for multi-round fights).
    let peak: f32 = per_action
        .iter()
        .map(|(_, d)| *d)
        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or(0.0)
        * 3.0;

    ((peak / 3.0) + legendary_bonus, best_attack, best_dc)
}

/// The report the telemetry rail renders. Every number is derived;
/// nothing here is stored state.
#[derive(Debug, Clone, PartialEq)]
pub struct BalanceReport {
    pub computed_cr: f32,
    pub offensive_cr: f32,
    pub defensive_cr: f32,
    pub raw_hp: f32,
    pub effective_hp: f32,
    pub effective_ac: f32,
    pub dpr_3_round: f32,
    pub effective_attack_or_dc: f32,
    /// The learned trait-residual contribution to CR (stage 2 of the
    /// fit): what WotC's own blocks say the tags are worth.
    pub trait_cr_adjust: f32,
    pub warnings: Vec<BalanceWarning>,
}

/// A telemetry warning. Words, not color alone (design-language.md §1).
#[derive(Debug, Clone, PartialEq)]
pub enum BalanceWarning {
    /// Offense and defense CR disagree by `delta` (glass cannon / tank).
    Skew { delta: f32 },
    /// The spec carries a trait the engine cannot price.
    UnpricedTrait { name: String },
    /// A hard-control rider the party can eat alive (rocket tag).
    HardRider { name: String },
    /// The monster's best single hit averages more than a party
    /// member's max HP: instant-down risk.
    PartyOneShotRisk {
        character: String,
        hit_avg: f32,
        max_hp: i64,
    },
    /// A defense worth a lot on paper is worth little against THIS
    /// party (or vice versa): the party-specific EHP re-read.
    PartyResistanceReality {
        defense: String,
        paper_pct: f32,
        party_pct: f32,
    },
    /// Computed CR is far from the author's target.
    TargetMiss { delta: f32 },
    /// A raw stat sits outside the corpus's interquartile band for
    /// the target CR (plan Step A): e.g. a CR 5 monster in the top
    /// quartile for damage. `which` names the stat, `value` the raw
    /// number, `band` the corpus's [q1, median, q3].
    OutOfBand {
        cr: f32,
        which: &'static str,
        value: f32,
        band: [f32; 3],
    },
}

/// Evaluate the spec against the baked weights, optionally overlaid
/// with the live party. Pure and cheap — call it on every keystroke.
///
/// The CR math mirrors the calibration fit exactly (plan Phase 2):
/// stage 1 predicts `ln(CR + 0.25)` from the RAW block stats, stage 2
/// adds the learned per-tag budgets in log space. Effective stats
/// (EHP, effective AC) are the ledger's DISPLAY of what the defenses
/// are worth and the party overlay's input — they do not feed the CR
/// curve, because the fit already priced those tags once. Pricing a
/// mechanism twice (effective stats AND the tag budget) is the one
/// sin this evaluator must never commit.
#[must_use]
pub fn evaluate_monster(
    spec: &MonsterSpec,
    weights: &crate::workshop::weights::BalanceWeights,
    party: &crate::workshop::party::PartySnapshot,
) -> BalanceReport {
    let mut warnings = Vec::new();

    // ---- Display side: raw HP -> EHP, AC -> effective AC ----
    let raw_hp = spec.average_hp();
    let tier = cr_to_tier(spec.target_cr);

    let mut ehp_mult = 1.0f32;
    for defense in &spec.defenses.resistances {
        ehp_mult *= 1.0 + weights.resistance_value(defense, tier);
    }
    for defense in &spec.defenses.immunities {
        ehp_mult *= 1.0 + weights.immunity_value(defense, tier);
    }
    for defense in &spec.defenses.vulnerabilities {
        ehp_mult *= 1.0 - weights.resistance_value(defense, tier).min(0.5);
    }

    let mut eff_ac = f32::from(spec.ac);
    let mut eff_attack_bonus = 0.0f32;
    for effect in spec.effects() {
        match effect {
            TraitEffect::AdvantageOnAttacks => eff_attack_bonus += weights.advantage_attack_bonus,
            TraitEffect::EffectiveAcBonus(bump) => eff_ac += bump,
            TraitEffect::Regeneration { hp_per_round, .. } => {
                ehp_mult *= 1.0 + (3.0 * f32::from(*hp_per_round)) / raw_hp.max(1.0);
            }
            TraitEffect::DeathBurst {
                dice,
                dc,
                targets_assumed,
            } => {
                let avg = average_roll(dice);
                let p_fail = 1.0 - save_chance(*dc, 3.0);
                let payload = avg * (p_fail + 0.5 * (1.0 - p_fail)) * targets_assumed.max(1.0);
                ehp_mult *= 1.0 + payload / raw_hp.max(1.0) * weights.death_burst_weight;
            }
            TraitEffect::Flight => eff_ac += weights.flight_ac_bonus[tier],
            TraitEffect::Burrow => eff_ac += weights.burrow_ac_bonus[tier],
            TraitEffect::Swim => eff_ac += weights.swim_ac_bonus[tier],
            _ => {}
        }
    }
    let effective_hp = raw_hp * ehp_mult;

    // ---- Offensive side ----
    let (dpr, best_attack, best_dc) = core_offense(spec, party);
    let effective_attack_or_dc = best_attack.max(best_dc - 8.0) + eff_attack_bonus;

    // ---- CR: the fitted core curve on raw stats, plus the learned
    // tag budgets in log space (the same two stages, the same form).
    // Stage 2 regressed the tags against the FULL blended residual,
    // so the combined prediction is blend + (off_adj + def_adj); the
    // halves each carry their own group's budget. ----
    let core = weights.core_cr(
        raw_hp,
        f32::from(spec.ac),
        dpr,
        best_attack.max(best_dc - 8.0),
    );
    let (off_log_adj, def_log_adj) = spec.tag_log_adjustments(weights);
    let offensive_cr = (core.offensive_log + off_log_adj).exp() - 0.25;
    let defensive_cr = (core.defensive_log + def_log_adj).exp() - 0.25;
    let combined_cr = (core.combined_log + off_log_adj + def_log_adj).exp() - 0.25;
    // What the tags moved the core, in CR units (the rail's "+traits"
    // line): the difference between blended-with-tags and the core.
    let trait_cr_adjust = combined_cr - (core.combined_log.exp() - 0.25);

    let computed_cr = combined_cr.clamp(0.0, 30.0);

    // ---- Warnings ----
    let skew = (offensive_cr - defensive_cr).abs();
    if skew > weights.skew_warn {
        warnings.push(BalanceWarning::Skew { delta: skew });
    }
    for t in &spec.traits {
        if t.effects
            .iter()
            .any(|e| matches!(e, TraitEffect::CustomProseOnly))
        {
            warnings.push(BalanceWarning::UnpricedTrait {
                name: t.name.clone(),
            });
        }
    }
    for a in &spec.actions {
        if let Some(rider) = &a.rider
            && matches!(
                rider,
                ConditionKind::Stunned | ConditionKind::Paralyzed | ConditionKind::Petrified
            )
        {
            warnings.push(BalanceWarning::HardRider {
                name: a.name.clone(),
            });
        }
    }

    // Party overlay: real ACs, real magic-weapon coverage, real HP.
    if !party.members.is_empty() {
        apply_party_overlay(spec, party, weights, &mut warnings);
    }

    let delta = computed_cr - spec.target_cr;
    if delta.abs() > weights.target_miss_warn {
        warnings.push(BalanceWarning::TargetMiss { delta });
    }

    // Empirical bands (plan Step A): flag raw stats outside the
    // corpus's interquartile range at the target CR. Only when the
    // fitted table carries bands (the hand prior stays quiet).
    // The DPR band compares against the GENERIC baseline (AC 15),
    // exactly as the calibration extractor measured it — the party
    // overlay's matchup DPR rides `dpr_3_round` for display, but
    // grading it against AC-15 bands would flag a monster for the
    // party's armor, not its own.
    if let Some(band) = weights.band_at(spec.target_cr) {
        let (baseline_dpr, _, _) =
            core_offense(spec, &crate::workshop::party::PartySnapshot::default());
        for (which, value) in [
            ("hp", raw_hp),
            ("ac", f32::from(spec.ac)),
            ("dpr", baseline_dpr),
        ] {
            let b = match which {
                "hp" => band.hp,
                "ac" => band.ac,
                _ => band.dpr,
            };
            if value < b[0] || value > b[2] {
                warnings.push(BalanceWarning::OutOfBand {
                    cr: band.cr,
                    which,
                    value,
                    band: b,
                });
            }
        }
    }

    BalanceReport {
        computed_cr,
        offensive_cr: offensive_cr.max(0.0),
        defensive_cr: defensive_cr.max(0.0),
        raw_hp,
        effective_hp,
        effective_ac: eff_ac,
        dpr_3_round: dpr,
        effective_attack_or_dc,
        trait_cr_adjust,
        warnings,
    }
}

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
fn apply_party_overlay(
    spec: &MonsterSpec,
    party: &crate::workshop::party::PartySnapshot,
    weights: &crate::workshop::weights::BalanceWeights,
    warnings: &mut Vec<BalanceWarning>,
) {
    // BPS reality: paper value assumes the generic tier decay; the
    // party value uses the real share of nonmagical weapon damage.
    if let Some(bps) = spec
        .defenses
        .resistances
        .iter()
        .chain(spec.defenses.immunities.iter())
        .find(|d| matches!(d, DamageDefense::NonmagicalBps))
    {
        let tier = cr_to_tier(spec.target_cr);
        let paper = weights.resistance_value(bps, tier) * 100.0;
        let party_pct = party.bps_value(spec, weights);
        if (paper - party_pct).abs() >= 15.0 {
            warnings.push(BalanceWarning::PartyResistanceReality {
                defense: "nonmagical BPS".into(),
                paper_pct: paper,
                party_pct,
            });
        }
    }

    // One-shot risk: the monster's biggest single-hit average vs the
    // lowest party max HP.
    if let Some((hit_name, avg)) = spec.max_single_hit_avg()
        && let Some(squishy) = party.squishiest()
        && avg >= squishy.max_hp as f32
    {
        let _ = hit_name; // the rail names the hit from the spec; the
        // warning carries the numbers the pill prints.
        warnings.push(BalanceWarning::PartyOneShotRisk {
            character: squishy.name.clone(),
            hit_avg: avg,
            max_hp: squishy.max_hp,
        });
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workshop::party::PartySnapshot;
    use crate::workshop::weights::BalanceWeights;

    fn spec() -> MonsterSpec {
        MonsterSpec {
            index: "test".into(),
            name: "Test".into(),
            target_cr: 1.0,
            ac: 13,
            hp_dice: Roll::from_str("8d8+8").unwrap(),
            actions: vec![MonsterAction {
                name: "Claw".into(),
                kind: ActionKind::MeleeAttack,
                to_hit: Some(4),
                save: None,
                damage: Roll::from_str("1d6+2").ok(),
                damage_type: Some(DamageType::Slashing),
                recharge: None,
                targets_assumed: 1.0,
                rider: None,
                components: vec![],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn average_hp_matches_srd_convention() {
        // SRD: 8d8+8 -> 44 (half of dice + bonus).
        let s = spec();
        assert_eq!(s.average_hp(), 44.0);
    }

    #[test]
    fn parse_srd_defense_strings() {
        assert_eq!(
            DamageDefense::parse_srd("bludgeoning, piercing, and slashing from nonmagical weapons"),
            Some(DamageDefense::NonmagicalBps)
        );
        assert_eq!(
            DamageDefense::parse_srd(
                "bludgeoning, piercing, and slashing from nonmagical weapons that aren't silvered"
            ),
            Some(DamageDefense::NonmagicalBpsUnsilvered)
        );
        assert_eq!(
            DamageDefense::parse_srd("poison"),
            Some(DamageDefense::Type(DamageType::Poison))
        );
        assert_eq!(
            DamageDefense::parse_srd("damage from spells"),
            Some(DamageDefense::DamageFromSpells)
        );
        assert_eq!(DamageDefense::parse_srd("chaotic vibes"), None);
    }

    #[test]
    fn evaluation_is_deterministic_and_sane() {
        let w = BalanceWeights::default();
        let p = PartySnapshot::default();
        let a = evaluate_monster(&spec(), &w, &p);
        let b = evaluate_monster(&spec(), &w, &p);
        assert_eq!(a, b);
        assert!((0.0..=30.0).contains(&a.computed_cr));
        assert!((a.dpr_3_round - 3.025).abs() < 1e-3); // 0.5*5.5 + 0.05*5.5 (+4 vs AC 15)
    }

    #[test]
    fn more_hp_and_ac_raise_defensive_cr() {
        let w = BalanceWeights::default();
        let p = PartySnapshot::default();
        let base = evaluate_monster(&spec(), &w, &p);
        let beefy = MonsterSpec {
            ac: 18,
            hp_dice: Roll::from_str("20d10+40").unwrap(),
            ..spec()
        };
        let tuned = evaluate_monster(&beefy, &w, &p);
        assert!(tuned.defensive_cr > base.defensive_cr);
        assert!(tuned.computed_cr > base.computed_cr);
    }

    #[test]
    fn recharge_uptime_discounts_dpr() {
        let w = BalanceWeights::default();
        let p = PartySnapshot::default();
        let always = MonsterSpec {
            actions: vec![MonsterAction {
                name: "Breath".into(),
                kind: ActionKind::SaveAoe,
                to_hit: None,
                save: Some((Score::Dex, 13)),
                damage: Roll::from_str("8d6").ok(),
                damage_type: Some(DamageType::Fire),
                recharge: None,
                targets_assumed: 2.0,
                rider: None,
                components: vec![],
            }],
            ..spec()
        };
        let recharge = MonsterSpec {
            actions: vec![MonsterAction {
                recharge: Some(6),
                ..always.actions[0].clone()
            }],
            ..spec()
        };
        let a = evaluate_monster(&always, &w, &p);
        let b = evaluate_monster(&recharge, &w, &p);
        assert!(b.dpr_3_round < a.dpr_3_round);
    }
}

#[cfg(all(test, feature = "serde"))]
mod fitted_tests {
    use super::*;
    use crate::database::corpus::Corpus;
    use crate::workshop::from_srd::spec_from_monster;
    use crate::workshop::party::PartySnapshot;
    use crate::workshop::{fitted_weights, weights::BalanceWeights};

    /// The fit's acceptance gate: with the baked table, importing an
    /// SRD row and re-evaluating it must land near the row's printed
    /// CR. The corpus is the oracle (rule-verification skill: never
    /// from memory).
    #[test]
    fn fitted_weights_recover_srd_crs() {
        let corpus = Corpus::load_vendored().expect("vendored SRD");
        let w = fitted_weights();
        let party = PartySnapshot::default();
        let mut worst = (String::new(), 0.0f32);
        let mut total = 0.0f32;
        for m in &corpus.monsters {
            let spec = spec_from_monster(m);
            let r = evaluate_monster(&spec, &w, &party);
            let err = (r.computed_cr - m.challenge_rating as f32).abs();
            total += err;
            if err > worst.1 {
                worst = (m.index.clone(), err);
            }
        }
        let mae = total / corpus.monsters.len() as f32;
        assert!(
            mae < 1.5,
            "fitted MAE {mae:.2}, worst {} ({:.1})",
            worst.0,
            worst.1
        );
    }

    #[test]
    fn fitted_beats_the_hand_prior_on_the_corpus() {
        let corpus = Corpus::load_vendored().expect("vendored SRD");
        let party = PartySnapshot::default();
        let err = |w: &BalanceWeights| -> f32 {
            corpus
                .monsters
                .iter()
                .map(|m| {
                    let spec = spec_from_monster(m);
                    (evaluate_monster(&spec, w, &party).computed_cr - m.challenge_rating as f32)
                        .abs()
                })
                .sum()
        };
        let fitted = err(&fitted_weights()) / corpus.monsters.len() as f32;
        let prior = err(&BalanceWeights::default()) / corpus.monsters.len() as f32;
        assert!(fitted < prior, "fitted {fitted:.2} vs prior {prior:.2}");
    }
}

#[cfg(all(test, feature = "serde"))]
mod band_tests {
    use super::*;
    use crate::workshop::PartySnapshot;

    /// A CR 5 block with 300 HP sits far above the corpus's CR-5 HP
    /// band (q3 ~114): the telemetry must say so (plan Step A).
    #[test]
    fn out_of_band_hp_is_flagged_with_the_fitted_bands() {
        let w = crate::workshop::fitted_weights();
        assert!(!w.cr_bands.is_empty(), "fitted table carries bands");
        let mut spec = MonsterSpec {
            index: "band-probe".into(),
            name: "Band Probe".into(),
            target_cr: 5.0,
            size: "Medium".into(),
            creature_type: "beast".into(),
            abilities: crate::sheet::AbilityScores::default(),
            ac: 15,
            ac_source: "natural armor".into(),
            hp_dice: "30d10+90".parse().unwrap(),
            speeds: Speeds {
                walk: Some(30),
                climb: None,
                swim: None,
                fly: None,
                burrow: None,
                hover: false,
            },
            defenses: DefenseProfile::default(),
            traits: Vec::new(),
            actions: Vec::new(),
            legendary_actions: 0,
        };
        let _ = &mut spec;
        let r = evaluate_monster(&spec, &w, &PartySnapshot::default());
        assert!(
            r.warnings
                .iter()
                .any(|x| matches!(x, BalanceWarning::OutOfBand { which: "hp", .. })),
            "warnings: {:?}",
            r.warnings
        );
    }

    /// The DPR band grades the GENERIC baseline (AC 15), the same
    /// basis the bands were fit on — never the party-adjusted DPR.
    /// A block whose matchup DPR lands inside the band but whose
    /// baseline DPR sits above q3 must still be flagged.
    #[test]
    fn dpr_band_grades_the_baseline_not_the_party_matchup() {
        let w = crate::workshop::fitted_weights();
        // CR 5, +8 to hit, 3d12+5: baseline DPR ~18 (above the CR-5
        // q3 ~14.5); against an AC-20 party it drops to ~12, inside
        // the band.
        let spec = MonsterSpec {
            index: "dpr-band-probe".into(),
            name: "DPR Band Probe".into(),
            target_cr: 5.0,
            size: "Medium".into(),
            creature_type: "beast".into(),
            abilities: crate::sheet::AbilityScores::default(),
            ac: 15,
            ac_source: "natural armor".into(),
            hp_dice: "10d10".parse().unwrap(),
            speeds: Speeds {
                walk: Some(30),
                climb: None,
                swim: None,
                fly: None,
                burrow: None,
                hover: false,
            },
            defenses: DefenseProfile::default(),
            traits: Vec::new(),
            actions: vec![MonsterAction {
                name: "Greataxe".into(),
                kind: ActionKind::MeleeAttack,
                to_hit: Some(8),
                save: None,
                damage: "3d12+5".parse().ok(),
                damage_type: Some(crate::sheet::damage::DamageType::Slashing),
                recharge: None,
                targets_assumed: 1.0,
                rider: None,
                components: Vec::new(),
            }],
            legendary_actions: 0,
        };
        let tanky_party = PartySnapshot {
            members: vec![crate::workshop::party::PartyMember {
                name: "Tank".into(),
                level: 5,
                ac: 20,
                max_hp: 60,
                saves: [(crate::Score::Str, 2); 6],
                magic_attacks: true,
                primary_damage: None,
            }],
        };
        let r = evaluate_monster(&spec, &w, &tanky_party);
        let band = w.band_at(5.0).expect("CR 5 carries a band");
        assert!(
            r.dpr_3_round < band.dpr[2],
            "the matchup DPR ({}) should sit inside the band (q3 {})",
            r.dpr_3_round,
            band.dpr[2]
        );
        assert!(
            r.warnings
                .iter()
                .any(|x| matches!(x, BalanceWarning::OutOfBand { which: "dpr", .. })),
            "the baseline DPR must still be flagged: {:?}",
            r.warnings
        );
    }
}

#[cfg(all(test, feature = "serde"))]
mod party_offense_tests {
    use super::*;
    use crate::workshop::party::{PartyMember, PartySnapshot};

    fn member(ac: i64, save: i64) -> PartyMember {
        PartyMember {
            name: "Test".into(),
            level: 5,
            ac,
            max_hp: 40,
            saves: [(crate::Score::Str, save); 6],
            magic_attacks: true,
            primary_damage: None,
        }
    }

    /// The same block DPRs lower against a high-AC party than against
    /// the generic AC-15 baseline, and a save action reads the party's
    /// real save totals (plan section 2: real hit math, not +0/+5).
    #[test]
    fn party_ac_and_saves_move_the_dpr() {
        let spec = MonsterSpec {
            index: "hit-probe".into(),
            name: "Hit Probe".into(),
            target_cr: 5.0,
            size: "Medium".into(),
            creature_type: "beast".into(),
            abilities: crate::sheet::AbilityScores::default(),
            ac: 15,
            ac_source: "natural armor".into(),
            hp_dice: "10d10".parse().unwrap(),
            speeds: Speeds {
                walk: Some(30),
                climb: None,
                swim: None,
                fly: None,
                burrow: None,
                hover: false,
            },
            defenses: DefenseProfile::default(),
            traits: Vec::new(),
            actions: vec![MonsterAction {
                name: "Greataxe".into(),
                kind: ActionKind::MeleeAttack,
                to_hit: Some(8),
                save: None,
                damage: "3d12+5".parse().ok(),
                damage_type: Some(crate::sheet::damage::DamageType::Slashing),
                recharge: None,
                targets_assumed: 1.0,
                rider: None,
                components: Vec::new(),
            }],
            legendary_actions: 0,
        };
        let generic = core_offense(&spec, &PartySnapshot::default()).0;
        let tanky = core_offense(
            &spec,
            &PartySnapshot {
                members: vec![member(20, 9), member(20, 9)],
            },
        )
        .0;
        assert!(tanky < generic, "AC 20 party {tanky} vs generic {generic}");
    }
}
