//! Index building and the typed lookups.

use super::*;

impl Corpus {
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

    pub fn race(&self, index: &str) -> Option<&crate::database::race::Race> {
        self.races.iter().find(|r| r.index == index)
    }

    pub fn subrace(&self, index: &str) -> Option<&crate::database::race::DatabaseSubrace> {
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
