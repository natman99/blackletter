//! Load, merge, and visibility plumbing (root: `database/corpus.rs`).
//! `use super::*` keeps the root's imports and types in scope.

use super::merge::{merge_by_index, read};
use super::*;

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
}
