//! The grants slice of `impl Character` (root: `sheet/mod.rs`).
//! Rust allows an inherent impl across sibling modules; `use
//! super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    /// Add a feature grant (its `Effect::Meter` grants materialize into
    /// live meters immediately).
    /// Add a feature. A TIERED name ("Bardic Inspiration (d8)")
    /// supersedes lower tiers of the same base ("… (d6)"): the SRD
    /// grants scaling dice and use counts as separate per-tier
    /// features, and the sheet shows only the current tier. Returns
    /// the superseded features so the caller's provenance ledger can
    /// re-add them on a level-down.
    pub fn add_feature(
        &mut self,
        feature: crate::feature::Feature,
    ) -> Vec<crate::feature::Feature> {
        let superseded = match feature_tier(&feature.name) {
            Some((base, tier)) => {
                let gone: Vec<_> = self
                    .features
                    .inner
                    .iter()
                    .filter(|f| feature_tier(&f.name).is_some_and(|(b, t)| b == base && t < tier))
                    .cloned()
                    .collect();
                self.features.inner.retain(|f| {
                    !(feature_tier(&f.name).is_some_and(|(b, t)| b == base && t < tier))
                });
                gone
            }
            None => Vec::new(),
        };
        self.features.inner.push(feature);
        self.sync_grant_meters();
        superseded
    }
    /// A re-granted feature name (the paladin class row grants a generic
    /// "Channel Divinity"; the oath row refines it with the metered pool)
    /// merges its `Effect::Meter` grants into the existing feature instead
    /// of being discarded by name-dedup. Deduped by meter name.
    pub fn merge_feature_meters(&mut self, name: &str, effects: &[crate::feature::Effect]) {
        let mut merged = false;
        if let Some(f) = self.features.inner.iter_mut().find(|f| f.name == name) {
            for e in effects {
                if let crate::feature::Effect::Meter(m) = e
                    && !f.effects.iter().any(|existing| {
                        matches!(existing,
                            crate::feature::Effect::Meter(em) if em.name == m.name)
                    })
                {
                    f.effects.push(e.clone());
                    merged = true;
                }
            }
        }
        if merged {
            self.sync_grant_meters();
        }
    }
    /// Add a feat grant.
    pub fn add_feat(&mut self, feat: Feat) {
        self.feats.push(feat);
        self.sync_grant_meters();
    }
    /// Attach the feat name to the ledger entry for `class_pos` at
    /// `level` (the level-up flow calls this after `add_feat`, since
    /// the corpus lookup lives outside the sheet).
    pub fn tag_level_feat(&mut self, class_pos: usize, level: i64, feat: &str) {
        if let Some(g) = self
            .level_grants
            .iter_mut()
            .find(|g| g.class_pos == class_pos && g.level == level)
        {
            g.feat = Some(feat.to_string());
        }
    }
    /// Revoke everything the ledger says `class_pos` gained on entering
    /// `level`: HP, class + subclass features, ASI bumps, and any feat
    /// taken instead. Returns the consumed entry — `None` when that
    /// level has no ledger entry (a level granted outside the level-up
    /// flow, or a sheet predating the ledger, in which case there is
    /// nothing to revoke honestly).
    pub fn revoke_level_grants(&mut self, class_pos: usize, level: i64) -> Option<LevelGrant> {
        let i = self
            .level_grants
            .iter()
            .position(|g| g.class_pos == class_pos && g.level == level)?;
        let grant = self.level_grants.remove(i);
        self.health.max = (self.health.max - grant.hp).max(1);
        self.health.current = self.health.current.min(self.health.max);
        for (score, n) in &grant.deltas {
            let s = self.ability_scores.get_mut(score);
            s.base = (s.base - n).max(1);
        }
        for name in grant
            .feature_names
            .iter()
            .chain(&grant.subclass_feature_names)
        {
            self.features.inner.retain(|f| &f.name != name);
        }
        if let Some(name) = &grant.feat {
            self.feats.retain(|f| &f.name != name);
        }
        // The tier this level replaced comes back: level 5 -> 4 puts
        // "Bardic Inspiration (d6)" back on the sheet.
        for f in grant.superseded_features.clone() {
            if !self.features.inner.iter().any(|cur| cur.name == f.name) {
                self.features.inner.push(f);
            }
        }
        self.prune_grant_meters();
        self.sync_health_bonuses();
        Some(grant)
    }
    /// A class was removed from slot `removed_pos`: ledger entries for
    /// it are dropped, and every higher slot's `class_pos` shifts down
    /// so the ledger keeps pointing at the right class.
    pub fn shift_class_pos_after_removal(&mut self, removed_pos: usize) {
        self.level_grants.retain(|g| g.class_pos != removed_pos);
        for g in &mut self.level_grants {
            if g.class_pos > removed_pos {
                g.class_pos -= 1;
            }
        }
    }
    /// Add a trait grant.
    pub fn add_trait(&mut self, trait_: Trait) {
        self.traits.push(trait_);
        self.sync_grant_meters();
    }
    /// Add a condition (respects condition immunities; returns whether it
    /// was applied).
    pub fn add_condition(&mut self, condition: Condition) -> bool {
        if !self.can_be_conditioned(&condition.kind) {
            return false;
        }
        self.conditions.conditions.push(condition);
        true
    }
    /// Equip an inventory item by name so its effects count.
    pub fn equip(&mut self, name: &str) -> bool {
        match self.inventory.0.get_mut(name) {
            Some(item) => {
                item.equipped = true;
                true
            }
            None => false,
        }
    }
    /// Unequip an inventory item by name, revoking its effects.
    pub fn unequip(&mut self, name: &str) -> bool {
        match self.inventory.0.get_mut(name) {
            Some(item) if item.equipped => {
                item.equipped = false;
                true
            }
            _ => false,
        }
    }
    /// Remove the first grant matching `name` (case-insensitive): feature,
    /// feat, trait, or condition. Equipped items are unequipped rather than
    /// deleted. Returns whether anything was removed.
    pub fn remove_grant(&mut self, name: &str) -> bool {
        if let Some(i) = self
            .features
            .inner
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
        {
            self.features.inner.remove(i);
            self.prune_grant_meters();
            return true;
        }
        if let Some(i) = self
            .feats
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
        {
            self.feats.remove(i);
            self.prune_grant_meters();
            return true;
        }
        if let Some(i) = self
            .traits
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
        {
            self.traits.remove(i);
            self.prune_grant_meters();
            return true;
        }
        if let Some(i) = self
            .conditions
            .conditions
            .iter()
            .position(|c| c.kind.to_string().eq_ignore_ascii_case(name))
        {
            self.conditions.conditions.remove(i);
            return true;
        }
        // Items: match the inventory key case-insensitively, then unequip.
        if let Some(key) = self
            .inventory
            .0
            .keys()
            .find(|k| k.eq_ignore_ascii_case(name))
            .cloned()
        {
            return self.unequip(&key);
        }
        false
    }
    /// Whether any grant (feature, feat, trait, condition, equipped item)
    /// matches `name` (case-insensitive).
    #[must_use]
    pub fn has_grant(&self, name: &str) -> bool {
        self.features
            .inner
            .iter()
            .any(|f| f.name.eq_ignore_ascii_case(name))
            || self.feats.iter().any(|f| f.name.eq_ignore_ascii_case(name))
            || self
                .traits
                .iter()
                .any(|t| t.name.eq_ignore_ascii_case(name))
            || self
                .conditions
                .conditions
                .iter()
                .any(|c| c.kind.to_string().eq_ignore_ascii_case(name))
            || self
                .inventory
                .0
                .values()
                .any(|i| i.equipped && i.name.eq_ignore_ascii_case(name))
    }

    /// Advance condition durations by one turn, removing expired ones.
    pub fn tick_conditions(&mut self) {
        for c in &mut self.conditions.conditions {
            c.tick();
        }
        self.conditions.conditions.retain(|c| c.duration != 0);
    }

    // ---- d20 rolls resolved against the sheet ----
}
