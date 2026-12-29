//! Balance weights: the constants the evaluator prices defenses,
//! traits, and the core CR curve with.
//!
//! The defaults here are hand-set to approximate the DMG's CR tables
//! (the shape everyone knows: ~45 HP / AC 13 is CR 1, ~100 DPR is CR
//! 20). The `blackletter_cli calibrate` pipeline (monster-workshop-plan
//! Phase 2) fits these against the 334-row SRD corpus — two-stage ridge
//! over the real blocks, residuals to tags — and `--emit` rewrites this
//! file with the learned table. Until a fit is baked, the defaults keep
//! the evaluator honest: every number is a documented prior, not a
//! magic constant.

use crate::sheet::damage::DamageType;
use crate::workshop::monster::DamageDefense;

/// Per-tier values (index 0 = Tier 1 / CR < 5, 1 = Tier 2 / CR < 11,
/// 2 = Tier 3+). Tier decay is the whole reason a flat multiplier
/// fails: nonmagical BPS resistance is a party-killer at CR 3 and
/// nearly free once the fighter has a +1 sword.
pub const DEFAULT_TIER_VALUES: [[f32; 3]; 14] = [
    // Acid, Cold, Fire, Lightning (common energy):
    [0.15, 0.10, 0.05],
    [0.15, 0.10, 0.05],
    [0.15, 0.10, 0.05],
    [0.15, 0.10, 0.05],
    // Force, Necrotic, Radiant, Thunder (rarer school damage):
    [0.10, 0.08, 0.05],
    [0.10, 0.08, 0.05],
    [0.10, 0.08, 0.05],
    [0.10, 0.08, 0.05],
    // Poison, Psychic (rare player output):
    [0.05, 0.03, 0.02],
    [0.05, 0.03, 0.02],
    // Plain Bludgeoning / Piercing / Slashing (magic weapons are the
    // norm by Tier 2):
    [0.10, 0.05, 0.02],
    [0.10, 0.05, 0.02],
    [0.10, 0.05, 0.02],
    // Nonmagical BPS: the tier-decay poster child.
    [0.50, 0.25, 0.05],
];

/// Everything `evaluate_monster` reads. Plain f32s so the calibration
/// pipeline can emit this struct as a const block.
#[derive(Debug, Clone, PartialEq)]
pub struct BalanceWeights {
    // ---- core curve (stage 1 fit) ----
    /// defensive_cr = d0 + d1*ln(hp+1) + d2*(ac-10)
    pub def_const: f32,
    pub def_hp: f32,
    pub def_ac: f32,
    /// offensive_cr = o0 + o1*ln(dpr+1) + o2*eff_attack
    pub off_const: f32,
    pub off_dpr: f32,
    pub off_attack: f32,
    /// Quadratic terms (the corpus curve is convex in log space: a
    /// purely linear fit compresses high CRs).
    pub def_hp2: f32,
    pub off_dpr2: f32,

    // ---- defense pricing ----
    /// Per-damage-type resistance value by tier (EHP fraction added);
    /// row order: Acid, Cold, Fire, Lightning, Force, Necrotic,
    /// Radiant, Thunder, Poison, Psychic, Bludgeoning, Piercing,
    /// Slashing, then NonmagicalBps.
    pub tier_values: [[f32; 3]; 14],
    /// Immunity is worth roughly double resistance (the SRD's own
    /// blocks price it that way).
    pub immunity_factor: f32,
    /// "damage from spells" (EHP fraction by tier).
    pub spells_resist_tier: [f32; 3],
    /// Silvered/adamantine variants are conditional on party gear.
    pub bps_conditional_discount: f32,

    // ---- trait levers ----
    pub advantage_attack_bonus: f32,
    pub magic_resistance_cr: f32,
    pub legendary_resistance_cr: [f32; 3],
    pub death_burst_weight: f32,
    pub flight_ac_bonus: [f32; 3],
    pub burrow_ac_bonus: [f32; 3],
    pub swim_ac_bonus: [f32; 3],
    pub hard_rider_cr: f32,
    pub hard_condition_immunity_cr: f32,
    pub soft_condition_immunity_cr: f32,
    pub save_prof_cr: f32,

    // ---- cross-stage couplings ----
    pub offense_accuracy_cr: f32,
    pub defense_ehp_cr: f32,

    // ---- stage-2 tag residuals (learned CR budget per tag) ----
    pub tag_advantage: f32,
    pub tag_legendary_res: f32,
    pub tag_regeneration: f32,
    pub tag_death_burst: f32,
    pub tag_flight: f32,
    pub tag_burrow: f32,
    pub tag_swim: f32,
    pub tag_hard_rider: f32,
    /// Defense-side stage-2 budgets: per-line CR for resistances and
    /// immunities (the fit learns one per damage class), condition
    /// immunities, and save proficiencies.
    pub tag_resist_common: f32,
    pub tag_resist_rare: f32,
    pub tag_resist_bps: f32,
    pub tag_condition_immunity: f32,
    pub tag_save_prof: f32,

    // ---- warning thresholds ----
    pub skew_warn: f32,
    pub target_miss_warn: f32,

    /// Empirical per-CR bands from the corpus (plan Step A): median
    /// and interquartile range for HP, AC, and DPR at each printed
    /// CR. The evaluator flags a spec whose raw stats sit outside the
    /// band for its target CR ("95th percentile damage" reads as
    /// above the band). Empty in the hand prior; `calibrate --emit`
    /// bakes the corpus's own bands.
    pub cr_bands: &'static [CrBand],
}

/// One CR's empirical band. `hp`/`ac`/`dpr` are `[q1, median, q3]`
/// over the corpus rows printed at that CR.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrBand {
    pub cr: f32,
    pub hp: [f32; 3],
    pub ac: [f32; 3],
    pub dpr: [f32; 3],
}

impl Default for BalanceWeights {
    fn default() -> Self {
        Self {
            // The prior is in the fit's log space (each half predicts
            // ln(CR + 0.25)); these approximate the DMG curve shape
            // and the `monster calibrate` fit replaces them with the
            // corpus's own numbers in `fitted.rs`.
            def_const: -3.6,
            def_hp: 0.88,
            def_ac: 0.078,
            def_hp2: 0.0,
            off_const: -1.49,
            off_dpr: 0.674,
            off_attack: 0.16,
            off_dpr2: 0.0,

            tier_values: DEFAULT_TIER_VALUES,
            immunity_factor: 2.0,
            spells_resist_tier: [0.30, 0.25, 0.20],
            bps_conditional_discount: 0.6,

            advantage_attack_bonus: 3.5,
            magic_resistance_cr: 0.35,
            legendary_resistance_cr: [0.5, 0.7, 0.9],
            death_burst_weight: 0.5,
            flight_ac_bonus: [2.0, 1.0, 0.5],
            burrow_ac_bonus: [1.0, 0.5, 0.25],
            swim_ac_bonus: [0.5, 0.25, 0.1],
            hard_rider_cr: 0.5,
            hard_condition_immunity_cr: 0.25,
            soft_condition_immunity_cr: 0.08,
            save_prof_cr: 0.1,

            offense_accuracy_cr: 0.1,
            defense_ehp_cr: 0.3,

            // Stage-2 priors: the CR budget WotC's blocks spend per
            // tag, before the fit replaces them.
            tag_advantage: 0.2,
            tag_legendary_res: 0.3,
            tag_regeneration: 0.3,
            tag_death_burst: 0.15,
            tag_flight: 0.25,
            tag_burrow: 0.15,
            tag_swim: 0.05,
            tag_hard_rider: 0.4,
            tag_resist_common: 0.2,
            tag_resist_rare: 0.1,
            tag_resist_bps: 0.5,
            tag_condition_immunity: 0.15,
            tag_save_prof: 0.1,

            cr_bands: &[],
            skew_warn: 2.5,
            target_miss_warn: 1.5,
        }
    }
}

impl BalanceWeights {
    /// The EHP fraction a RESISTANCE to this line adds at this tier.
    #[must_use]
    pub fn resistance_value(&self, defense: &DamageDefense, tier: usize) -> f32 {
        let tier = tier.min(2);
        match defense {
            DamageDefense::Type(t) => self.value_for_type(*t, tier),
            DamageDefense::NonmagicalBps => self.tier_values[13][tier],
            DamageDefense::NonmagicalBpsUnsilvered | DamageDefense::NonmagicalBpsUnadamantine => {
                self.tier_values[13][tier] * self.bps_conditional_discount
            }
            DamageDefense::DamageFromSpells => self.spells_resist_tier[tier],
        }
    }

    /// The EHP fraction an IMMUNITY adds (roughly double resistance).
    #[must_use]
    pub fn immunity_value(&self, defense: &DamageDefense, tier: usize) -> f32 {
        self.resistance_value(defense, tier) * self.immunity_factor
    }

    fn value_for_type(&self, damage: DamageType, tier: usize) -> f32 {
        let row = match damage {
            DamageType::Acid => 0,
            DamageType::Cold => 1,
            DamageType::Fire => 2,
            DamageType::Lightning => 3,
            DamageType::Force => 4,
            DamageType::Necrotic => 5,
            DamageType::Radiant => 6,
            DamageType::Thunder => 7,
            DamageType::Poison => 8,
            DamageType::Psychic => 9,
            DamageType::Bludgeoning => 10,
            DamageType::Piercing => 11,
            DamageType::Slashing => 12,
            DamageType::None => return 0.0,
        };
        self.tier_values[row][tier]
    }

    /// The corpus band printed for `cr` (exact match; the fitted
    /// table carries one row per printed CR). None when the weights
    /// carry no bands (the hand prior) or the CR is off-table.
    #[must_use]
    pub fn band_at(&self, cr: f32) -> Option<CrBand> {
        self.cr_bands
            .iter()
            .find(|b| (b.cr - cr).abs() < 0.01)
            .copied()
    }

    /// The stage-2 CR budget for one resistance line (an immunity is
    /// priced by its own fit column; a vulnerability is the negative
    /// of the resistance budget).
    #[must_use]
    pub fn tag_resistance(&self, defense: &DamageDefense) -> f32 {
        match defense {
            DamageDefense::NonmagicalBps => self.tag_resist_bps,
            DamageDefense::NonmagicalBpsUnsilvered | DamageDefense::NonmagicalBpsUnadamantine => {
                self.tag_resist_bps * self.bps_conditional_discount
            }
            DamageDefense::DamageFromSpells => self.tag_resist_bps,
            DamageDefense::Type(t) => match t {
                DamageType::Poison | DamageType::Psychic => self.tag_resist_rare,
                _ => self.tag_resist_common,
            },
        }
    }

    /// The stage-2 CR budget for one immunity line.
    #[must_use]
    pub fn tag_immunity(&self, defense: &DamageDefense) -> f32 {
        self.tag_resistance(defense) * self.immunity_factor
    }

    /// The stage-1 core curve, in the SAME functional form the
    /// calibration fit uses: each half predicts `ln(CR + 0.25)` from
    /// raw stats. The values returned are the LOG predictions — the
    /// evaluator adds tag budgets in that space and exponentiates
    /// once, exactly as the fit's report card does. (Round-tripping
    /// through CR units between the stages is not identity under the
    /// `+0.25` shift and silently inflates the error.)
    #[must_use]
    pub fn core_cr(&self, hp: f32, ac: f32, dpr: f32, eff_attack_or_dc: f32) -> CoreCr {
        let lhp = (hp + 1.0).ln();
        let ldpr = (dpr + 1.0).ln();
        let def_log = self.def_const
            + self.def_hp * lhp
            + self.def_hp2 * lhp * lhp
            + self.def_ac * (ac - 10.0);
        let off_log = self.off_const
            + self.off_dpr * ldpr
            + self.off_dpr2 * ldpr * ldpr
            + self.off_attack * eff_attack_or_dc;
        CoreCr {
            offensive_log: off_log,
            defensive_log: def_log,
            combined_log: (def_log + off_log) / 2.0,
        }
    }
}

/// The core curve's log-space predictions (ln(CR + 0.25)); the rail
/// exponentiates them back for display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoreCr {
    pub offensive_log: f32,
    pub defensive_log: f32,
    pub combined_log: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_curve_is_monotonic_and_blends_in_log_space() {
        let w = BalanceWeights::default();
        let small = w.core_cr(45.0, 13.0, 10.0, 5.0);
        let beefy = w.core_cr(200.0, 17.0, 40.0, 9.0);
        assert!(beefy.combined_log > small.combined_log);
        assert!(beefy.defensive_log > small.defensive_log);
        assert!(beefy.offensive_log > small.offensive_log);
        // combined is the mean of the halves' log predictions — the
        // same blend the calibration fit optimizes.
        let mean = (small.defensive_log + small.offensive_log) / 2.0;
        assert!((small.combined_log - mean).abs() < 1e-5);
    }

    #[test]
    fn bps_decays_with_tier() {
        let w = BalanceWeights::default();
        let bps = DamageDefense::NonmagicalBps;
        let t1 = w.resistance_value(&bps, 0);
        let t3 = w.resistance_value(&bps, 2);
        assert!(t1 > 4.0 * t3);
    }
}
