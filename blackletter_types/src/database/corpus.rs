//! Startup corpus loader (plan Task 4.1): loads the vendored
//! 5e-database SRD JSON into indexed in-memory tables. Every entry is
//! edition-tagged; the default and only auto-loaded edition is 2014.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use super::{
    background::Background,
    class::DatabaseClass,
    companion::{DatabaseCompanion, StatBlock},
    condition::Condition,
    feat::DatabaseFeat,
    feature::DatabaseFeature,
    item::{Equipment, EquipmentCategory},
    level::DatabaseLevel,
    magic_item::MagicItem,
    monster::DatabaseMonster,
    race::Race,
    reference::{Edition, Reference},
    rule_section::RuleSection,
    skill::Skill,
    spell::DatabaseSpell,
    subclass::DatabaseSubclass,
    traits::Trait as DatabaseTrait,
};

/// Expand every equipment_category-backed option set on class and
/// background rows into concrete members. Runs at corpus load AND after
/// every pack merge, so pack-provided rows get the same treatment as
/// SRD rows.
fn expand_class_option_sets(
    classes: &mut [DatabaseClass],
    backgrounds: &mut [Background],
    categories: &[EquipmentCategory],
) {
    for class in classes {
        for opt in &mut class.starting_equipment_options {
            opt.expand_categories(categories);
        }
        for opt in &mut class.proficiency_choices {
            opt.expand_categories(categories);
        }
    }
    for bg in backgrounds {
        for opt in &mut bg.proficiency_choices {
            opt.expand_categories(categories);
        }
        for opt in &mut bg.starting_equipment_options {
            opt.expand_categories(categories);
        }
    }
}

/// The whole SRD, indexed. Immutable after load.
#[derive(Debug, Clone, Default)]
pub struct Corpus {
    pub edition: Edition,
    pub spells: Vec<DatabaseSpell>,
    pub items: Vec<Equipment>,
    pub equipment_categories: Vec<EquipmentCategory>,
    pub feats: Vec<DatabaseFeat>,
    pub levels: Vec<DatabaseLevel>,
    pub features: Vec<DatabaseFeature>,
    pub races: Vec<Race>,
    pub subraces: Vec<super::race::DatabaseSubrace>,
    pub classes: Vec<DatabaseClass>,
    pub subclasses: Vec<DatabaseSubclass>,
    pub backgrounds: Vec<Background>,
    pub traits: Vec<DatabaseTrait>,
    pub conditions: Vec<Condition>,
    /// Wiki-only reference tables: never granted onto sheets,
    /// browsed/searched by the wiki tab and CLI (plan wiki Phase A).
    pub magic_items: Vec<MagicItem>,
    pub skills: Vec<Skill>,
    pub rule_sections: Vec<RuleSection>,
    /// SRD creature stat blocks. Not granted onto sheets directly; the
    /// companion layer points at them for monster-backed minions
    /// (familiars, beast companions, thralls) and the wiki browses them.
    pub monsters: Vec<DatabaseMonster>,
    /// Owner-linked creature definitions (`5e-SRD-Companions.json`):
    /// stat FORMULAS over the owner, granted by `Effect::Companion`.
    pub companions: Vec<DatabaseCompanion>,
    /// Indexes of rows a merged content pack ADDED or REPLACED (system
    /// and campaign layers). SRD-only corpora leave this empty; the
    /// wiki stamps rows `Pack` from it. Indexes are globally unique
    /// across tables here — `build_indexes` already relies on that.
    pub pack_touched: std::collections::HashSet<String>,
    /// Applied house rules (roadmap item 3): index -> the per-field
    /// notes `Overrides::apply` recorded, citations included. The rows
    /// themselves carry the ruled values; this map is the join that
    /// answers "what did WE rule, and where does the ruling come from".
    pub house_rules: std::collections::BTreeMap<String, Vec<HouseRuleNote>>,
    /// Visibility corpus tags (VTT plan Phase 0): index -> non-default
    /// visibility, loaded from a pack sidecar `visibility.json`
    /// (`[{"index": "manticore-king", "visibility": "dm-only"}]`).
    /// Absent = Public; the SRD never appears here. The wiki stamps
    /// rows from this map, and the Player Window filters on the stamp.
    /// (Plain field: `Corpus` is a runtime type, not a serde type —
    /// the sidecar rows are the serde surface.)
    pub visibility: std::collections::BTreeMap<String, super::super::wiki::entry::Visibility>,
    indexes: CorpusIndexes,
}

/// One row of a pack's `visibility.json` sidecar.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
struct VisibilityTag {
    index: String,
    visibility: super::super::wiki::entry::Visibility,
}

/// One applied house-rule note: which field changed on a corpus row,
/// the ruled value as display text, and the citation (session, ruling
/// date, or `Wiki/NN:line` reference) — the doc_id discipline the
/// provenance work established, applied to house rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HouseRuleNote {
    pub field: String,
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
struct CorpusIndexes {
    by_index: HashMap<String, usize>,
    class_levels: HashMap<(String, Option<String>), Vec<usize>>,
    /// Monster indexes live apart from `by_index`: the SRD reuses names
    /// across tables (monster `druid` vs class `druid`, monster `pony`
    /// vs item `pony`), and `by_index` must stay globally unique for
    /// cross-table reference resolution.
    monster_by_index: HashMap<String, usize>,
    /// Companion definitions likewise keep their own index space: a
    /// companion named `drake-companion` sits beside the FEATURE of the
    /// same name that grants it.
    companion_by_index: HashMap<String, usize>,
}

impl Corpus {
    /// Load every `5e-SRD-*.json` under `dir` (e.g.
    /// `5e-database/src/2014/en`). Missing optional files are skipped;
    /// malformed JSON is an error.
    pub fn load(dir: &Path, edition: Edition) -> Result<Self> {
        let mut c = Corpus {
            edition,
            ..Default::default()
        };
        read(&dir.join("5e-SRD-Spells.json"), &mut c.spells)?;
        read(&dir.join("5e-SRD-Equipment.json"), &mut c.items)?;
        read(
            &dir.join("5e-SRD-Equipment-Categories.json"),
            &mut c.equipment_categories,
        )?;
        read(&dir.join("5e-SRD-Feats.json"), &mut c.feats)?;
        read(&dir.join("5e-SRD-Levels.json"), &mut c.levels)?;
        read(&dir.join("5e-SRD-Features.json"), &mut c.features)?;
        read(&dir.join("5e-SRD-Races.json"), &mut c.races)?;
        read(&dir.join("5e-SRD-Subraces.json"), &mut c.subraces)?;
        read(&dir.join("5e-SRD-Classes.json"), &mut c.classes)?;
        read(&dir.join("5e-SRD-Backgrounds.json"), &mut c.backgrounds)?;

        // Expand equipment_category option sets into concrete members so
        // wizard prompts (plan Task 5.1) can list real candidates.
        expand_class_option_sets(&mut c.classes, &mut c.backgrounds, &c.equipment_categories);
        read(&dir.join("5e-SRD-Subclasses.json"), &mut c.subclasses)?;
        read(&dir.join("5e-SRD-Traits.json"), &mut c.traits)?;
        read(&dir.join("5e-SRD-Conditions.json"), &mut c.conditions)?;
        read(&dir.join("5e-SRD-Magic-Items.json"), &mut c.magic_items)?;
        read(&dir.join("5e-SRD-Skills.json"), &mut c.skills)?;
        read(&dir.join("5e-SRD-Rule-Sections.json"), &mut c.rule_sections)?;
        read(&dir.join("5e-SRD-Monsters.json"), &mut c.monsters)?;
        read(&dir.join("5e-SRD-Companions.json"), &mut c.companions)?;
        // Pack sidecar: visibility tags (VTT plan Phase 0). Optional;
        // absent = everything Public.
        c.load_visibility_sidecar(dir)?;
        c.build_indexes();
        Ok(c)
    }

    /// Find the vendored 2014 corpus: `$BLACKLETTER_SRD_DIR`, then
    /// `srd/2014/en` (the in-repo vendored corpus) and
    /// `5e-database/src/2014/en` (a dev clone) relative to the cwd and
    /// to the executable's ancestors (dev builds walk up out of
    /// `target/`).
    pub fn load_vendored() -> Result<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(dir) = std::env::var("BLACKLETTER_SRD_DIR") {
            candidates.push(dir.into());
        }
        let mut up = Some(std::env::current_dir()?);
        while let Some(dir) = up {
            for sub in ["srd/2014/en", "5e-database/src/2014/en"] {
                candidates.push(dir.join(sub));
            }
            up = dir.parent().map(std::path::Path::to_path_buf);
        }
        if let Ok(exe) = std::env::current_exe() {
            let mut up = exe.parent().map(Path::to_path_buf);
            for _ in 0..6 {
                let Some(dir) = up else { break };
                for sub in ["srd/2014/en", "5e-database/src/2014/en"] {
                    candidates.push(dir.join(sub));
                }
                up = dir.parent().map(Path::to_path_buf);
            }
        }
        for cand in candidates {
            if cand.join("5e-SRD-Spells.json").is_file() {
                return Self::load(&cand, Edition::Y2014);
            }
        }
        anyhow::bail!("no vendored 5e-database found; set BLACKLETTER_SRD_DIR")
    }

    /// Merge a content pack from `dir`: the same optional
    /// `5e-SRD-*.json` filenames as `load`. Rows are UPSERTED by index:
    /// a pack row with an existing index REPLACES that row in its table
    /// (not just in the index map), otherwise it is appended — so
    /// pickers never show a shadowed row twice.
    ///
    /// Two layers load at startup, in this order: the SYSTEM pack
    /// (`~/.config/blackletter/corpus`) and the CAMPAIGN pack
    /// (`<campaign root>/corpus`, shipped inside the campaign folder so
    /// a copied/synced campaign carries its own non-SRD content). The
    /// campaign layer merges last, so campaign rows win on duplicate
    /// indexes. Runtime-only private data: NEVER commit scraped
    /// non-SRD content into the repo — SRD is CC-BY/OGL, owned books
    /// are not.
    /// Was this index added or replaced by a merged content pack?
    #[must_use]
    pub fn from_pack(&self, index: &str) -> bool {
        self.pack_touched.contains(index)
    }

    /// Does a house rule touch this index (after `Overrides::apply`)?
    #[must_use]
    pub fn is_house_ruled(&self, index: &str) -> bool {
        self.house_rules.contains_key(index)
    }

    pub fn merge_dir(&mut self, dir: &Path) -> Result<()> {
        merge_by_index(
            &mut self.spells,
            dir,
            "5e-SRD-Spells.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.items,
            dir,
            "5e-SRD-Equipment.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.feats,
            dir,
            "5e-SRD-Feats.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.levels,
            dir,
            "5e-SRD-Levels.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.features,
            dir,
            "5e-SRD-Features.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.races,
            dir,
            "5e-SRD-Races.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.subraces,
            dir,
            "5e-SRD-Subraces.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.classes,
            dir,
            "5e-SRD-Classes.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.subclasses,
            dir,
            "5e-SRD-Subclasses.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.backgrounds,
            dir,
            "5e-SRD-Backgrounds.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.traits,
            dir,
            "5e-SRD-Traits.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.conditions,
            dir,
            "5e-SRD-Conditions.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.magic_items,
            dir,
            "5e-SRD-Magic-Items.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.skills,
            dir,
            "5e-SRD-Skills.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.rule_sections,
            dir,
            "5e-SRD-Rule-Sections.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.equipment_categories,
            dir,
            "5e-SRD-Equipment-Categories.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.monsters,
            dir,
            "5e-SRD-Monsters.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        merge_by_index(
            &mut self.companions,
            dir,
            "5e-SRD-Companions.json",
            |e| &e.index,
            &mut self.pack_touched,
        )?;
        // Visibility sidecar: later layers override earlier ones.
        self.load_visibility_sidecar(dir)?;
        // A pack class row's equipment_category prompts must expand too:
        // load() only ever saw the SRD's class rows, so a pack class
        // (artificer's artisan's-tools choice) kept an unexpanded set and
        // its prompt had zero candidates to pick from.
        expand_class_option_sets(
            &mut self.classes,
            &mut self.backgrounds,
            &self.equipment_categories,
        );
        self.build_indexes();
        Ok(())
    }

    /// Read `dir/visibility.json` (optional) into the visibility map.
    /// Later merges win, matching every other pack layer's semantics.
    fn load_visibility_sidecar(&mut self, dir: &Path) -> Result<()> {
        let path = dir.join("visibility.json");
        if !path.is_file() {
            return Ok(());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let rows: Vec<VisibilityTag> =
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        for t in rows {
            self.visibility.insert(t.index, t.visibility);
        }
        Ok(())
    }

    /// Rebuild every lookup map from the row tables. A caller that
    /// appends rows to a loaded corpus (a pack merge, a test fixture)
    /// must call this, or the new rows stay invisible to every
    /// index-backed lookup (`spell`, `monster`, `companion`, ...).
    pub fn build_indexes(&mut self) {
        let mut by_index = HashMap::new();
        macro_rules! index {
            ($field:ident) => {
                for (i, e) in self.$field.iter().enumerate() {
                    by_index.insert(e.index.clone(), i);
                }
            };
        }
        index!(spells);
        index!(items);
        index!(feats);
        index!(features);
        index!(races);
        index!(subraces);
        index!(classes);
        index!(subclasses);
        index!(backgrounds);
        index!(traits);
        index!(conditions);
        index!(magic_items);
        index!(skills);
        index!(rule_sections);
        let mut monster_by_index = HashMap::new();
        for (i, m) in self.monsters.iter().enumerate() {
            monster_by_index.insert(m.index.clone(), i);
        }
        let mut companion_by_index = HashMap::new();
        for (i, c) in self.companions.iter().enumerate() {
            companion_by_index.insert(c.index.clone(), i);
        }
        // Link every subclass into its class's subclass list (the
        // level-up picker reads the class row, not the subclass table):
        // user-pack subclasses would otherwise never be offered.
        let mut missing: Vec<(String, Reference)> = Vec::new();
        for s in &self.subclasses {
            if let Some(&cp) = by_index.get(&s.class.index) {
                let cls = &self.classes[cp];
                if !cls.subclasses.iter().any(|r| r.index == s.index) {
                    missing.push((
                        cls.index.clone(),
                        Reference {
                            index: s.index.clone(),
                            name: s.name.clone(),
                            url: s.url.clone(),
                        },
                    ));
                }
            }
        }
        for (class_index, r) in missing {
            let cp = by_index[&class_index];
            self.classes[cp].subclasses.push(r);
        }
        let mut class_levels = HashMap::new();
        for (i, l) in self.levels.iter().enumerate() {
            class_levels
                .entry((
                    l.class.index.clone(),
                    l.subclass.as_ref().map(|s| s.index.clone()),
                ))
                .or_insert_with(Vec::new)
                .push(i);
        }
        self.indexes = CorpusIndexes {
            by_index,
            class_levels,
            monster_by_index,
            companion_by_index,
        };
    }

    /// Whether any table holds this SRD index (indexes are globally
    /// unique across the corpus).
    #[must_use]
    pub fn has_index(&self, index: &str) -> bool {
        self.indexes.by_index.contains_key(index)
    }

    pub fn equipment_category(&self, index: &str) -> Option<&EquipmentCategory> {
        self.equipment_categories.iter().find(|e| e.index == index)
    }

    pub fn item(&self, index: &str) -> Option<&Equipment> {
        self.items.iter().find(|e| e.index == index)
    }

    pub fn feature(&self, index: &str) -> Option<&DatabaseFeature> {
        self.features.iter().find(|e| e.index == index)
    }

    pub fn spell(&self, index: &str) -> Option<&DatabaseSpell> {
        self.spells.iter().find(|e| e.index == index)
    }

    pub fn class(&self, index: &str) -> Option<&DatabaseClass> {
        self.classes.iter().find(|c| c.index == index)
    }

    pub fn race(&self, index: &str) -> Option<&super::race::Race> {
        self.races.iter().find(|r| r.index == index)
    }

    pub fn subrace(&self, index: &str) -> Option<&super::race::DatabaseSubrace> {
        self.subraces.iter().find(|r| r.index == index)
    }

    pub fn background(&self, index: &str) -> Option<&Background> {
        self.backgrounds.iter().find(|b| b.index == index)
    }

    pub fn magic_item(&self, index: &str) -> Option<&MagicItem> {
        self.magic_items.iter().find(|m| m.index == index)
    }

    pub fn skill(&self, index: &str) -> Option<&Skill> {
        self.skills.iter().find(|s| s.index == index)
    }

    pub fn rule_section(&self, index: &str) -> Option<&RuleSection> {
        self.rule_sections.iter().find(|r| r.index == index)
    }

    pub fn monster(&self, index: &str) -> Option<&DatabaseMonster> {
        self.indexes
            .monster_by_index
            .get(index)
            .map(|&i| &self.monsters[i])
    }

    pub fn companion(&self, index: &str) -> Option<&DatabaseCompanion> {
        self.indexes
            .companion_by_index
            .get(index)
            .map(|&i| &self.companions[i])
    }

    /// Monster indexes the sheet's companions stand inside. A companion
    /// row on a sheet names a *definition*; the stat block it points at
    /// is a separate monster row, and only a corpus can make that hop —
    /// the wiki's `owned:` lens takes the result as
    /// `SheetLens::owned_monsters`. Formula-backed companions (a drake, a
    /// steel defender) own no monster row and contribute nothing.
    #[must_use]
    pub fn owned_monsters(
        &self,
        c: &crate::sheet::Character,
    ) -> std::collections::BTreeSet<String> {
        c.companions
            .companions
            .iter()
            .filter_map(|comp| self.companion(&comp.index))
            .filter_map(|def| match &def.stat_block {
                StatBlock::Monster(mi) => Some(mi.clone()),
                StatBlock::Own => None,
            })
            .collect()
    }

    /// The features a class grants at a level (the class's own level row,
    /// subclass rows excluded — those come via `levels_for` once chosen).
    /// The creation wizard and level-up flow both drive grants from this
    /// (plan Task 5.1/5.2).
    #[must_use]
    pub fn level_features(&self, class_index: &str, level: i32) -> Vec<&DatabaseFeature> {
        self.levels
            .iter()
            .filter(|l| l.class.index == class_index && l.subclass.is_none() && l.level == level)
            .flat_map(|l| l.features.iter())
            .filter_map(|f| self.feature(&f.index))
            .collect()
    }

    /// The class's own level row at a level (subclass rows excluded) —
    /// source of the per-level `cantrips_known` / `spells_known` counts
    /// the creation wizard's spell steps drive (plan Task 5.1).
    #[must_use]
    pub fn level_row(&self, class_index: &str, level: i32) -> Option<&DatabaseLevel> {
        self.levels
            .iter()
            .find(|l| l.class.index == class_index && l.subclass.is_none() && l.level == level)
    }

    /// The class's spell list at a spell level (0 = cantrips). Drives the
    /// wizard's starting-spell pickers (plan Task 5.1).
    #[must_use]
    pub fn class_spell_list(&self, class_index: &str, spell_level: i64) -> Vec<&DatabaseSpell> {
        self.spells
            .iter()
            .filter(|s| s.level == spell_level && s.classes.iter().any(|c| c.index == class_index))
            .collect()
    }

    /// Spells ELIGIBLE for that class's picks at a spell level: the class
    /// list plus the subclass's expanded-table entries. XGE p.74/TCE
    /// expanded lists state the listed spells "count as <class> spells
    /// for you", so they are legal known-spell picks, wizard-book fills,
    /// and Mystic Arcanum picks (e.g. Genie's wish at 9th). Deduplicated
    /// by index; unknown expanded refs are skipped (the grant path
    /// hard-errors on those separately).
    #[must_use]
    pub fn class_spell_list_with_expanded(
        &self,
        class_index: &str,
        subclass_index: Option<&str>,
        spell_level: i64,
    ) -> Vec<&DatabaseSpell> {
        let mut list = self.class_spell_list(class_index, spell_level);
        let Some(sub) = subclass_index else {
            return list;
        };
        let Some(row) = self
            .subclasses
            .iter()
            .find(|s| s.index == sub || s.name.eq_ignore_ascii_case(sub))
        else {
            return list;
        };
        for e in &row.spells {
            if list.iter().any(|s| s.index == e.spell.index) {
                continue;
            }
            if let Some(sp) = self.spells.iter().find(|s| s.index == e.spell.index)
                && sp.level == spell_level
            {
                list.push(sp);
            }
        }
        list
    }

    /// The level rows for a class (optionally narrowed to a subclass),
    /// sorted by level.
    #[must_use]
    pub fn levels_for(
        &self,
        class_index: &str,
        subclass_index: Option<&str>,
    ) -> Vec<&DatabaseLevel> {
        let mut rows: Vec<&DatabaseLevel> = match subclass_index {
            Some(sub) => self
                .indexes
                .class_levels
                .get(&(class_index.to_string(), Some(sub.to_string())))
                .map(|idxs| idxs.iter().map(|i| &self.levels[*i]).collect())
                .unwrap_or_default(),
            None => self
                .levels
                .iter()
                .filter(|l| l.class.index == class_index && l.subclass.is_none())
                .collect(),
        };
        rows.sort_by_key(|l| l.level);
        rows
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &Path, out: &mut Vec<T>) -> Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let parsed = serde_json::from_str::<Vec<T>>(&text)
        .with_context(|| format!("parsing {}", path.display()))?;
    out.extend(parsed);
    Ok(())
}

/// Read `dir/file` (optional) and UPSERT its rows into `table` by
/// `index_of`: a row whose index already exists REPLACES it in place,
/// otherwise it is appended. Later merges win, so the campaign layer
/// (merged last) shadows the system pack and the SRD.
fn merge_by_index<T>(
    table: &mut Vec<T>,
    dir: &Path,
    file: &str,
    index_of: fn(&T) -> &String,
    touched: &mut std::collections::HashSet<String>,
) -> Result<()>
where
    T: serde::de::DeserializeOwned,
{
    // Parse row-by-row so a bad row is named by its index instead of a
    // bare line/column in a multi-thousand-line file.
    let path = dir.join(file);
    if !path.exists() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let rows: Vec<serde_json::Value> = serde_json::from_str(&text)
        .map_err(|e| anyhow::anyhow!("parsing {}: {e}", path.display()))?;
    for raw in rows {
        let id = raw
            .get("index")
            .and_then(|i| i.as_str())
            .unwrap_or("<no index>")
            .to_string();
        let row: T = serde_json::from_value(raw)
            .map_err(|e| anyhow::anyhow!("{}: row {id:?}: {e}", path.display()))?;
        match table.iter().position(|e| index_of(e) == index_of(&row)) {
            Some(i) => table[i] = row,
            None => table.push(row),
        }
        touched.insert(id);
    }
    Ok(())
}

#[cfg(all(test, feature = "serde"))]
mod tests {
    use super::*;

    fn corpus() -> Corpus {
        // The corpus is vendored in-repo under `srd/` — tests must
        // never reach outside the project.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads")
    }

    #[test]
    fn corpus_loads_all_tables() {
        let c = corpus();
        assert_eq!(c.edition, Edition::Y2014);
        assert!(c.spells.len() > 300, "spells: {}", c.spells.len());
        assert!(c.items.len() > 200, "items: {}", c.items.len());
        assert!(c.features.len() > 300, "features: {}", c.features.len());
        assert_eq!(c.levels.len(), 290);
        assert!(c.classes.iter().any(|k| k.index == "sorcerer"));
        assert!(c.item("club").is_some());
        assert!(c.spell("fireball").is_some());
    }

    #[test]
    fn owned_monsters_hops_a_sheet_companion_to_its_stat_block() {
        use crate::sheet::{Character, companion::Companion};
        let mut c = corpus();
        // The vendored SRD has no companion layer (the rows live in the
        // private pack), so the test carries its own.
        for row in [
            r#"{"index":"gym-zombie","name":"Gym Zombie","stat_block":{"Monster":"zombie"}}"#,
            r#"{"index":"gym-drake","name":"Gym Drake","stat_block":"Own"}"#,
        ] {
            c.companions.push(serde_json::from_str(row).unwrap());
        }
        // Rows appended after load need the maps rebuilt or every lookup
        // below silently misses them.
        c.build_indexes();
        let mut sheet = Character::default();
        for index in ["gym-zombie", "gym-drake", "not-a-row"] {
            sheet.companions.companions.push(Companion {
                index: index.into(),
                ..Default::default()
            });
        }
        // The thrall's block is owned; the formula-backed drake owns no
        // monster row, and an unknown definition contributes nothing.
        assert_eq!(
            c.owned_monsters(&sheet),
            ["zombie".to_string()].into_iter().collect()
        );
    }

    #[test]
    fn wiki_reference_tables_load_and_resolve() {
        // Wiki Phase A: the three vendored-but-previously-unparsed tables
        // load, resolve by index, and participate in the global index map.
        let c = corpus();
        assert_eq!(c.magic_items.len(), 362, "magic items");
        assert_eq!(c.skills.len(), 18, "skills");
        assert_eq!(c.rule_sections.len(), 33, "rule sections");
        assert_eq!(c.monsters.len(), 334, "monsters");
        let wolf = c.monster("wolf").expect("wolf stat block");
        assert_eq!(wolf.armor_class.first().map(|a| a.value), Some(13));
        assert_eq!(wolf.hit_points, 11);
        assert!(wolf.actions.iter().any(|a| a.name == "Bite"));
        let mi = c.magic_item("adamantine-armor").expect("adamantine armor");
        assert_eq!(mi.rarity.name, "Uncommon");
        assert_eq!(mi.equipment_category.index, "armor");
        let sk = c.skill("acrobatics").expect("acrobatics skill");
        assert_eq!(sk.ability_score.index, "dex");
        let rs = c
            .rule_section("the-order-of-combat")
            .expect("order of combat section");
        assert!(rs.desc.contains("Order of Combat"));
        assert!(c.has_index("adamantine-armor"));
        assert!(c.has_index("acrobatics"));
        assert!(c.has_index("the-order-of-combat"));
    }

    #[test]
    fn merge_dir_upserts_wiki_tables() {
        // A pack row sharing a magic-item index replaces it in place
        // (same UPSERT semantics as the sheet-facing tables).
        let dir = std::env::temp_dir().join(format!("bl_wiki_pack_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Magic-Items.json"),
            r#"[{"index":"adamantine-armor","name":"Campaign Adamantine","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""}]"#,
        )
        .unwrap();
        let mut c = corpus();
        let before = c.magic_items.len();
        c.merge_dir(&dir).expect("pack merges");
        assert_eq!(c.magic_items.len(), before, "upsert must not duplicate");
        assert_eq!(
            c.magic_item("adamantine-armor").unwrap().name,
            "Campaign Adamantine"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merge_dir_expands_pack_class_option_sets() {
        // load() only expands the SRD's class rows; a pack class row with
        // an equipment_category prompt (the artificer's artisan's-tools
        // choice) must expand too, or its prompt has zero candidates.
        let dir = std::env::temp_dir().join(format!("bl_class_pack_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Classes.json"),
            r#"[{"index":"pack-tester","name":"Pack Tester","hit_die":8,"proficiency_choices":[
                {"desc":"One type of artisan's tools of your choice","choose":1,"type":"proficiencies",
                 "from":{"option_set_type":"equipment_category",
                         "equipment_category":{"index":"artisans-tools","name":"Artisan's Tools","url":""}}}],
               "starting_equipment":[],"proficiencies":[],"saving_throws":[],"spellcasting":null,
               "subclasses":[],"multiclassing":{},"url":""}]"#,
        )
        .unwrap();
        let mut c = corpus();
        c.merge_dir(&dir).expect("pack merges");
        let row = c.classes.iter().find(|k| k.index == "pack-tester").unwrap();
        let cands = row.proficiency_choices[0].candidates();
        assert!(
            cands.iter().any(|x| x.index == "smiths-tools"),
            "artisan's-tools prompt must expand: {:?}",
            cands.iter().map(|x| &x.index).collect::<Vec<_>>()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merge_dir_records_pack_touched() {
        // Provenance: both a shadowed SRD index and a brand-new pack
        // index are pack-touched; untouched SRD rows are not. This is
        // what stops the wiki from calling pack content SRD.
        let dir = std::env::temp_dir().join(format!("bl_pack_tag_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Magic-Items.json"),
            r#"[{"index":"adamantine-armor","name":"Campaign Adamantine","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""},{"index":"probe-plate","name":"Probe Plate","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""}]"#,
        )
        .unwrap();
        let mut c = corpus();
        c.merge_dir(&dir).expect("pack merges");
        assert!(c.from_pack("adamantine-armor"), "shadowed row is pack");
        assert!(c.from_pack("probe-plate"), "new row is pack");
        assert!(!c.from_pack("bag-of-trimming"), "pure SRD row is not");
        assert!(!c.from_pack("acid-arrow"), "pure SRD row is not");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn level_row_and_class_spell_list_drive_the_wizard_spell_steps() {
        let c = corpus();
        let row = c.level_row("wizard", 1).expect("wizard level-1 row");
        let sc = row.spellcasting.as_ref().expect("wizard spellcasting");
        assert_eq!(sc.cantrips_known, Some(3));
        // The wizard's spellbook count is prose-only (SRD Spellbook
        // section), so the Levels row carries no spells_known column.
        assert_eq!(sc.spells_known, None);
        assert_eq!(c.class_spell_list("wizard", 0).len(), 14, "wizard cantrips");
        assert_eq!(
            c.class_spell_list("wizard", 1).len(),
            27,
            "1st-level wizard spells"
        );
        assert!(c.class_spell_list("wizard", 9).iter().all(|s| s.level == 9));
        let sorc = c.level_row("sorcerer", 1).expect("sorcerer row");
        assert_eq!(
            sorc.spellcasting.as_ref().and_then(|s| s.spells_known),
            Some(2),
            "known casters carry machine-readable counts"
        );
    }

    #[test]
    fn level_features_grant_the_class_rows_set() {
        let c = corpus();
        let names: Vec<String> = c
            .level_features("wizard", 1)
            .iter()
            .map(|f| f.index.clone())
            .collect();
        assert!(names.contains(&"spellcasting-wizard".to_string()));
        assert!(names.contains(&"arcane-recovery".to_string()));
        // Subclass rows must not leak into the class grant set.
        assert!(!names.iter().any(|n| n.contains("school")));
        assert!(c.level_features("wizard", 20).len() >= c.level_features("wizard", 2).len());
        assert!(c.class("wizard").is_some());
        assert!(c.background("acolyte").is_some());
        assert!(c.subrace("high-elf").is_some());
    }

    #[test]
    fn every_level_feature_reference_resolves() {
        // Plan Task 4.1 coverage rule: walk levels 1-20 for every class
        // and assert every feature reference resolves in Features.json.
        let c = corpus();
        let mut rows = 0;
        for class in &c.classes {
            let levels = c.levels_for(&class.index, None);
            assert_eq!(levels.len(), 20, "class {} levels", class.index);
            for l in levels {
                rows += 1;
                for f in &l.features {
                    assert!(
                        c.feature(&f.index).is_some(),
                        "unresolved feature {} at {} level {}",
                        f.index,
                        class.index,
                        l.level
                    );
                }
            }
        }
        assert_eq!(rows, 20 * c.classes.len());
    }

    #[test]
    fn merge_dir_adds_a_non_srd_subclass_pack() {
        // A user content pack (same filenames, 5e-database shape) must
        // show up in subclass tables and drive levels_for grants. The
        // fixture is written into a throwaway temp dir — nothing
        // outside the project is read.
        let dir =
            std::env::temp_dir().join(format!("blackletter-user-pack-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Subclasses.json"),
            r#"[{"index":"test-origin","name":"Test Origin","class":{"index":"sorcerer","name":"Sorcerer","url":"/api/2014/classes/sorcerer"},"subclass_flavor":"Sorcerous Origin","desc":["probe"],"url":""}]"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("5e-SRD-Features.json"),
            r#"[{"index":"test-feature","name":"Test Feature","class":{"index":"sorcerer","name":"Sorcerer","url":"/api/2014/classes/sorcerer"},"subclass":{"index":"test-origin","name":"Test Origin","url":""},"level":6,"prerequisites":[],"desc":["probe feature"],"parent":null,"features":[],"url":""}]"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("5e-SRD-Levels.json"),
            r#"[{"level":6,"ability_score_bonuses":0,"prof_bonus":0,"features":[{"index":"test-feature","name":"Test Feature","url":"/api/2014/features/test-feature"}],"spellcasting":null,"index":"test-origin-6","class":{"index":"sorcerer","name":"Sorcerer","url":"/api/2014/classes/sorcerer"},"subclass":{"index":"test-origin","name":"Test Origin","url":""},"url":""}]"#,
        )
        .unwrap();
        let mut c = corpus();
        let before = (c.subclasses.len(), c.features.len(), c.levels.len());
        c.merge_dir(&dir).expect("user pack merges");
        assert_eq!(c.subclasses.len(), before.0 + 1);
        assert!(c.has_index("test-origin"));
        let rows = c.levels_for("sorcerer", Some("test-origin"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].level, 6);
        assert!(c.feature("test-feature").is_some());
        // The pack subclass must be linked into its class row so the
        // level-up picker offers it (plan_level_up reads class.subclasses).
        let sorc = c.class("sorcerer").expect("sorcerer class");
        assert!(sorc.subclasses.iter().any(|r| r.index == "test-origin"));
        // SRD tables are untouched otherwise (and the test pack must
        // not accidentally read the real ~/.config user pack).
        assert!(!c.has_index("clockwork-soul"), "no pack leak");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merge_dir_campaign_layer_wins_on_duplicate_index() {
        // Two pack layers (system, then campaign): a row sharing an
        // index is UPSERTED — the last-merged layer replaces it in the
        // table, so pickers never show the row twice.
        let tag = std::process::id();
        let sys = std::env::temp_dir().join(format!("bl_pack_sys_{tag}"));
        let camp = std::env::temp_dir().join(format!("bl_pack_camp_{tag}"));
        for (dir, name) in [(&sys, "System Chef"), (&camp, "Campaign Chef")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                dir.join("5e-SRD-Feats.json"),
                format!(
                    r#"[{{"index":"chef","name":"{name}","prerequisites":[],"desc":["probe"],"url":""}}]"#
                ),
            )
            .unwrap();
        }
        let mut c = corpus();
        let before = c.feats.len();
        c.merge_dir(&sys).expect("system pack merges");
        assert_eq!(c.feats.len(), before + 1);
        c.merge_dir(&camp).expect("campaign pack merges");
        assert_eq!(
            c.feats.len(),
            before + 1,
            "campaign layer must not duplicate the row"
        );
        let chefs: Vec<_> = c.feats.iter().filter(|f| f.index == "chef").collect();
        assert_eq!(chefs.len(), 1);
        assert_eq!(chefs[0].name, "Campaign Chef");
        std::fs::remove_dir_all(&sys).ok();
        std::fs::remove_dir_all(&camp).ok();
    }

    #[test]
    fn srd_equipment_and_feat_convert() {
        let c = corpus();
        let club =
            crate::Item::try_from_database(c.item("club").unwrap().clone()).expect("club converts");
        assert_eq!(club.name, "Club");
        assert_eq!(
            club.roll
                .map(|r| r.to_string().trim().to_string())
                .as_deref(),
            Some("1d4")
        );
        let grappler = crate::sheet::feat::Feat::try_from_database(
            c.feats
                .iter()
                .find(|f| f.index == "grappler")
                .unwrap()
                .clone(),
        );
        assert_eq!(grappler.name, "Grappler");
        assert!(grappler.desc.contains("Grappling"));
    }

    #[test]
    fn sorcerer_slot_table_matches_engine_math() {
        // SRD Levels.json carries per-level slots; cross-check the
        // full-caster progression the engine computes for level 5.
        let c = corpus();
        let l5 = &c.levels_for("sorcerer", None)[4];
        let sc = l5.spellcasting.as_ref().expect("sorcerer spellcasting");
        assert_eq!(sc.spell_slots_level_1, Some(4));
        assert_eq!(sc.spell_slots_level_3, Some(2));
        assert_eq!(sc.spells_known, Some(6));
    }
}
