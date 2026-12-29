//! Value-level sheet/companion/casting helpers.

use super::*;

impl RulesTools {
    pub(super) fn find_spell(&self, want: &str) -> Result<&DatabaseSpell, String> {
        let lower = want.to_lowercase();
        if let Some(s) = self.corpus.spells.iter().find(|s| s.index == lower) {
            return Ok(s);
        }
        if let Some(s) = self.corpus.spells.iter().find(|s| name_eq(&s.name, want)) {
            return Ok(s);
        }
        let subs: Vec<&DatabaseSpell> = self
            .corpus
            .spells
            .iter()
            .filter(|s| s.index.contains(&lower) || s.name.to_lowercase().contains(&lower))
            .collect();
        if subs.len() == 1 {
            return Ok(subs[0]);
        }
        let mut near: Vec<(usize, &str)> = self
            .corpus
            .spells
            .iter()
            .map(|s| (edit_distance(&lower, &s.index), s.index.as_str()))
            .collect();
        near.sort();
        near.truncate(5);
        let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
        Err(format!(
            "no spell {want:?}; close candidates: {}",
            list.join(", ")
        ))
    }

    /// Companion definition by index or display name, same resolution
    /// ladder as `find_spell` (exact index, exact name, one substring,
    /// then edit-distance candidates).
    pub(super) fn find_companion(&self, want: &str) -> Result<&DatabaseCompanion, String> {
        let lower = want.to_lowercase();
        if let Some(d) = self.corpus.companions.iter().find(|d| d.index == lower) {
            return Ok(d);
        }
        if let Some(d) = self
            .corpus
            .companions
            .iter()
            .find(|d| name_eq(&d.name, want))
        {
            return Ok(d);
        }
        let subs: Vec<&DatabaseCompanion> = self
            .corpus
            .companions
            .iter()
            .filter(|d| d.index.contains(&lower) || d.name.to_lowercase().contains(&lower))
            .collect();
        if subs.len() == 1 {
            return Ok(subs[0]);
        }
        let mut near: Vec<(usize, &str)> = self
            .corpus
            .companions
            .iter()
            .map(|d| (edit_distance(&lower, &d.index), d.index.as_str()))
            .collect();
        near.sort();
        near.truncate(5);
        let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
        Err(format!(
            "no companion {want:?}; close candidates: {}",
            list.join(", ")
        ))
    }

    /// Slots left at one level: the `spell_slot_N` plus `pact_slot_N`
    /// meters (the engine's `spend_spell_slot` prefers pact, mirrors that
    /// availability here).
    pub(super) fn slot_remaining(c: &Character, level: i64) -> u32 {
        [format!("spell_slot_{level}"), format!("pact_slot_{level}")]
            .iter()
            .filter_map(|n| c.meters.meters.get(n))
            .map(|m| m.slot_number.saturating_sub(m.spent))
            .sum()
    }

    pub(super) fn slot_total(c: &Character, level: i64) -> u32 {
        [format!("spell_slot_{level}"), format!("pact_slot_{level}")]
            .iter()
            .filter_map(|n| c.meters.meters.get(n))
            .map(|m| m.slot_number)
            .sum()
    }

    /// The attached sheet, re-read per call so GUI autosaves are live.
    pub(super) fn sheet(&self) -> Result<Character, String> {
        let path = self
            .sheet_path
            .as_ref()
            .ok_or("no character sheet attached — start the server with `mcp --sheet <path>`")?;
        crate::read_sheet(path).map_err(|e| e.to_string())
    }

    pub(super) fn slot_status_value(&self) -> Result<Value, String> {
        let c = self.sheet()?;
        let mut names: Vec<&String> = c
            .meters
            .meters
            .keys()
            .filter(|n| n.starts_with("spell_slot_") || n.starts_with("pact_slot_"))
            .collect();
        names.sort();
        let slots: Vec<Value> = names
            .iter()
            .map(|n| {
                let m = &c.meters.meters[*n];
                json!({
                    "meter": n,
                    "total": m.slot_number,
                    "spent": m.spent,
                    "remaining": m.slot_number.saturating_sub(m.spent),
                    "restore": if m.restore.short_rest { "short or long rest" } else { "long rest" },
                })
            })
            .collect();
        Ok(json!({
            "name": c.name,
            "caster_level": c.caster_level(),
            "slots": slots,
            "concentrating": c.concentrating.as_ref().map(|k| json!({
                "spell": k.spell_name, "save_dc": k.save_dc,
            })),
        }))
    }

    pub(super) fn companion_status_value(&self) -> Result<Value, String> {
        let c = self.sheet()?;
        let out: Vec<Value> = c
            .companions
            .companions
            .iter()
            .map(|companion| {
                let def = self.corpus.companion(&companion.index).ok_or(format!(
                    "no companion definition row for {:?}",
                    companion.index
                ))?;
                let stats = blackletter_types::sheet::companion::CompanionStats::compute(
                    &self.corpus,
                    def,
                    companion,
                    &c,
                );
                let actions: Vec<Value> = blackletter_types::sheet::companion::actions_available(
                    &self.corpus,
                    def,
                    companion,
                    &c,
                )
                .iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "kind": format!("{:?}", a.kind),
                        "meter": a.meter,
                        "damage": a.damage.iter().map(|d| json!({
                            "dice": d.dice,
                            "type": d.damage_type,
                            "healing": d.healing,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
                let meters: Vec<Value> = companion
                    .meters
                    .meters
                    .values()
                    .map(|m| {
                        json!({
                            "meter": m.name,
                            "total": m.slot_number,
                            "spent": m.spent,
                            "remaining": m.slot_number.saturating_sub(m.spent),
                        })
                    })
                    .collect();
                Ok(json!({
                    "index": companion.index,
                    "name": companion.name,
                    "granted_by": match &companion.spell {
                        Some(s) => format!("spell {s}"),
                        None => format!("{} class feature", def.class.name),
                    },
                    "summoned": companion.summoned,
                    "count": companion.count,
                    "max_count": def.max_count,
                    "command": format!("{:?}", def.command),
                    "summon_rule": def.summon.as_ref().map(|s| json!({
                        "action": format!("{:?}", s.action),
                        "range_ft": s.range_ft,
                        "meter": s.meter,
                        "slot_override": s.slot_override,
                        "recreate_on_long_rest": s.recreate_on_long_rest,
                    })),
                    "ac": stats.ac,
                    "hp_current": stats.hp_current,
                    "hp_max": stats.hp_max,
                    "damage_taken": companion.damage_taken,
                    "speed": stats.speed,
                    "fly": stats.fly,
                    "swim": stats.swim,
                    "climb": stats.climb,
                    "size": stats.size,
                    "creature_type": stats.creature_type,
                    "spirit_type": companion.spirit_type,
                    "primal_bond": stats.primal_bond,
                    "proficiency_bonus": stats.pb,
                    "saves": stats.saves.iter()
                        .map(|(s, v)| format!("{s:?} {v:+}")).collect::<Vec<_>>(),
                    "skills": stats.skills.iter()
                        .map(|(s, v)| format!("{s:?} {v:+}")).collect::<Vec<_>>(),
                    "passive_perception": stats.passive_perception,
                    "darkvision_ft": stats.darkvision_ft,
                    "damage_immunities": stats.damage_immunities.iter()
                        .map(|d| format!("{d:?}")).collect::<Vec<_>>(),
                    "condition_immunities": stats.condition_immunities.iter()
                        .map(|d| format!("{d:?}")).collect::<Vec<_>>(),
                    "meters": meters,
                    "actions": actions,
                    "traits": def.traits.iter()
                        .map(|t| json!({"name": t.name, "desc": t.desc})).collect::<Vec<_>>(),
                }))
            })
            .collect::<Result<_, String>>()?;
        Ok(json!({
            "name": c.name,
            "concentrating_on": c.concentrating.as_ref().map(|k| k.spell_name.clone()),
            "companions": out,
        }))
    }

    pub(super) fn can_cast_value(&self, want: &str) -> Result<Value, String> {
        let c = self.sheet()?;
        let sp = c
            .spells
            .spells
            .values()
            .find(|s| s.name == want || name_eq(&s.name, want));
        let Some(sp) = sp else {
            let hint = match self.find_spell(want) {
                Ok(cs) => format!(" (the corpus has {}, but it is not on this sheet)", cs.name),
                Err(_) => String::new(),
            };
            return Ok(json!({
                "can": false, "spell": want,
                "reasons": [format!("{want:?} is not on the sheet's spellbook{hint}")],
            }));
        };
        let mut reasons: Vec<String> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        if !c.can_take_actions() {
            reasons.push("a condition blocks your actions — you can't cast".to_string());
        }
        if !sp.prepared
            && matches!(
                c.casting_mechanic(),
                Some(CastingMechanic::Prepared | CastingMechanic::PreparedWithSpellbook)
            )
        {
            reasons.push(format!("{} is not prepared", sp.name));
        }
        let castable: Vec<i64> = if sp.level == 0 {
            vec![0]
        } else {
            (sp.level..=9)
                .filter(|l| Self::slot_remaining(&c, *l) > 0)
                .collect()
        };
        if sp.level > 0 && castable.is_empty() {
            reasons.push(format!("no slots left at level {} or above", sp.level));
        }
        if let Some(cur) = &c.concentrating
            && sp.concentration
        {
            notes.push(format!(
                "casting {} ends concentration on {}",
                sp.name, cur.spell_name
            ));
        }
        if sp.material.is_some() && !c.can_afford_material(sp) {
            reasons.push(format!(
                "cannot afford the material component (purse: {})",
                c.purse.display()
            ));
        }
        // The sheet copy predates later rulings; surface the corpus row's
        // house rules so the caller knows the sheet may be stale.
        if let Ok(cs) = self.find_spell(&sp.name) {
            notes.extend(self.house_rule_notes(&cs.index));
        }
        let slots: Vec<Value> = (1..=9)
            .filter(|l| Self::slot_total(&c, *l) > 0)
            .map(|l| json!({"level": l, "remaining": Self::slot_remaining(&c, l)}))
            .collect();
        Ok(json!({
            "can": reasons.is_empty(),
            "spell": sp.name,
            "level": sp.level,
            "casting_time": sp.cast_time,
            "concentration": sp.concentration,
            "components": sp.components.iter().map(|comp| comp.to_string()).collect::<Vec<_>>(),
            "reasons": reasons,
            "notes": notes,
            "castable_levels": castable,
            "slots": slots,
            "save_dc": c.spell_save_dc(sp),
            "attack_bonus": c.spell_attack_bonus(sp),
        }))
    }

    pub(super) fn concentration_check_value(
        &self,
        current: &str,
        new: &str,
    ) -> Result<Value, String> {
        let cur = self.find_spell(current)?;
        let nw = self.find_spell(new)?;
        let mut notes = self.house_rule_notes(&cur.index);
        notes.extend(self.house_rule_notes(&nw.index));
        Ok(json!({
            "current": {"name": cur.name, "concentration": cur.concentration},
            "new": {"name": nw.name, "concentration": nw.concentration, "casting_time": nw.casting_time},
            "house_rules": notes,
            "breaks": nw.concentration,
            "why": if nw.concentration {
                format!("{} requires concentration — casting it ends concentration on {}", nw.name, cur.name)
            } else {
                format!("{} does not require concentration — concentration on {} continues", nw.name, cur.name)
            },
        }))
    }

    pub(super) fn cast_sequence_value(
        &self,
        casts: &[String],
        commands: &[String],
        summons: &[String],
    ) -> Result<Value, String> {
        if casts.is_empty() && commands.is_empty() && summons.is_empty() {
            return Err("name at least one cast, command, or summon for the turn".to_string());
        }
        let spells: Vec<&DatabaseSpell> = casts
            .iter()
            .map(|c| self.find_spell(c))
            .collect::<Result<_, _>>()?;
        let bucket: Vec<CastingBucket> = spells
            .iter()
            .map(|s| casting_bucket(&s.casting_time))
            .collect();
        use CastingBucket::*;
        let mut problems: Vec<String> = Vec::new();
        let mut notes: Vec<String> = Vec::new();

        let idx = |b: CastingBucket| -> Vec<usize> {
            bucket
                .iter()
                .enumerate()
                .filter(|(_, x)| **x == b)
                .map(|(i, _)| i)
                .collect()
        };
        let actions = idx(Action);
        let bonus = idx(BonusAction);
        let reactions = idx(Reaction);

        // Minion actions ride the same economy: a command or a summon is
        // an action like any other, and WHICH one is the definition row's
        // rule (`command` / `summon.action`), never a guess.
        let commanded: Vec<&DatabaseCompanion> = commands
            .iter()
            .map(|c| self.find_companion(c))
            .collect::<Result<_, _>>()?;
        let summoned: Vec<&DatabaseCompanion> = summons
            .iter()
            .map(|s| self.find_companion(s))
            .collect::<Result<_, _>>()?;
        let mut bonus_demands: Vec<String> = bonus
            .iter()
            .map(|&i| format!("{} (spell)", spells[i].name))
            .collect();
        let mut action_demands: Vec<String> =
            actions.iter().map(|&i| spells[i].name.clone()).collect();
        for d in &commanded {
            match &d.command {
                CommandRule::BonusActionCommand { range_ft } => bonus_demands.push(format!(
                    "command {} (one bonus action covers any or all of them within {range_ft} ft.)",
                    d.name
                )),
                CommandRule::LeashAfterOwner => {
                    bonus_demands.push(format!("direct {} beyond Dodge", d.name));
                }
                CommandRule::OwnInitiative => notes.push(format!(
                    "{} acts on its own initiative — commanding it costs the owner nothing",
                    d.name
                )),
            }
        }
        for d in &summoned {
            let Some(rule) = &d.summon else {
                notes.push(format!(
                    "{} has no summon action; it is simply in service",
                    d.name
                ));
                continue;
            };
            match rule.action {
                ActionKind::Action => action_demands.push(format!("summon {}", d.name)),
                ActionKind::Bonus => bonus_demands.push(format!("summon {}", d.name)),
                ActionKind::Reaction => {
                    notes.push(format!("summoning {} needs its trigger (reaction)", d.name))
                }
                ActionKind::Special => {
                    notes.push(format!("summoning {} has a special action cost", d.name))
                }
            }
            if let Some(m) = &rule.meter {
                notes.push(format!(
                    "the free summon of {} is gated by the {m} charge",
                    d.name
                ));
            }
        }
        if action_demands.len() >= 2 {
            problems.push(format!(
                "{} action-cost demands this turn — one action per turn (barring Action Surge): {}",
                action_demands.len(),
                action_demands.join("; ")
            ));
        }
        if bonus_demands.len() >= 2 {
            problems.push(format!(
                "{} bonus-action demands this turn — one bonus action per turn: {}",
                bonus_demands.len(),
                bonus_demands.join("; ")
            ));
        }
        if bonus.len() == 1 {
            for (i, s) in spells.iter().enumerate() {
                if i == bonus[0] {
                    continue;
                }
                if !(s.level == 0 && bucket[i] == Action) {
                    problems.push(format!(
                        "bonus-action spell rule: after {} (bonus action), the only other \
                         spell this turn may be a cantrip with a 1-action casting time — {} breaks it",
                        spells[bonus[0]].name, s.name
                    ));
                }
            }
        }
        // Worth saying out loud, because the shape is easy to get wrong:
        // the bonus-action SPELL rule restricts spells after a bonus-action
        // SPELL. A command is not a casting, so commanding a minion next to
        // a leveled spell is legal — the cost is the bonus action, not a
        // spell restriction.
        if !commanded.is_empty() && spells.iter().any(|s| s.level > 0) {
            notes.push(
                "a minion command is not a casting, so it never trips the bonus-action spell rule"
                    .to_string(),
            );
        }
        if reactions.len() >= 2 {
            problems.push(
                "two reaction casts — one reaction until the start of your next turn".to_string(),
            );
        } else if reactions.len() == 1 {
            notes.push(format!(
                "{} needs its trigger and spends your reaction",
                spells[reactions[0]].name
            ));
        }
        if casts.len() > 1 {
            for (i, s) in spells.iter().enumerate() {
                if bucket[i] == Longer {
                    problems.push(format!(
                        "{} has a casting time longer than an action — it cannot share a turn \
                         with another cast (and casting it demands concentration until it's done)",
                        s.name
                    ));
                }
            }
        }
        for s in &spells {
            notes.extend(self.house_rule_notes(&s.index));
        }
        let mut active: Option<&str> = None;
        for s in &spells {
            if s.concentration {
                if let Some(prev) = active {
                    notes.push(format!("casting {} ends concentration on {}", s.name, prev));
                }
                active = Some(s.name.as_str());
            }
        }
        Ok(json!({
            "legal": problems.is_empty(),
            "casts": spells.iter().map(|s| json!({"name": s.name, "casting_time": s.casting_time, "level": s.level})).collect::<Vec<_>>(),
            "commands": commanded.iter().map(|d| json!({"name": d.name, "command_rule": format!("{:?}", d.command)})).collect::<Vec<_>>(),
            "summons": summoned.iter().map(|d| json!({"name": d.name, "summon_action": d.summon.as_ref().map(|s| format!("{:?}", s.action))})).collect::<Vec<_>>(),
            "problems": problems,
            "notes": notes,
            "concentration_after": active,
        }))
    }

    pub(super) fn slot_table_value(&self, class: &str, level: i64) -> Result<Value, String> {
        if self.corpus.class(class).is_none() {
            return Err(format!("corpus has no class {class:?}"));
        }
        let level = level.clamp(1, 20);
        let ct = ClassType::from(class.to_lowercase());
        use CasterProgression::*;
        let slots_at = |caster_level: i64| -> Value {
            json!(
                full_caster_slots(caster_level)
                    .iter()
                    .map(|(l, n)| json!({"slot_level": l, "count": n}))
                    .collect::<Vec<_>>()
            )
        };
        Ok(match ct.caster_progression() {
            None => json!({"class": class, "level": level, "progression": "none",
                "note": "this class has no spellcasting"}),
            Full => json!({"class": class, "level": level, "progression": "full",
                "caster_level": level, "slots": slots_at(level)}),
            Half => json!({"class": class, "level": level, "progression": "half",
                "caster_level": (level + 1) / 2, "slots": slots_at((level + 1) / 2)}),
            Third => json!({"class": class, "level": level, "progression": "third",
                "caster_level": (level + 2) / 3, "slots": slots_at((level + 2) / 3)}),
            Pact => match pact_magic(level) {
                Some((count, slot_level)) => json!({"class": class, "level": level,
                    "progression": "pact",
                    "pact_magic": {"slots": count, "slot_level": slot_level,
                        "restore": "short rest"},
                    "note": "warlock slots are all one level; Mystic Arcanum (11+) is cast \
                             without a slot"}),
                Option::None => json!({"class": class, "level": level, "progression": "pact",
                    "note": "no pact magic at this level"}),
            },
        })
    }
}
