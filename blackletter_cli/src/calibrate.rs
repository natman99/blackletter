//! `monster calibrate` — the offline two-stage ridge fit over the SRD
//! monster corpus (monster-workshop-plan Phase 2). No ML crate: the
//! design matrices are tiny (3-9 columns), so the ridge solution
//! `(X^T X + aI) b = X^T y` is a Gaussian elimination on a matrix at
//! most 9x9, in plain f64, fully deterministic.
//!
//! Stage 1 fits the core CR curve twice — defensive CR on
//! [1, ln(hp), AC] and offensive CR on [1, ln(dpr), eff_attack] —
//! against the corpus's own printed CRs. Stage 2 regresses the stage-1
//! residuals on the trait-tag matrix, which is how each tag's learned
//! CR budget (`tag_*` weights) comes out of what WotC's own blocks
//! spent on it. `--emit` writes `workshop/fitted.rs`: a generated
//! `BalanceWeights::fitted()` constructor, committed so every
//! frontend (GUI, CLI, MCP) reads the same learned table.

use anyhow::{Context, Result, bail};
use blackletter_types::database::corpus::Corpus;
use blackletter_types::workshop::from_srd::spec_from_monster;
use blackletter_types::workshop::monster::{TraitEffect, core_offense};
use blackletter_types::workshop::weights::{BalanceWeights, DEFAULT_TIER_VALUES};

/// Ridge alpha for both stages (the plan's a ~ 1.0: enough to keep
/// rare tags from overfitting, small enough that common tags move).
const ALPHA: f64 = 1.0;

/// Solve `(A) x = b` for a small dense symmetric system by Gaussian
/// elimination with partial pivoting. `A` is modified in place.
fn solve(a: &mut Vec<Vec<f64>>, b: &mut Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let pivot =
            (col..n).max_by(|&r1, &r2| a[r1][col].abs().partial_cmp(&a[r2][col].abs()).unwrap())?;
        if a[pivot][col].abs() < 1e-12 {
            return None; // singular
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..n {
            let f = a[row][col] / a[col][col];
            if f == 0.0 {
                continue;
            }
            for k in col..n {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in row + 1..n {
            s -= a[row][k] * x[k];
        }
        x[row] = s / a[row][row];
    }
    Some(x)
}

/// Ridge fit: returns coefficients (intercept first). The intercept
/// column is never penalized (standard practice — penalizing it drags
/// the whole curve toward zero).
fn ridge(rows: &[Vec<f64>], y: &[f64], alpha: f64) -> Result<Vec<f64>> {
    if rows.len() != y.len() || rows.is_empty() {
        bail!("calibrate: empty design matrix");
    }
    let n = rows[0].len();
    let mut a = vec![vec![0.0; n]; n];
    let mut b = vec![0.0; n];
    for (row, &target) in rows.iter().zip(y) {
        for i in 0..n {
            b[i] += row[i] * target;
            for j in 0..n {
                a[i][j] += row[i] * row[j];
            }
        }
    }
    for i in 1..n {
        a[i][i] += alpha;
    }
    solve(&mut a, &mut b).context("calibrate: singular design matrix")
}

/// One corpus row's fit features.
struct Row {
    cr: f64,
    hp: f64,
    ac: f64,
    dpr: f64,
    eff_attack: f64,
    // Stage-2 tag columns (counts, matching the weights' tag_* set).
    tag_advantage: f64,
    tag_legendary_res: f64,
    tag_regeneration: f64,
    tag_death_burst: f64,
    tag_flight: f64,
    tag_burrow: f64,
    tag_swim: f64,
    tag_hard_rider: f64,
    // Stage-2 defense columns (counts per damage class).
    tag_resist_common: f64,
    tag_resist_rare: f64,
    tag_resist_bps: f64,
    tag_condition_immunity: f64,
    tag_save_prof: f64,
}

fn extract(corpus: &Corpus) -> Vec<Row> {
    corpus
        .monsters
        .iter()
        .map(|m| {
            let spec = spec_from_monster(m);
            // The fit sees the generic baseline: an empty snapshot
            // means AC 15 / +0 saves inside core_offense.
            let (dpr, best_attack, best_dc) = core_offense(
                &spec,
                &blackletter_types::workshop::PartySnapshot::default(),
            );
            let mut counts = [0.0f64; 8];
            for effect in spec.effects() {
                match effect {
                    TraitEffect::AdvantageOnAttacks => counts[0] += 1.0,
                    TraitEffect::LegendaryResistance(n) => counts[1] += f64::from(*n),
                    TraitEffect::Regeneration { .. } => counts[2] += 1.0,
                    TraitEffect::DeathBurst { .. } => counts[3] += 1.0,
                    TraitEffect::Flight => counts[4] += 1.0,
                    TraitEffect::Burrow => counts[5] += 1.0,
                    TraitEffect::Swim => counts[6] += 1.0,
                    TraitEffect::HardControlRider => counts[7] += 1.0,
                    _ => {}
                }
            }
            // Flight/burrow/swim also come straight from speeds (the
            // trait table only names a few flight-bearing blocks).
            if spec.speeds.fly.is_some() {
                counts[4] = counts[4].max(1.0);
            }
            if spec.speeds.burrow.is_some() {
                counts[5] = counts[5].max(1.0);
            }
            if spec.speeds.swim.is_some() {
                counts[6] = counts[6].max(1.0);
            }
            let mut resist_common = 0.0;
            let mut resist_rare = 0.0;
            let mut resist_bps = 0.0;
            // Immunities ride the same columns at 2x: the evaluator
            // prices an immunity as `immunity_factor` (2.0) times the
            // resistance budget, and the fit's column must count what
            // the evaluator will consume.
            for (d, weight) in spec
                .defenses
                .resistances
                .iter()
                .map(|d| (d, 1.0))
                .chain(spec.defenses.immunities.iter().map(|d| (d, 2.0)))
            {
                match d {
                    blackletter_types::workshop::monster::DamageDefense::NonmagicalBps
                    | blackletter_types::workshop::monster::DamageDefense::NonmagicalBpsUnsilvered
                    | blackletter_types::workshop::monster::DamageDefense::NonmagicalBpsUnadamantine
                    | blackletter_types::workshop::monster::DamageDefense::DamageFromSpells => {
                        resist_bps += 1.0;
                    }
                    blackletter_types::workshop::monster::DamageDefense::Type(t) => match t {
                        blackletter_types::sheet::damage::DamageType::Poison
                        | blackletter_types::sheet::damage::DamageType::Psychic => {
                            resist_rare += weight
                        }
                        _ => resist_common += weight,
                    },
                }
            }
            Row {
                cr: m.challenge_rating,
                hp: m.hit_points.max(1) as f64,
                ac: m.armor_class.iter().map(|a| a.value).max().unwrap_or(10) as f64,
                dpr: f64::from(dpr),
                eff_attack: f64::from(best_attack.max(best_dc - 8.0)),
                tag_advantage: counts[0],
                tag_legendary_res: counts[1],
                tag_regeneration: counts[2],
                tag_death_burst: counts[3],
                tag_flight: counts[4],
                tag_burrow: counts[5],
                tag_swim: counts[6],
                tag_hard_rider: counts[7],
                tag_resist_common: resist_common,
                tag_resist_rare: resist_rare,
                tag_resist_bps: resist_bps,
                tag_condition_immunity: spec.defenses.condition_immunities.len() as f64,
                tag_save_prof: spec.defenses.save_proficiencies.len() as f64,
            }
        })
        .collect()
}

/// The fit: stage-1 curve coefficients + stage-2 tag budgets.
pub struct Fit {
    pub def_const: f32,
    pub def_hp: f32,
    pub def_hp2: f32,
    pub def_ac: f32,
    pub off_const: f32,
    pub off_dpr: f32,
    pub off_dpr2: f32,
    pub off_attack: f32,
    pub tags: [f32; 8],
    pub def_tags: [f32; 5],
    /// Mean absolute stage-1+2 CR error over the corpus (the fit's own
    /// report card, printed and worth watching across refits).
    pub mae: f32,
    /// Empirical per-CR bands (plan Step A): [q1, median, q3] of raw
    /// HP, AC, and 3-round DPR over the rows printed at each CR.
    pub bands: Vec<Band>,
}

/// One CR's empirical band (emitted into `fitted.rs` as a `CrBand`).
pub struct Band {
    pub cr: f32,
    pub hp: [f32; 3],
    pub ac: [f32; 3],
    pub dpr: [f32; 3],
}

/// [q1, median, q3] by linear interpolation (the standard inclusive
/// quantile; deterministic, no external crate).
fn quartiles(mut xs: Vec<f64>) -> [f32; 3] {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q = |p: f64| -> f64 {
        let pos = (xs.len() - 1) as f64 * p;
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        let frac = pos - lo as f64;
        xs[lo] * (1.0 - frac) + xs[hi] * frac
    };
    [q(0.25) as f32, q(0.5) as f32, q(0.75) as f32]
}

pub fn fit(corpus: &Corpus) -> Result<Fit> {
    let rows = extract(corpus);
    let target: Vec<f64> = rows.iter().map(|r| (r.cr + 0.25).ln()).collect();

    // Stage 1: two three-variable curves.
    let def_x: Vec<Vec<f64>> = rows
        .iter()
        .map(|r| {
            let l = (r.hp + 1.0).ln();
            vec![1.0, l, l * l, r.ac]
        })
        .collect();
    let off_x: Vec<Vec<f64>> = rows
        .iter()
        .map(|r| {
            let l = (r.dpr + 1.0).ln();
            vec![1.0, l, l * l, r.eff_attack]
        })
        .collect();
    // Stage 1 runs at a lighter alpha than stage 2: the core curve
    // has four well-conditioned columns, and shrinking the quadratic
    // term toward zero is exactly what flattens the high-CR curve.
    let def = ridge(&def_x, &target, 0.05)?;
    let off = ridge(&off_x, &target, 0.05)?;

    // Empirical bands per printed CR (Step A).
    let mut crs: Vec<f64> = rows.iter().map(|r| r.cr).collect();
    crs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    crs.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    let bands: Vec<Band> = crs
        .into_iter()
        .map(|cr| {
            let group: Vec<&Row> = rows.iter().filter(|r| (r.cr - cr).abs() < 0.01).collect();
            let col = |get: fn(&Row) -> f64| quartiles(group.iter().map(|r| get(r)).collect());
            Band {
                cr: cr as f32,
                hp: col(|r| r.hp),
                ac: col(|r| r.ac),
                dpr: col(|r| r.dpr),
            }
        })
        .collect();

    // Stage 2: residuals of the blended stage-1 prediction on tags.
    let residual: Vec<f64> = rows
        .iter()
        .zip(&target)
        .map(|(r, t)| {
            let lhp = (r.hp + 1.0).ln();
            let ldpr = (r.dpr + 1.0).ln();
            let pred = (def[0]
                + def[1] * lhp
                + def[2] * lhp * lhp
                + def[3] * r.ac
                + off[0]
                + off[1] * ldpr
                + off[2] * ldpr * ldpr
                + off[3] * r.eff_attack)
                / 2.0;
            t - pred
        })
        .collect();
    let tag_x: Vec<Vec<f64>> = rows
        .iter()
        .map(|r| {
            vec![
                1.0,
                r.tag_advantage,
                r.tag_legendary_res,
                r.tag_regeneration,
                r.tag_death_burst,
                r.tag_flight,
                r.tag_burrow,
                r.tag_swim,
                r.tag_hard_rider,
                r.tag_resist_common,
                r.tag_resist_rare,
                r.tag_resist_bps,
                r.tag_condition_immunity,
                r.tag_save_prof,
            ]
        })
        .collect();
    let tags = ridge(&tag_x, &residual, ALPHA)?;

    // Report card: full-pipeline MAE in CR units. Stage 2 regressed
    // the tags against the FULL blended residual, so the final
    // prediction is the blend plus the full tag sum — the same form
    // the evaluator uses (combined_log + off_adj + def_adj).
    let mut total = 0.0f64;
    for (r, t) in rows.iter().zip(&target) {
        let lhp = (r.hp + 1.0).ln();
        let ldpr = (r.dpr + 1.0).ln();
        let pred_log = (def[0]
            + def[1] * lhp
            + def[2] * lhp * lhp
            + def[3] * r.ac
            + off[0]
            + off[1] * ldpr
            + off[2] * ldpr * ldpr
            + off[3] * r.eff_attack)
            / 2.0
            + tags[0]
            + tags[1] * r.tag_advantage
            + tags[2] * r.tag_legendary_res
            + tags[3] * r.tag_regeneration
            + tags[4] * r.tag_death_burst
            + tags[5] * r.tag_flight
            + tags[6] * r.tag_burrow
            + tags[7] * r.tag_swim
            + tags[8] * r.tag_hard_rider
            + tags[9] * r.tag_resist_common
            + tags[10] * r.tag_resist_rare
            + tags[11] * r.tag_resist_bps
            + tags[12] * r.tag_condition_immunity
            + tags[13] * r.tag_save_prof;
        let pred = pred_log.exp() - 0.25;
        total += (pred - r.cr).abs();
    }

    Ok(Fit {
        def_const: def[0] as f32,
        def_hp: def[1] as f32,
        def_hp2: def[2] as f32,
        def_ac: def[3] as f32,
        off_const: off[0] as f32,
        off_dpr: off[1] as f32,
        off_dpr2: off[2] as f32,
        off_attack: off[3] as f32,
        tags: [
            tags[1] as f32,
            tags[2] as f32,
            tags[3] as f32,
            tags[4] as f32,
            tags[5] as f32,
            tags[6] as f32,
            tags[7] as f32,
            tags[8] as f32,
        ],
        def_tags: [
            tags[9] as f32,
            tags[10] as f32,
            tags[11] as f32,
            tags[12] as f32,
            tags[13] as f32,
        ],
        mae: (total / rows.len() as f64) as f32,
        bands,
    })
}

/// Format an f32 as a Rust float literal (Display prints `0` for
/// zero, which would be an integer in a f32 field).
fn fl(x: f32) -> String {
    let s = x.to_string();
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") {
        s
    } else {
        format!("{s}.0")
    }
}

/// Render the generated `fitted.rs`. Plain f32 consts, a header that
/// says how it was made, and the same struct shape as the hand
/// defaults so `fitted()` is a drop-in for `default()`.
#[must_use]
pub fn emit_fitted_rs(f: &Fit) -> String {
    let t = DEFAULT_TIER_VALUES
        .iter()
        .map(|row| format!("    [{}, {}, {}],", fl(row[0]), fl(row[1]), fl(row[2])))
        .collect::<Vec<_>>()
        .join("\n");
    let bands = f
        .bands
        .iter()
        .map(|b| {
            format!(
                "    CrBand {{ cr: {}, hp: [{}, {}, {}], ac: [{}, {}, {}], dpr: [{}, {}, {}] }},",
                fl(b.cr),
                fl(b.hp[0]),
                fl(b.hp[1]),
                fl(b.hp[2]),
                fl(b.ac[0]),
                fl(b.ac[1]),
                fl(b.ac[2]),
                fl(b.dpr[0]),
                fl(b.dpr[1]),
                fl(b.dpr[2]),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"//! GENERATED by `blackletter_cli monster calibrate` — do not edit
//! by hand; rerun the command to refit. Source: the vendored SRD
//! monster corpus (334 rows), two-stage ridge (alpha = {ALPHA}).
//!
//! The stage-1 core curve and the stage-2 tag budgets below are the
//! corpus's own numbers: what the printed CRs say HP, AC, DPR,
//! accuracy, and each trait tag are worth.

use crate::workshop::weights::{{BalanceWeights, CrBand}};

/// The corpus's empirical per-CR bands (plan Step A): [q1, median,
/// q3] of raw HP, AC, and 3-round DPR at each printed CR.
static BANDS: &[CrBand] = &[
{bands}
];

/// The fitted table. `evaluate_monster` callers (GUI rail, CLI, MCP)
/// use this; `BalanceWeights::default()` stays as the hand prior and
/// the test oracle.
#[must_use]
pub fn fitted_weights() -> BalanceWeights {{
    BalanceWeights {{
        def_const: {def_const},
        def_hp: {def_hp},
        def_hp2: {def_hp2},
        def_ac: {def_ac},
        off_const: {off_const},
        off_dpr: {off_dpr},
        off_dpr2: {off_dpr2},
        off_attack: {off_attack},
        tier_values: [
{t}
        ],
        tag_advantage: {tag_advantage},
        tag_legendary_res: {tag_legendary_res},
        tag_regeneration: {tag_regeneration},
        tag_death_burst: {tag_death_burst},
        tag_flight: {tag_flight},
        tag_burrow: {tag_burrow},
        tag_swim: {tag_swim},
        tag_hard_rider: {tag_hard_rider},
        tag_resist_common: {tag_resist_common},
        tag_resist_rare: {tag_resist_rare},
        tag_resist_bps: {tag_resist_bps},
        tag_condition_immunity: {tag_condition_immunity},
        tag_save_prof: {tag_save_prof},
        cr_bands: BANDS,
        ..BalanceWeights::default()
    }}
}}
"#,
        def_const = fl(f.def_const),
        def_hp = fl(f.def_hp),
        def_hp2 = fl(f.def_hp2),
        def_ac = fl(f.def_ac),
        off_const = fl(f.off_const),
        off_dpr = fl(f.off_dpr),
        off_dpr2 = fl(f.off_dpr2),
        off_attack = fl(f.off_attack),
        tag_advantage = fl(f.tags[0]),
        tag_legendary_res = fl(f.tags[1]),
        tag_regeneration = fl(f.tags[2]),
        tag_death_burst = fl(f.tags[3]),
        tag_flight = fl(f.tags[4]),
        tag_burrow = fl(f.tags[5]),
        tag_swim = fl(f.tags[6]),
        tag_hard_rider = fl(f.tags[7]),
        tag_resist_common = fl(f.def_tags[0]),
        tag_resist_rare = fl(f.def_tags[1]),
        tag_resist_bps = fl(f.def_tags[2]),
        tag_condition_immunity = fl(f.def_tags[3]),
        tag_save_prof = fl(f.def_tags[4]),
        bands = bands,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ridge_recovers_a_known_line() {
        // y = 2 + 3x exactly (alpha small enough to not bend it).
        let x: Vec<Vec<f64>> = (0..20).map(|i| vec![1.0, i as f64]).collect();
        let y: Vec<f64> = (0..20).map(|i| 2.0 + 3.0 * i as f64).collect();
        let b = ridge(&x, &y, 0.01).unwrap();
        assert!((b[0] - 2.0).abs() < 0.05);
        assert!((b[1] - 3.0).abs() < 0.01);
    }

    #[test]
    fn fit_is_deterministic_and_bounded() {
        let corpus = Corpus::load_vendored().expect("vendored SRD");
        let a = fit(&corpus).unwrap();
        let b = fit(&corpus).unwrap();
        assert_eq!(a.def_const.to_bits(), b.def_const.to_bits());
        assert_eq!(a.tags, b.tags);
        // The fit must beat a flat prior badly enough to be useful:
        // MAE under 2 CR across the corpus.
        assert!(a.mae < 2.0, "fit MAE {}", a.mae);
    }

    #[test]
    fn emitted_file_compiles_shape() {
        // The emitted source must at least be syntactically balanced
        // and carry every field name the struct has.
        let f = Fit {
            def_const: 1.0,
            def_hp: 2.0,
            def_hp2: 0.0,
            def_ac: 3.0,
            off_const: 4.0,
            off_dpr: 5.0,
            off_dpr2: 0.0,
            off_attack: 6.0,
            tags: [0.1; 8],
            def_tags: [0.1; 5],
            mae: 1.0,
            bands: vec![Band {
                cr: 1.0,
                hp: [10.0, 20.0, 30.0],
                ac: [11.0, 13.0, 15.0],
                dpr: [5.0, 10.0, 15.0],
            }],
        };
        let src = emit_fitted_rs(&f);
        for field in [
            "def_const",
            "def_hp",
            "def_ac",
            "off_const",
            "off_dpr",
            "off_attack",
            "tag_advantage",
            "tag_hard_rider",
        ] {
            assert!(src.contains(field), "missing {field}");
        }
        assert_eq!(src.matches('{').count(), src.matches('}').count());
    }
}
