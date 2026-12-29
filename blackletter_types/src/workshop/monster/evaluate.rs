//! The telemetry pass: `evaluate_monster` and the party overlay.

use super::*;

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
