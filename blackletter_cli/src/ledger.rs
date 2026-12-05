//! `ledger` — the level-by-level grant table from a built sheet, plus
//! expectations diffing. The article cross-check that used to be manual
//! Python: point `--expect` at a small JSON of what each level should
//! grant and the CLI does the eyeballing.

use std::collections::BTreeMap;

use anyhow::bail;
use blackletter_types::sheet::Score;
use blackletter_types::sheet::{Character, LevelGrant};
use serde::Deserialize;

/// Print the grant ledger + a one-line summary per class entry.
pub fn dump(c: &Character) {
    let mods = c.modifiers();
    let mut row = String::from("  scores:");
    for s in Score::ALL {
        row.push_str(&format!(
            " {} {}",
            Score::ALL_STR[Score::ALL.iter().position(|x| *x == s).unwrap()],
            c.ability_scores.get(&s).get() + mods.score_bonus(s),
        ));
    }
    println!("{row}");
    for cl in &c.classes.classes {
        let sub = if cl.subclass.is_empty() {
            String::new()
        } else {
            format!(" ({})", cl.subclass)
        };
        println!("  class: {} {}{sub}", cl.class, cl.get_level());
    }
    println!("  HP max {}", c.health.max);
    println!("  level grants ({}):", c.level_grants.len());
    for g in &c.level_grants {
        let mut parts = Vec::new();
        if !g.feature_names.is_empty() {
            parts.push(g.feature_names.join(", "));
        }
        if !g.subclass_feature_names.is_empty() {
            parts.push(format!("[{}]", g.subclass_feature_names.join(", ")));
        }
        if let Some(f) = &g.feat {
            parts.push(format!("<feat {f}>"));
        }
        if !g.deltas.is_empty() {
            let d: Vec<String> = g
                .deltas
                .iter()
                .map(|(s, n)| format!("+{n} {}", score_name(*s)))
                .collect();
            parts.push(format!("<asi {}>", d.join(", ")));
        }
        println!(
            "    {:2} {:<10} hp+{:<3} {}",
            g.level,
            g.class_index,
            g.hp,
            parts.join(" ")
        );
    }
}

fn score_name(s: Score) -> &'static str {
    let i = Score::ALL.iter().position(|x| *x == s).unwrap();
    Score::ALL_STR[i]
}

fn parse_score(want: &str) -> Option<Score> {
    Score::ALL_STR
        .iter()
        .position(|k| k.eq_ignore_ascii_case(want))
        .map(|i| Score::ALL[i])
}

// ---- expectations ----

#[derive(Debug, Deserialize)]
pub struct Expect {
    /// Total HP the finished sheet must have.
    #[serde(default)]
    pub hp_total: Option<i64>,
    /// Effective (base + modifiers) score minimums, e.g. {"int": 20}.
    #[serde(default)]
    pub scores: BTreeMap<String, i64>,
    /// Subclass index or name expected on the first class entry.
    #[serde(default)]
    pub subclass: Option<String>,
    /// Total AC (armor + shield + modifiers) the finished sheet must have.
    #[serde(default)]
    pub ac_total: Option<i64>,
    /// Languages that MUST all appear on the sheet (subset check).
    #[serde(default)]
    pub languages: Vec<String>,
    /// Spell names that MUST all appear on the sheet (subset check) —
    /// pins expanded/subclass spell grants against regression.
    #[serde(default)]
    pub spells: Vec<String>,
    /// Feat names that MUST all appear on the sheet (subset check).
    /// ASI feats are pinned per-level; this pins the creation-time
    /// bonus feats (spec.feats, e.g. a variant human's level-1 feat).
    #[serde(default)]
    pub feats: Vec<String>,
    /// Skill names that MUST all appear on the sheet (subset check) —
    /// pins class/race/background skill grants, incl. trait prompts
    /// like the half-elf's Skill Versatility.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Specific weapon/tool proficiency names that MUST all appear on
    /// the sheet (subset check) — pins trait prompts like the dwarf's
    /// Tool Proficiency, and weapon-training traits.
    #[serde(default)]
    pub proficiencies: Vec<String>,
    /// Meter name -> exact slot count the finished sheet must have
    /// (e.g. {"Sorcery Point": 5}) — pins resource-pool grants and
    /// their scaling against regression.
    #[serde(default)]
    pub meters: std::collections::BTreeMap<String, u32>,
    /// Per-level expectations, keyed by class level.
    #[serde(default)]
    pub levels: BTreeMap<i64, LevelExpect>,
}

#[derive(Debug, Deserialize)]
pub struct LevelExpect {
    /// Which class slot (multiclass); default 0.
    #[serde(default)]
    pub class_pos: usize,
    /// Names that MUST appear in feature_names (subset check).
    #[serde(default)]
    pub features: Vec<String>,
    /// Names that MUST appear in subclass_feature_names (subset check).
    #[serde(default)]
    pub subclass_features: Vec<String>,
    /// Exact feat name for this level.
    #[serde(default)]
    pub feat: Option<String>,
    /// Exact ASI deltas, e.g. {"int": 2}.
    #[serde(default)]
    pub asi: BTreeMap<String, i64>,
    /// Exact hp delta for this level.
    #[serde(default)]
    pub hp: Option<i64>,
}

fn has_name(list: &[String], want: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(want))
}

/// Diff the sheet against expectations; returns human-readable mismatches.
pub fn diff(c: &Character, e: &Expect) -> Vec<String> {
    let mut bad = Vec::new();
    if let Some(hp) = e.hp_total
        && c.health.max != hp
    {
        bad.push(format!("hp_total: sheet {}, expect {hp}", c.health.max));
    }
    let mods = c.modifiers();
    for (k, want) in &e.scores {
        match parse_score(k) {
            None => bad.push(format!("scores: unknown score {k:?}")),
            Some(s) => {
                let got = c.ability_scores.get(&s).get() + mods.score_bonus(s);
                if got != *want {
                    bad.push(format!("scores {k}: sheet {got}, expect {want}"));
                }
            }
        }
    }
    if let Some(sub) = &e.subclass {
        let got = c
            .classes
            .classes
            .first()
            .map(|cl| cl.subclass.clone())
            .unwrap_or_default();
        if !got.eq_ignore_ascii_case(sub) {
            bad.push(format!("subclass: sheet {got:?}, expect {sub:?}"));
        }
    }
    if let Some(ac) = e.ac_total {
        let got = c.armor_class_total();
        if got != ac {
            bad.push(format!("ac_total: sheet {got}, expect {ac}"));
        }
    }
    for want in &e.languages {
        if !c
            .languages
            .languages
            .iter()
            .any(|l| l.to_string().eq_ignore_ascii_case(want))
        {
            bad.push(format!(
                "languages: {want:?} missing (sheet: {:?})",
                c.languages.languages
            ));
        }
    }
    for want in &e.spells {
        if !c.spells.spells.keys().any(|s| s.eq_ignore_ascii_case(want)) {
            bad.push(format!(
                "spells: {want:?} missing (sheet has {} spells)",
                c.spells.spells.len()
            ));
        }
    }
    for want in &e.feats {
        if !c.feats.iter().any(|f| f.name.eq_ignore_ascii_case(want)) {
            bad.push(format!(
                "feats: {want:?} missing (sheet has {:?})",
                c.feats.iter().map(|f| f.name.as_str()).collect::<Vec<_>>()
            ));
        }
    }
    for want in &e.skills {
        if !c
            .skills
            .proficiencies
            .iter()
            .any(|s| s.to_string().eq_ignore_ascii_case(want))
        {
            bad.push(format!(
                "skills: {want:?} missing (sheet has {:?})",
                c.skills
                    .proficiencies
                    .iter()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
            ));
        }
    }
    for want in &e.proficiencies {
        if !c
            .proficiencies
            .specific
            .iter()
            .any(|p| p.eq_ignore_ascii_case(want))
        {
            bad.push(format!(
                "proficiencies: {want:?} missing (sheet has {:?})",
                c.proficiencies.specific.iter().collect::<Vec<_>>()
            ));
        }
    }
    for (name, want) in &e.meters {
        match c.meters.meters.get(name) {
            None => bad.push(format!(
                "meters: {name:?} missing (sheet has {:?})",
                c.meters.meters.keys().collect::<Vec<_>>()
            )),
            Some(m) if m.slot_number != *want => bad.push(format!(
                "meters {name}: sheet {}, expect {want}",
                m.slot_number
            )),
            Some(_) => {}
        }
    }
    for (level, le) in &e.levels {
        let Some(g) = c
            .level_grants
            .iter()
            .find(|g| g.level == *level && g.class_pos == le.class_pos)
        else {
            bad.push(format!(
                "level {level} (class {}): no grant recorded",
                le.class_pos
            ));
            continue;
        };
        check_grant(*level, g, le, &mut bad);
    }
    bad
}

fn check_grant(level: i64, g: &LevelGrant, le: &LevelExpect, bad: &mut Vec<String>) {
    for f in &le.features {
        if !has_name(&g.feature_names, f) {
            bad.push(format!(
                "level {level}: feature {f:?} missing (granted: {:?})",
                g.feature_names
            ));
        }
    }
    for f in &le.subclass_features {
        if !has_name(&g.subclass_feature_names, f) {
            bad.push(format!(
                "level {level}: subclass feature {f:?} missing (granted: {:?})",
                g.subclass_feature_names
            ));
        }
    }
    if let Some(feat) = &le.feat {
        match &g.feat {
            Some(got) if got.eq_ignore_ascii_case(feat) => {}
            other => bad.push(format!(
                "level {level}: feat {feat:?}, sheet has {:?}",
                other.as_deref()
            )),
        }
    }
    if !le.asi.is_empty() {
        let got: BTreeMap<String, i64> = g
            .deltas
            .iter()
            .map(|(s, n)| (score_name(*s).to_string(), *n))
            .collect();
        let want: BTreeMap<String, i64> =
            le.asi.iter().map(|(k, v)| (k.to_lowercase(), *v)).collect();
        if got != want {
            bad.push(format!("level {level}: asi {got:?}, expect {want:?}"));
        }
    }
    if let Some(hp) = le.hp
        && g.hp != hp
    {
        bad.push(format!("level {level}: hp +{}, expect +{hp}", g.hp));
    }
}

pub fn parse_expect(text: &str) -> anyhow::Result<Expect> {
    Ok(serde_json::from_str(text)?)
}

/// Snapshot a built sheet into the EXPECT file format: every field
/// `verify` reads, pinned to the sheet's current values. Feeds
/// `build --write-expect` (regression pin generation) and
/// `build --json-summary` (machine-readable build outcome).
#[must_use]
pub fn snapshot(c: &Character) -> serde_json::Value {
    use serde_json::{Map, Value, json};
    let mods = c.modifiers();
    let scores: Map<String, Value> = Score::ALL
        .iter()
        .map(|s| {
            (
                score_name(*s).to_string(),
                json!(c.ability_scores.get(s).get() + mods.score_bonus(*s)),
            )
        })
        .collect();
    let meters: Map<String, Value> = c
        .meters
        .meters
        .iter()
        .map(|(k, m)| (k.clone(), json!(m.slot_number)))
        .collect();
    let mut spells: Vec<String> = c.spells.spells.keys().cloned().collect();
    spells.sort();
    let languages: Vec<String> = c
        .languages
        .languages
        .iter()
        .map(|l| l.to_string())
        .collect();
    // Expect.levels is keyed by level, so multiclass stacks that grant
    // at the same character level twice cannot round-trip — omit the
    // per-level block for those (hp/spells/meters pins still land).
    let levels_unique = {
        let mut lv: Vec<i64> = c.level_grants.iter().map(|g| g.level).collect();
        lv.sort();
        let n = lv.len();
        lv.dedup();
        lv.len() == n
    };
    let mut obj = Map::new();
    obj.insert("hp_total".into(), json!(c.health.max));
    obj.insert("ac_total".into(), json!(c.armor_class_total()));
    obj.insert(
        "subclass".into(),
        json!(
            c.classes
                .classes
                .first()
                .map(|cl| cl.subclass.clone())
                .unwrap_or_default()
        ),
    );
    obj.insert("scores".into(), Value::Object(scores));
    obj.insert("languages".into(), json!(languages));
    obj.insert("spells".into(), json!(spells));
    let mut feat_names: Vec<&str> = c.feats.iter().map(|f| f.name.as_str()).collect();
    feat_names.sort_unstable();
    obj.insert("feats".into(), json!(feat_names));
    let mut skill_names: Vec<String> = c
        .skills
        .proficiencies
        .iter()
        .map(|s| s.to_string())
        .collect();
    skill_names.sort();
    obj.insert("skills".into(), json!(skill_names));
    obj.insert(
        "proficiencies".into(),
        json!(c.proficiencies.specific.iter().collect::<Vec<_>>()),
    );
    obj.insert("meters".into(), Value::Object(meters));
    if levels_unique {
        let levels: Map<String, Value> = c
            .level_grants
            .iter()
            .map(|g| {
                let asi: Map<String, Value> = g
                    .deltas
                    .iter()
                    .map(|(s, n)| (score_name(*s).to_string(), json!(n)))
                    .collect();
                (
                    g.level.to_string(),
                    json!({
                        "class_pos": g.class_pos,
                        "features": g.feature_names,
                        "subclass_features": g.subclass_feature_names,
                        "feat": g.feat,
                        "asi": asi,
                        "hp": g.hp,
                    }),
                )
            })
            .collect();
        obj.insert("levels".into(), Value::Object(levels));
    }
    Value::Object(obj)
}

/// Run the diff and bail with the mismatch list when non-empty.
pub fn verify(c: &Character, e: &Expect) -> anyhow::Result<()> {
    let bad = diff(c, e);
    if bad.is_empty() {
        println!("expectations: all checks pass");
        Ok(())
    } else {
        for m in &bad {
            eprintln!("expectation mismatch: {m}");
        }
        bail!("expectations: {} mismatches", bad.len());
    }
}
