//! The expectation format: a small JSON of what a finished sheet must
//! look like, plus the diff that checks a sheet against it. Lives in
//! the engine (not the CLI) so the regression suite, the `ledger`
//! verb, and the Workshop planner's assertions all share ONE
//! implementation — the plan's "build the engine call once, surface
//! it twice" doctrine.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::sheet::{Character, LevelGrant, Score};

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
    pub meters: BTreeMap<String, u32>,
    /// Companion name (or index) -> pinned DERIVED numbers: the AC and
    /// max HP its formulas must produce for this owner, plus its own
    /// meter counts. Subset-checked, like `meters`: only the listed
    /// companions and the listed fields are verified. This is the pin
    /// that catches a companion formula drifting (a drake whose HP
    /// stopped scaling with ranger level).
    #[serde(default)]
    pub companions: BTreeMap<String, CompanionExpect>,
    /// Per-level expectations, keyed by class level.
    #[serde(default)]
    pub levels: BTreeMap<i64, LevelExpect>,
}

/// One companion's pinned numbers. Every field is optional so a pin can
/// assert just the scaling that matters for the build under test.
#[derive(Debug, Default, Deserialize)]
pub struct CompanionExpect {
    #[serde(default)]
    pub ac: Option<i64>,
    #[serde(default)]
    pub hp_max: Option<i64>,
    /// What the creature is right now — the monster row's type, or the
    /// familiar's chosen spirit type (find familiar makes it a celestial,
    /// fey, or fiend instead of the animal's beast type).
    #[serde(default)]
    pub creature_type: Option<String>,
    #[serde(default)]
    pub meters: BTreeMap<String, u32>,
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

pub(crate) fn score_name(s: Score) -> &'static str {
    let i = Score::ALL.iter().position(|x| *x == s).unwrap();
    Score::ALL_STR[i]
}

fn parse_score(want: &str) -> Option<Score> {
    Score::ALL_STR
        .iter()
        .position(|k| k.eq_ignore_ascii_case(want))
        .map(|i| Score::ALL[i])
}

fn has_name(list: &[String], want: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(want))
}

/// Diff the sheet against expectations; returns human-readable mismatches.
///
/// Takes the corpus because companion numbers are DERIVED: checking them
/// means re-evaluating the definition row's formulas against this sheet,
/// never reading a stored value.
pub fn diff(corpus: &crate::database::corpus::Corpus, c: &Character, e: &Expect) -> Vec<String> {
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
    for (name, want) in &e.companions {
        let Some(companion) = c
            .companions
            .companions
            .iter()
            .find(|x| x.index == *name || x.name.eq_ignore_ascii_case(name))
        else {
            bad.push(format!(
                "companions: {name:?} missing (sheet has {:?})",
                c.companions
                    .companions
                    .iter()
                    .map(|x| x.name.as_str())
                    .collect::<Vec<_>>()
            ));
            continue;
        };
        let Some(def) = corpus.companion(&companion.index) else {
            bad.push(format!(
                "companions: no definition row for {}",
                companion.index
            ));
            continue;
        };
        let stats = crate::sheet::companion::CompanionStats::compute(corpus, def, companion, c);
        if let Some(ac) = want.ac
            && stats.ac != ac
        {
            bad.push(format!(
                "companion {}: ac {got}, expect {ac}",
                companion.name,
                got = stats.ac
            ));
        }
        if let Some(hp) = want.hp_max
            && stats.hp_max != hp
        {
            bad.push(format!(
                "companion {}: hp_max {got}, expect {hp}",
                companion.name,
                got = stats.hp_max
            ));
        }
        if let Some(kind) = &want.creature_type
            && stats.creature_type != *kind
        {
            bad.push(format!(
                "companion {}: creature_type {got:?}, expect {kind:?}",
                companion.name,
                got = stats.creature_type
            ));
        }
        for (meter, count) in &want.meters {
            match companion.meters.meters.get(meter) {
                None => bad.push(format!(
                    "companion {} meters: {meter:?} missing (has {:?})",
                    companion.name,
                    companion.meters.meters.keys().collect::<Vec<_>>()
                )),
                Some(m) if m.slot_number != *count => bad.push(format!(
                    "companion {} meter {meter}: sheet {}, expect {count}",
                    companion.name, m.slot_number
                )),
                Some(_) => {}
            }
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
/// `diff` reads, pinned to the sheet's current values. Feeds
/// `build --write-expect` (regression pin generation),
/// `build --json-summary` (machine-readable build outcome), and the
/// Workshop's assertion pins.
#[must_use]
pub fn snapshot(corpus: &crate::database::corpus::Corpus, c: &Character) -> serde_json::Value {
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
    // `Meters` is a HashMap: sort the keys, or the pin's key order (and
    // therefore every expect file) changes with each process's hash seed.
    let mut meter_names: Vec<&String> = c.meters.meters.keys().collect();
    meter_names.sort();
    let meters: Map<String, Value> = meter_names
        .into_iter()
        .map(|k| (k.clone(), json!(c.meters.meters[k].slot_number)))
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
    // Companion pins are DERIVED, so the snapshot re-evaluates the
    // definition's formulas rather than reading stored numbers. Omitted
    // entirely when the sheet has no companions, so the other expects
    // don't churn.
    if !c.companions.companions.is_empty() {
        let companions: Map<String, Value> = c
            .companions
            .companions
            .iter()
            .filter_map(|companion| {
                let def = corpus.companion(&companion.index)?;
                let stats =
                    crate::sheet::companion::CompanionStats::compute(corpus, def, companion, c);
                let mut names: Vec<&String> = companion.meters.meters.keys().collect();
                names.sort();
                let meters: Map<String, Value> = names
                    .into_iter()
                    .map(|k| (k.clone(), json!(companion.meters.meters[k].slot_number)))
                    .collect();
                Some((
                    companion.name.clone(),
                    json!({
                        "ac": stats.ac,
                        "hp_max": stats.hp_max,
                        "creature_type": stats.creature_type.clone(),
                        "summoned": companion.summoned,
                        "meters": Value::Object(meters),
                    }),
                ))
            })
            .collect();
        obj.insert("companions".into(), Value::Object(companions));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::execute::execute_build;
    use crate::build::{BuildSpec, ClassEntry};
    use crate::database::corpus::Corpus;
    use crate::database::reference::Edition;

    fn corpus() -> Corpus {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads")
    }

    #[test]
    fn a_snapshot_of_a_built_sheet_passes_its_own_diff() {
        let c = corpus();
        let mut scores = std::collections::BTreeMap::new();
        for (k, v) in [
            ("str", 8),
            ("dex", 14),
            ("con", 15),
            ("int", 16),
            ("wis", 12),
            ("cha", 10),
        ] {
            scores.insert(k.to_string(), v);
        }
        let spec = BuildSpec {
            name: "Snap".into(),
            race: "elf".into(),
            subrace: Some("high-elf".into()),
            classes: vec![ClassEntry {
                class: "wizard".into(),
                levels: 4,
                subclass: Some("evocation".into()),
            }],
            background: "acolyte".into(),
            scores,
            choices: crate::build::Choices {
                skills: ["arcana", "history"].map(String::from).to_vec(),
                equipment: ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
                    .map(String::from)
                    .to_vec(),
                ..Default::default()
            },
            spells: crate::build::SpellPicks {
                cantrips: ["fire-bolt", "light", "mage-hand", "ray-of-frost"]
                    .map(String::from)
                    .to_vec(),
                known: [
                    "magic-missile",
                    "shield",
                    "detect-magic",
                    "burning-hands",
                    "charm-person",
                    "feather-fall",
                    "sleep",
                    "thunderwave",
                    "unseen-servant",
                    "floating-disk",
                    "identify",
                    "grease",
                ]
                .map(String::from)
                .to_vec(),
                ..Default::default()
            },
            progression: crate::build::Progression {
                levels: vec![crate::build::LevelChoice {
                    level: 4,
                    asi: [("int".to_string(), 2)].into_iter().collect(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let sheet = execute_build(&c, &spec, Some(7)).expect("builds");
        let text = serde_json::to_string(&snapshot(&c, &sheet)).unwrap();
        let e = parse_expect(&text).unwrap();
        assert_eq!(
            diff(&c, &sheet, &e),
            Vec::<String>::new(),
            "snapshot round-trips"
        );
        // And a broken pin is caught.
        let broken = text.replace("\"hp_total\":", "\"hp_total\": 999, \"hp_total_x\":");
        let e2 = parse_expect(&broken).unwrap();
        assert!(
            diff(&c, &sheet, &e2)
                .iter()
                .any(|m| m.starts_with("hp_total"))
        );
    }
}
