//! The `Character` level-up application methods (root: `sheet/levelup.rs`).
//! `use super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    /// Add the REDUCED proficiency set granted by multiclassing into a
    /// class (Wiki/03:87 table — e.g. cleric into fighter gains only
    /// light/medium armor + shields, not martial weapons). Used by the
    /// Add Class flow; idempotent.
    pub fn gain_multiclass_proficiencies(&mut self, mc: &crate::database::class::MultiClassing) {
        for prof in &mc.proficiencies {
            self.proficiencies.add_index(&prof.index);
        }
    }

    /// Apply a level-up plan. `hp_gain` is the rolled or fixed amount
    /// (caller decides; `plan.hp_fixed` is the fixed option). `asi`
    /// distributes ASI points onto score bases (PHB: 2 to one or 1+1).
    /// `new_subclass` picks from `plan.subclass_options` (index, name)
    /// and grants that subclass's features for all levels up to the
    /// new level. Returns false if the class slot is out of range.
    pub fn apply_level_up(
        &mut self,
        class_pos: usize,
        plan: &LevelUpPlan,
        hp_gain: i64,
        asi: &[(Score, i64)],
        new_subclass: Option<(&str, &str)>,
    ) -> bool {
        if class_pos >= self.classes.classes.len() {
            return false;
        }
        let cl = &mut self.classes[class_pos];
        cl.set_level(plan.new_level);
        if let Some((idx, _name)) = new_subclass {
            // The index is the machine truth; the UI prettifies via the
            // corpus (falling back to the index).
            cl.subclass = idx.to_string();
        }

        self.health.max += hp_gain;
        self.health.current += hp_gain;

        let mut granted: Vec<String> = Vec::new();
        let mut superseded_by_this_level: Vec<Feature> = Vec::new();
        for name in &plan.feature_names {
            let mut effects = plan
                .feature_meters
                .iter()
                .filter(|m| &m.name == name)
                .cloned()
                .map(crate::feature::Effect::Meter)
                .collect::<Vec<_>>();
            effects.extend(
                plan.feature_effects
                    .iter()
                    .filter(|(n, _)| n == name)
                    .flat_map(|(_, es)| es.iter().cloned()),
            );
            if self.has_grant(name) {
                self.merge_feature_meters(name, &effects);
            } else {
                let superseded = self.add_feature(Feature {
                    roll_triggers: Vec::new(),
                    name: name.clone(),
                    source: Some(Source::Single("SRD (2014)".into())),
                    effects,
                });
                granted.push(name.clone());
                superseded_by_this_level.extend(superseded);
            }
        }
        for (score, n) in asi {
            // SRD/Wiki/03: "You can't increase an ability score above
            // 20 using this feature." The clamp is the backstop — the
            // spec validator and the GUI's ASI menu refuse the overflow
            // with a message first.
            let s = self.ability_scores.get_mut(score);
            s.base = (s.base + n).min(20);
        }
        // Provenance ledger: record what this level actually gave, so a
        // level-down can revoke it exactly (rolled HP and feat swaps are
        // not reconstructible from the level number). Re-record (not
        // append) keeps a re-applied level idempotent; the feat tag is
        // patched in by the caller that owns the corpus lookup.
        // A re-applied level must not lose superseded features recorded
        // by the entry it replaces (idempotent re-apply): carry the old
        // entry's superseded list into the new one. Read it BEFORE the
        // retain drops the old entry.
        let carried: Vec<Feature> = self
            .level_grants
            .iter()
            .find(|g| g.class_pos == class_pos && g.level == plan.new_level)
            .into_iter()
            .flat_map(|g| g.superseded_features.clone())
            .collect();
        self.level_grants
            .retain(|g| !(g.class_pos == class_pos && g.level == plan.new_level));
        self.level_grants.push(LevelGrant {
            class_pos,
            class_index: plan.class_index.clone(),
            level: plan.new_level,
            hp: hp_gain,
            feature_names: granted,
            subclass_feature_names: Vec::new(),
            deltas: asi.to_vec(),
            feat: None,
            superseded_features: {
                let mut all = carried;
                all.retain(|f| !superseded_by_this_level.iter().any(|n| n.name == f.name));
                all.extend(superseded_by_this_level);
                all
            },
        });
        // The sheet's derived numbers ride the new level: proficiency
        // bonus (off total level) and spell-slot tables (off caster
        // level, pact kept separate).
        self.sync_proficiency_bonus();
        self.sync_spell_slots();
        self.sync_health_bonuses();
        true
    }

    /// Grant the chosen subclass's prose features (levels up to
    /// `level`). Needs the corpus, so it's a separate step from
    /// `apply_level_up` to keep the sheet corpus-free. Features granted
    /// at exactly `level` are recorded on that level's ledger entry so
    /// a level-down can revoke them.
    pub fn grant_subclass_features(
        &mut self,
        class_pos: usize,
        corpus: &Corpus,
        class_index: &str,
        subclass_index: &str,
        level: i64,
    ) {
        let mut at_this_level: Vec<String> = Vec::new();
        let mut at_this_level_superseded: Vec<Feature> = Vec::new();
        for row in corpus.levels_for(class_index, Some(subclass_index)) {
            if i64::from(row.level) > level {
                continue;
            }
            let exact = i64::from(row.level) == level;
            for f in &row.features {
                if let Some(f) = corpus.feature(&f.index) {
                    let mut effects =
                        crate::sheet::feature::charge_meter(&f.name, &f.desc.join("\n"))
                            .map_or_else(Vec::new, |m| vec![crate::feature::Effect::Meter(m)]);
                    effects.extend(f.effects.iter().cloned());
                    if self.has_grant(&f.name) {
                        // The class row granted a generic feature of this
                        // name first (paladin's meterless "Channel
                        // Divinity"); the subclass row refines it — merge
                        // the meter effects rather than dropping them.
                        self.merge_feature_meters(&f.name, &effects);
                        continue;
                    }
                    let superseded = self.add_feature(Feature {
                        roll_triggers: Vec::new(),
                        name: f.name.clone(),
                        source: Some(Source::Single("SRD (2014)".into())),
                        effects,
                    });
                    if exact {
                        at_this_level.push(f.name.clone());
                        at_this_level_superseded.extend(superseded);
                    }
                }
            }
        }
        if !at_this_level.is_empty()
            && let Some(g) = self
                .level_grants
                .iter_mut()
                .find(|g| g.class_pos == class_pos && g.level == level)
        {
            g.subclass_feature_names.extend(at_this_level);
            g.superseded_features.extend(at_this_level_superseded);
        }
    }

    /// Add the subclass's expanded spell list (`DatabaseSubclass::spells`:
    /// SRD domain/patron spells, Tasha's optional expanded lists) up to
    /// `level`. Retroactive: calling at any level grants every entry whose
    /// prerequisite level has been reached. Prepared casters always have
    /// them prepared; spellbook/known casters get them in the book/known
    /// list. Returns Err listing spell names missing from the corpus —
    /// that is the pack-coverage signal, never a silent skip.
    pub fn grant_subclass_spells(
        &mut self,
        corpus: &Corpus,
        subclass_index: &str,
        level: i64,
    ) -> Result<Vec<String>, Vec<String>> {
        let Some(sub) = corpus.subclasses.iter().find(|s| s.index == subclass_index) else {
            return Ok(Vec::new());
        };
        let prepared = matches!(
            self.casting_mechanic(),
            Some(crate::sheet::class::CastingMechanic::Prepared)
        );
        let mut granted = Vec::new();
        let mut unresolved = Vec::new();
        for entry in &sub.spells {
            let at = entry
                .prerequisites
                .iter()
                .map(|p| p.level())
                .min()
                .unwrap_or(1);
            if at > level {
                continue;
            }
            let want = &entry.spell;
            let Some(db) = corpus.spells.iter().find(|s| s.index == want.index) else {
                let name = if want.name.is_empty() {
                    want.index.clone()
                } else {
                    want.name.clone()
                };
                let norm = |s: &str| -> String {
                    s.chars()
                        .filter(|c| !c.is_whitespace())
                        .flat_map(char::to_lowercase)
                        .collect::<String>()
                };
                if !self
                    .spells
                    .spells
                    .values()
                    .any(|s| norm(&s.name) == norm(&name))
                {
                    unresolved.push(name);
                }
                continue;
            };
            match crate::sheet::spells::Spell::try_from_database(db.clone(), self) {
                Ok(mut sp) => {
                    sp.prepared = prepared || db.level == 0;
                    granted.push(sp.name.clone());
                    self.spells.spells.insert(sp.name.clone(), sp);
                }
                Err(e) => unresolved.push(format!("{}: {e}", want.index)),
            }
        }
        // Expanded-table swaps (Clockwork Magic's clause): the table
        // grants `from`, the sheet learns `to` instead. The grant is
        // retroactive, so without this pass every later level-up would
        // resurrect the swapped-out spell.
        for swap in &self.expanded_swaps {
            let in_table = sub.spells.iter().any(|e| {
                let at = e.prerequisites.iter().map(|p| p.level()).min().unwrap_or(1);
                at <= level
                    && (crate::database::grants::name_eq(&e.spell.index, &swap.from)
                        || crate::database::grants::name_eq(&e.spell.name, &swap.from))
            });
            if !in_table {
                continue;
            }
            if let Some(k) = self
                .spells
                .spells
                .keys()
                .find(|k| crate::database::grants::name_eq(k, &swap.from))
                .cloned()
            {
                self.spells.spells.remove(&k);
                granted.retain(|g| !crate::database::grants::name_eq(g, &k));
            }
            let already = self
                .spells
                .spells
                .values()
                .any(|s| crate::database::grants::name_eq(&s.name, &swap.to));
            if already {
                continue;
            }
            let found = corpus
                .spells
                .iter()
                .find(|s| {
                    crate::database::grants::name_eq(&s.index, &swap.to)
                        || crate::database::grants::name_eq(&s.name, &swap.to)
                })
                .cloned();
            match found {
                Some(db) => {
                    match crate::sheet::spells::Spell::try_from_database(db.clone(), self) {
                        Ok(mut sp) => {
                            sp.prepared = prepared || db.level == 0;
                            granted.push(sp.name.clone());
                            self.spells.spells.insert(sp.name.clone(), sp);
                        }
                        Err(e) => unresolved.push(format!("{}: {e}", swap.to)),
                    }
                }
                None => unresolved.push(swap.to.clone()),
            }
        }
        if unresolved.is_empty() {
            Ok(granted)
        } else {
            unresolved.sort();
            unresolved.dedup();
            Err(unresolved)
        }
    }
}
