//! The sync slice of `impl Character` (root: `sheet/mod.rs`).
//! Rust allows an inherent impl across sibling modules; `use
//! super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    /// Max hit points including exhaustion's level-4 halving.
    #[must_use]
    pub fn max_health_total(&self) -> i64 {
        let m = self.modifiers();
        if m.max_hp_halved {
            self.health.max / 2
        } else {
            self.health.max
        }
    }

    /// Refresh `skills.proficiency_bonus` from the SRD table for the
    /// character's total level. Call after any level change; a manually
    /// set value is treated as a house-rules override until the next sync.
    pub fn sync_proficiency_bonus(&mut self) {
        self.skills.proficiency_bonus = self.classes.proficiency_bonus();
        // PB-scaled grant meters ("uses = your proficiency bonus") follow.
        self.sync_grant_meters();
    }

    /// Reconcile max HP with absorbed `HealthBonusPerLevel` grants
    /// (Tough: +2 per character level). Retroactive on acquisition and
    /// reversed on revoke: the applied amount is tracked in
    /// `health.health_bonus_applied`, so the sync is idempotent. Call
    /// after any grant/revoke that can change the modifier sum, and
    /// after level changes.
    pub fn sync_health_bonuses(&mut self) {
        let hpl = self.modifiers().health_bonus_per_level;
        let total_level: i64 = self.classes.classes.iter().map(|cl| cl.get_level()).sum();
        let want = hpl * total_level;
        let delta = want - self.health.health_bonus_applied;
        self.health.max = (self.health.max + delta).max(1);
        self.health.current = (self.health.current + delta).max(0).min(self.health.max);
        self.health.health_bonus_applied = want;
    }

    /// Materialize `Effect::Meter` grants (features/feats/traits/items) into
    /// the live `meters` map — the wiring that makes a feat or subclass
    /// feature's resource pool spendable and rest-restorable. Spent state
    /// persists across syncs; slot counts follow the grant, and
    /// `pb_scaled` meters track proficiency bonus. Meters left behind by a
    /// removed grant linger (they may carry manual edits); delete them
    /// directly from `meters` if unwanted.
    pub fn sync_grant_meters(&mut self) {
        // Same-name grants are ONE pool, never stacked: the SRD
        // multiclass rule for Channel Divinity ("getting the feature
        // again doesn't give you an additional use of it. You gain
        // additional uses only when you reach a class level that
        // explicitly grants them") generalizes — a cleric 6/paladin 4
        // has 2 CD uses (the cleric tier), not 2+1 and not whichever
        // grant happened to sync last. The grant whose computed count
        // is highest owns the pool's metadata.
        let grants = self.modifiers().meters;
        let mut best: std::collections::BTreeMap<&str, (u32, &Meter)> =
            std::collections::BTreeMap::new();
        for grant in &grants {
            let mut count = grant.slot_number;
            if grant.pb_scaled {
                count = (self.skills.proficiency_bonus.max(0) as u32)
                    .saturating_mul(grant.pb_multiple.max(1));
            } else if let Some(cls) = grant.level_scaled.as_deref() {
                let levels: u32 = self
                    .classes
                    .classes
                    .iter()
                    .filter(|c| c.class.index() == cls || c.subclass == cls)
                    .map(|c| c.level.0.max(0) as u32)
                    .sum();
                if !grant.scale_table.is_empty() {
                    // Tiered pool (Rage, Channel Divinity): the count is
                    // the last breakpoint the class levels reach.
                    count = grant
                        .scale_table
                        .iter()
                        .filter(|t| (t.at_level.max(0) as u32) <= levels)
                        .map(|t| t.uses)
                        .next_back()
                        .unwrap_or(grant.slot_number);
                } else if levels > 0 {
                    count = levels;
                }
            } else if let Some(score) = grant.ability_scaled {
                // Charisma-modifier pools (Bardic Inspiration): the
                // modifier, minimum one use.
                count = self.ability_modifier_for(score).max(1) as u32;
            }
            if grant.pb_scaled || grant.level_scaled.is_some() || grant.ability_scaled.is_some() {
                count = (count as i64 + grant.scale_offset as i64).max(0) as u32;
            }
            match best.get(grant.name.as_str()) {
                Some((c, _)) if *c >= count => {}
                _ => {
                    best.insert(grant.name.as_str(), (count, grant));
                }
            }
        }
        for (name, (count, grant)) in best {
            let entry = self
                .meters
                .meters
                .entry(name.to_string())
                .or_insert_with(|| grant.clone());
            entry.restore = grant.restore;
            entry.pb_scaled = grant.pb_scaled;
            entry.level_scaled = grant.level_scaled.clone();
            entry.scale_table = grant.scale_table.clone();
            entry.ability_scaled = grant.ability_scaled;
            entry.slot_number = count;
            entry.spent = entry.spent.min(entry.slot_number);
        }
        // Tiered feature-name meters ("Combat Superiority (4 uses)" ->
        // "(5 uses)", "Channel Divinity (1/rest)" -> "(2/rest)") are
        // upgrades of ONE resource, not extra pools: keep only the
        // highest tier present and drop the superseded siblings. A plain
        // "X" meter that carries scaling metadata (scale_table etc.) is
        // the authoritative pool — it folds the SRD's static "(N/rest)"
        // name-parsed siblings into itself.
        let mut best: std::collections::BTreeMap<String, (u32, bool)> =
            std::collections::BTreeMap::new();
        for (name, m) in &self.meters.meters {
            match meter_tier(name) {
                Some((base, tier)) => {
                    let e = best.entry(base.to_string()).or_insert((0, false));
                    e.0 = e.0.max(tier);
                }
                None if self
                    .meters
                    .meters
                    .keys()
                    .any(|k| meter_tier(k).is_some_and(|(b, _)| b == name.as_str())) =>
                {
                    let scaled =
                        m.pb_scaled || m.level_scaled.is_some() || !m.scale_table.is_empty();
                    if scaled {
                        let e = best.entry(name.clone()).or_insert((0, false));
                        e.1 = true;
                    }
                }
                None => {}
            }
        }
        self.meters.meters.retain(|name, m| match meter_tier(name) {
            Some((base, tier)) => match best.get(base) {
                Some((b, plain_scaled)) => {
                    if *plain_scaled {
                        false
                    } else {
                        *b == tier
                    }
                }
                None => true,
            },
            None => {
                // Drop a plain-name duplicate when a tiered sibling won.
                !best.contains_key(name)
                    || (m.pb_scaled || m.level_scaled.is_some() || !m.scale_table.is_empty())
            }
        });
    }
    /// Drop grant-derived meters that no longer have a grant behind
    /// them — revoked or removed features used to leave their charge
    /// meters (Action Surge etc.) orphaned on the sheet. Spell-slot
    /// meters are owned by `sync_spell_slots` and never touched here.
    pub fn prune_grant_meters(&mut self) {
        let wanted: std::collections::BTreeSet<String> = self
            .modifiers()
            .meters
            .iter()
            .map(|m| m.name.clone())
            .collect();
        self.meters
            .meters
            .retain(|name, _| name.starts_with("spell_slot_") || wanted.contains(name));
    }
}
