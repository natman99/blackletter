//! House rules as typed overrides (roadmap item 3).
//!
//! "What did WE rule" is a JOIN, not a model: the SRD corpus rows stay
//! exactly as vendored on disk, house rules live in their own file, and
//! [`Overrides::apply`] folds them into the in-memory corpus at load —
//! recording every change as a [`HouseRuleNote`] (field, ruled value,
//! citation) on the corpus. Anything that reads the corpus (build
//! executor, wiki index, MCP decidable-rules tools) then answers with
//! the ruled values for free, and anything that displays a row can
//! badge it and print the citation. Same doc_id discipline as the
//! level-grants ledger: no bare edits, every change names its source.
//!
//! File shape (a bare JSON array, hand-editable):
//! ```json
//! [
//!   {"kind": "spell", "index": "fireball", "field": "level",
//!    "value": 4, "source": "Endara GM ruling, session 2024-06-12"}
//! ]
//! ```
//! Multiple entries may touch one row; they apply in file order, so the
//! LAST one wins per field, and every applied entry leaves a note.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::build::execute::edit_distance;
use crate::database::{
    corpus::{Corpus, HouseRuleNote},
    spell::DatabaseSpell,
};
use crate::wiki::WikiKind;

/// One house rule: a typed field change to one corpus row, with the
/// citation that makes it auditable. `kind` + `index` name the target
/// exactly like a wiki row id; `field` carries the new value inline
/// (tagged JSON: `"field": "level", "value": 4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Override {
    pub kind: WikiKind,
    pub index: String,
    #[serde(flatten)]
    pub field: RuleField,
    /// Where the ruling comes from: a session/date, a campaign-notes
    /// reference, or a `Wiki/NN:line` SRD cite. Required — an
    /// uncited house rule is exactly the drift the ledger prevents.
    pub source: String,
}

/// The fields a house rule may change, typed per field so a bad value
/// is a parse error, not a runtime surprise. v1 covers spell rows —
/// the dominant house-rule surface; feature/class rows come later and
/// `apply` refuses them by name rather than silently ignoring them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "field", content = "value", rename_all = "snake_case")]
pub enum RuleField {
    /// Spell-slot level (0 = cantrip).
    Level(i64),
    /// Corpus-shaped casting time, e.g. "1 action", "1 bonus action".
    CastingTime(String),
    Range(String),
    Duration(String),
    Concentration(bool),
    Ritual(bool),
    /// Corpus-shaped component list: "V", "S", "M".
    Components(Vec<String>),
    /// Material component prose ("a tiny ball of bat guano").
    Material(String),
    /// Replaces the spell's description paragraphs wholesale.
    Desc(Vec<String>),
}

impl RuleField {
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            RuleField::Level(_) => "level",
            RuleField::CastingTime(_) => "casting time",
            RuleField::Range(_) => "range",
            RuleField::Duration(_) => "duration",
            RuleField::Concentration(_) => "concentration",
            RuleField::Ritual(_) => "ritual",
            RuleField::Components(_) => "components",
            RuleField::Material(_) => "material",
            RuleField::Desc(_) => "description",
        }
    }

    /// The new value as display text (for notes and the CLI report).
    #[must_use]
    pub fn value_text(&self) -> String {
        match self {
            RuleField::Level(v) => v.to_string(),
            RuleField::CastingTime(v) | RuleField::Range(v) | RuleField::Duration(v) => v.clone(),
            RuleField::Concentration(v) | RuleField::Ritual(v) => {
                if *v { "yes" } else { "no" }.to_string()
            }
            RuleField::Components(v) => v.join(", "),
            RuleField::Material(v) => v.clone(),
            RuleField::Desc(v) => v.join(" / "),
        }
    }

    /// The row's current value for the same field, as display text —
    /// the "old" side of the CLI's old→new report.
    fn old_text(&self, s: &DatabaseSpell) -> String {
        match self {
            RuleField::Level(_) => s.level.to_string(),
            RuleField::CastingTime(_) => s.casting_time.clone(),
            RuleField::Range(_) => s.range.clone(),
            RuleField::Duration(_) => s.duration.clone(),
            RuleField::Concentration(_) => yes_no(s.concentration),
            RuleField::Ritual(_) => yes_no(s.ritual),
            RuleField::Components(_) => s.components.join(", "),
            RuleField::Material(_) => s.material.clone().unwrap_or_else(|| "none".into()),
            RuleField::Desc(_) => s.desc.join(" / "),
        }
    }

    fn apply_to(&self, s: &mut DatabaseSpell) {
        match self {
            RuleField::Level(v) => s.level = *v,
            RuleField::CastingTime(v) => s.casting_time = v.clone(),
            RuleField::Range(v) => s.range = v.clone(),
            RuleField::Duration(v) => s.duration = v.clone(),
            RuleField::Concentration(v) => s.concentration = *v,
            RuleField::Ritual(v) => s.ritual = *v,
            RuleField::Components(v) => s.components = v.clone(),
            RuleField::Material(v) => s.material = Some(v.clone()),
            RuleField::Desc(v) => s.desc = v.clone(),
        }
    }
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.to_string()
}

/// The override file: a bare JSON array of [`Override`]s.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Overrides {
    pub entries: Vec<Override>,
}

/// One override folded into the corpus, reported back by
/// [`Overrides::apply`] with the old and new values for display.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub kind: WikiKind,
    pub index: String,
    pub name: String,
    pub field: &'static str,
    pub old: String,
    pub new: String,
    pub source: String,
}

impl Overrides {
    /// Read an overrides file; a missing file is "no house rules", not
    /// an error (same contract as the library).
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// The entries targeting one row, in file order.
    #[must_use]
    pub fn for_target(&self, kind: WikiKind, index: &str) -> Vec<&Override> {
        self.entries
            .iter()
            .filter(|o| o.kind == kind && o.index == index)
            .collect()
    }

    /// Fold every override into `corpus`, recording a
    /// [`HouseRuleNote`] per applied entry. ALL problems are reported
    /// in one pass (the `validate_spec` philosophy) and the corpus is
    /// left untouched when any exist — a half-applied house-rule file
    /// is worse than no house rules.
    ///
    /// Apply AFTER the pack layers merge: pack rows can be house-ruled
    /// too, and the campaign layer re-merge must re-apply overrides
    /// (a campaign row replacing a house-ruled index would otherwise
    /// silently drop the ruling).
    pub fn apply(&self, corpus: &mut Corpus) -> Result<Vec<Applied>, Vec<String>> {
        // Pass 1: resolve every target before touching anything.
        let mut errors: Vec<String> = Vec::new();
        let mut resolved: Vec<(usize, &Override)> = Vec::new();
        for o in &self.entries {
            if o.kind != WikiKind::Spell {
                errors.push(format!(
                    "house rules currently cover spell rows only; {}:{:?} is a {} row",
                    o.kind.label(),
                    o.index,
                    o.kind.label()
                ));
                continue;
            }
            match find_spell_pos(corpus, &o.index) {
                Some(pos) => resolved.push((pos, o)),
                None => errors.push(spell_not_found(corpus, &o.index)),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        // Pass 2: mutate in file order (last entry wins per field) and
        // record the join.
        let mut report = Vec::with_capacity(resolved.len());
        for (pos, o) in resolved {
            let s = &mut corpus.spells[pos];
            let old = o.field.old_text(s);
            o.field.apply_to(s);
            let new = o.field.value_text();
            report.push(Applied {
                kind: o.kind,
                index: s.index.clone(),
                name: s.name.clone(),
                field: o.field.label(),
                old: old.clone(),
                new: new.clone(),
                source: o.source.clone(),
            });
            corpus
                .house_rules
                .entry(s.index.clone())
                .or_default()
                .push(HouseRuleNote {
                    field: o.field.label().to_string(),
                    value: new,
                    source: o.source.clone(),
                });
        }
        Ok(report)
    }
}

/// Exact-index lookup only: overrides name targets exactly like wiki
/// row ids, so a fuzzy match here would silently rule the wrong row.
fn find_spell_pos(corpus: &Corpus, index: &str) -> Option<usize> {
    corpus.spells.iter().position(|s| s.index == index)
}

/// The repo's error philosophy: name close candidates ranked by edit
/// distance (typos are longer OR shorter than the real index).
fn spell_not_found(corpus: &Corpus, index: &str) -> String {
    let lower = index.to_lowercase();
    let mut near: Vec<(usize, &str)> = corpus
        .spells
        .iter()
        .map(|s| {
            let d = edit_distance(&lower, &s.index.to_lowercase())
                .min(edit_distance(&lower, &s.name.to_lowercase()));
            (d, s.index.as_str())
        })
        .collect();
    near.sort();
    near.truncate(5);
    let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
    format!(
        "no spell row {index:?}; close candidates: {}",
        list.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus_with(spell: DatabaseSpell) -> Corpus {
        // `Corpus`'s index map is private; build through default + push.
        let mut c = Corpus::default();
        c.spells.push(spell);
        c
    }

    fn fireball() -> DatabaseSpell {
        DatabaseSpell {
            index: "fireball".into(),
            name: "Fireball".into(),
            desc: vec!["A bright flash.".into()],
            range: "150 feet".into(),
            components: vec!["V".into(), "S".into(), "M".into()],
            material: Some("a tiny ball of bat guano and sulfur".into()),
            ritual: false,
            duration: "Instantaneous".into(),
            concentration: false,
            casting_time: "1 action".into(),
            level: 3,
            school: Default::default(),
            ..Default::default()
        }
    }

    #[test]
    fn json_shape_is_flat_field_value_with_citation() {
        let json = r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"Endara GM ruling, session 2024-06-12"}]"#;
        let ov: Overrides = serde_json::from_str(json).unwrap();
        assert_eq!(ov.entries.len(), 1);
        assert_eq!(ov.entries[0].field, RuleField::Level(4));
        assert_eq!(ov.entries[0].source, "Endara GM ruling, session 2024-06-12");
        // Round-trips back through save/load's shape.
        let back: Overrides = serde_json::from_str(&serde_json::to_string(&ov).unwrap()).unwrap();
        assert_eq!(back, ov);
    }

    #[test]
    fn note_citation_sources_flow_through_unchanged() {
        // D2: the rulings feeder cites campaign notes ("<vault path>"
        // or "<vault path>#<anchor>"). The provenance surface treats
        // `source` as free text end to end: the HouseRuleNote join and
        // the wiki row's house_ruled flag (what drives the GUI's HOUSE
        // RULE badge + citation line) must carry it verbatim.
        let mut c = corpus_with(fireball());
        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"fireball","field":"level","value":4,
                "source":"Endara/House Rules.md#fireball"}]"#,
        )
        .unwrap();
        let report = ov.apply(&mut c).unwrap();
        assert_eq!(report[0].source, "Endara/House Rules.md#fireball");
        let note = &c.house_rules["fireball"][0];
        assert_eq!(note.source, "Endara/House Rules.md#fireball");
        assert_eq!(note.field, "level");
        assert_eq!(note.value, "4");
        // The wiki row flag the badge reads is keyed off the same index.
        assert!(c.is_house_ruled("fireball"));
    }

    #[test]
    fn apply_rewrites_the_row_and_records_the_citation() {
        let mut c = corpus_with(fireball());
        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"GM ruling 2024-06-12"},
                {"kind":"spell","index":"fireball","field":"concentration","value":true,"source":"GM ruling 2024-06-12"}]"#,
        )
        .unwrap();
        let report = ov.apply(&mut c).unwrap();
        assert_eq!(report.len(), 2);
        assert_eq!(report[0].old, "3");
        assert_eq!(report[0].new, "4");
        let s = c.spell("fireball").unwrap();
        assert_eq!(s.level, 4);
        assert!(s.concentration);
        assert!(c.is_house_ruled("fireball"));
        let notes = &c.house_rules["fireball"];
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].field, "level");
        assert_eq!(notes[0].value, "4");
        assert_eq!(notes[0].source, "GM ruling 2024-06-12");
    }

    #[test]
    fn last_entry_wins_per_field() {
        let mut c = corpus_with(fireball());
        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"fireball","field":"range","value":"120 feet","source":"first"},
                {"kind":"spell","index":"fireball","field":"range","value":"240 feet","source":"second"}]"#,
        )
        .unwrap();
        ov.apply(&mut c).unwrap();
        assert_eq!(c.spell("fireball").unwrap().range, "240 feet");
    }

    #[test]
    fn unknown_index_names_close_candidates_and_changes_nothing() {
        let mut c = corpus_with(fireball());
        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"fireballl","field":"level","value":4,"source":"x"}]"#,
        )
        .unwrap();
        let errs = ov.apply(&mut c).unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("close candidates: fireball"), "{errs:?}");
        assert_eq!(c.spell("fireball").unwrap().level, 3);
        assert!(c.house_rules.is_empty());
    }

    #[test]
    fn unsupported_kind_is_refused_by_name() {
        let mut c = Corpus::default();
        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"feature","index":"action-surge","field":"level","value":2,"source":"x"}]"#,
        )
        .unwrap();
        let errs = ov.apply(&mut c).unwrap_err();
        assert!(errs[0].contains("spell rows only"), "{errs:?}");
    }

    #[test]
    fn all_problems_report_in_one_pass() {
        let mut c = corpus_with(fireball());
        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"nope-a","field":"level","value":1,"source":"x"},
                {"kind":"spell","index":"nope-b","field":"range","value":"x","source":"y"}]"#,
        )
        .unwrap();
        assert_eq!(ov.apply(&mut c).unwrap_err().len(), 2);
    }

    #[test]
    fn save_load_roundtrip_and_missing_file_is_empty() {
        let dir = std::env::temp_dir().join(format!("bl_overrides_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested/house-rules.json");
        assert_eq!(Overrides::load(&path).unwrap(), Overrides::default());

        let ov: Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"fireball","field":"ritual","value":true,"source":"cited"}]"#,
        )
        .unwrap();
        ov.save(&path).unwrap();
        assert_eq!(Overrides::load(&path).unwrap(), ov);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
