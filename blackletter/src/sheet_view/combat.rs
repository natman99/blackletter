//! The combat slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn on_quick_damage(
        &mut self,
        _: &QuickDamage,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field = Some((FieldTarget::Amount(true), Field::new("")));
        self.report(
            format!(
                "damage amount (type: {:?}) — enter applies",
                self.damage_type,
            ),
            cx,
        );
        cx.notify();
    }

    /// Heal is the mirror of QuickDamage (`f`, plan ask 2026-11-24): the
    /// Combat section's space-on-HP heal existed but was undiscoverable.
    pub(super) fn on_quick_heal(&mut self, _: &QuickHeal, _: &mut Window, cx: &mut Context<Self>) {
        self.field = Some((FieldTarget::Amount(false), Field::new("")));
        self.report("heal amount — enter applies", cx);
        cx.notify();
    }

    /// Restore the spell slot spent by the most recent cast (plan ask
    /// 2026-11-24: accidents happen, ctrl-z is too blunt an undo).
    pub(super) fn on_restore_slot(
        &mut self,
        _: &RestoreSlot,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section == Section::Companions {
            self.companion_restore_meter(cx);
            cx.notify();
            return;
        }
        // Combat, hit-die row (index 8): z refunds the last die spent
        // — the die goes back and the heal it granted comes off. The
        // tooltip has always promised this; it never worked (user bug
        // 2026-12-13).
        if self.section == Section::Combat && self.sel == 8 {
            self.restore_hit_die(cx);
            cx.notify();
            return;
        }
        // Spells section: z restores one slot from the level section
        // the cursor sits in, not whatever was cast last (user bug
        // 2026-12-13). The cursor's spell row names a level; the
        // slot meter for that level takes the refund.
        if self.section == Section::Spells
            && let Some((_, level)) = self.spell_rows().get(self.sel).cloned()
            && level > 0
        {
            self.restore_slot_of_level(level, cx);
            cx.notify();
            return;
        }
        let from_cast = self.last_cast_slot.is_some();
        let Some(name) = self
            .last_cast_slot
            .clone()
            .or_else(|| self.last_spent_charge.clone())
        else {
            self.report(
                "nothing to restore — z undoes the last cast or charge spent",
                cx,
            );
            cx.notify();
            return;
        };
        let res = self.doc.try_edit(|c| {
            let m = c
                .meters
                .meters
                .get_mut(&name)
                .ok_or_else(|| anyhow::anyhow!("slot meter vanished"))?;
            if m.spent == 0 {
                anyhow::bail!("{name} has no spent slot to restore");
            }
            m.restore();
            Ok(())
        });
        match &res {
            Ok(()) => {
                if from_cast {
                    self.last_cast_slot = None;
                } else {
                    self.last_spent_charge = None;
                }
                let m = &self.doc.character.meters.meters[&name];
                self.report(
                    format!(
                        "{name} restored ({}/{} left)",
                        m.slot_number - m.spent,
                        m.slot_number
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
        cx.notify();
    }

    /// z on the Combat hit-die row: refund the last die spent and
    /// take back the HP it healed (clamped at 1 HP — a refund never
    /// kills).
    pub(super) fn restore_hit_die(&mut self, cx: &mut Context<Self>) {
        let Some((idx, healed)) = self.last_hit_die else {
            self.report("no hit die spent to undo", cx);
            return;
        };
        let res: Result<(), anyhow::Error> = self.doc.try_edit(|c| {
            let cl = c
                .classes
                .classes
                .get_mut(idx)
                .ok_or_else(|| anyhow::anyhow!("class vanished"))?;
            if cl.healing_die_remaining >= cl.max_healing_die {
                anyhow::bail!("all hit dice already back");
            }
            cl.healing_die_remaining += 1;
            c.health.current = (c.health.current - healed).max(1);
            Ok(())
        });
        match res {
            Ok(()) => {
                self.last_hit_die = None;
                let c = &self.doc.character;
                self.report(
                    format!(
                        "hit die refunded ({}/{} left), heal undone — {} HP",
                        c.classes.classes[idx].healing_die_remaining,
                        c.classes.classes[idx].max_healing_die,
                        c.health.current
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    /// z in the Spells section: restore one spent slot of the level
    /// the cursor's row belongs to (spell_slot_L first, then
    /// pact_slot_L — the same preference a cast drains).
    pub(super) fn restore_slot_of_level(&mut self, level: i64, cx: &mut Context<Self>) {
        let name = ["spell_slot_", "pact_slot_"]
            .iter()
            .map(|p| format!("{p}{level}"))
            .find(|n| {
                self.doc
                    .character
                    .meters
                    .meters
                    .get(n)
                    .is_some_and(|m| m.spent > 0)
            });
        let Some(name) = name else {
            self.report(format!("no spent L{level} slot to restore"), cx);
            return;
        };
        let res: Result<(), anyhow::Error> = self.doc.try_edit(|c| {
            let m = c
                .meters
                .meters
                .get_mut(&name)
                .ok_or_else(|| anyhow::anyhow!("slot meter vanished"))?;
            m.restore();
            Ok(())
        });
        match res {
            Ok(()) => {
                let m = &self.doc.character.meters.meters[&name];
                self.report(
                    format!(
                        "{name} restored ({}/{} left)",
                        m.slot_number - m.spent,
                        m.slot_number
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    pub(super) fn on_cycle_damage_type(
        &mut self,
        _: &CycleDamageType,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section == Section::Spells {
            self.cast_spell(cx);
            return;
        }
        if self.section == Section::Companions {
            self.companion_cycle_choice(false, cx);
            return;
        }
        if self.section == Section::Conditions {
            self.doc.edit(|c| c.tick_conditions());
            self.report("durations ticked; expired conditions removed", cx);
            cx.notify();
            return;
        }
        let all = DamageType::ALL;
        let i = all.iter().position(|d| *d == self.damage_type).unwrap_or(0);
        self.damage_type = all[(i + 1) % all.len()];
        self.report(format!("damage type: {:?}", self.damage_type), cx);
        cx.notify();
    }

    pub(super) fn apply_damage(&mut self, amount: i64, cx: &mut Context<Self>) {
        let kind = self.damage_type;
        let outcome = self.doc.try_edit(|c| {
            if c.health.current == 0 {
                c.damage_while_down(amount, false);
                return Ok::<_, ()>(None);
            }
            let mut dealt = c.apply_resistance(kind, true, amount);
            if c.check_instant_death(dealt) {
                return Ok(Some((dealt, None)));
            }
            // apply damage to temp HP first
            if c.health.bonus > 0 {
                if c.health.bonus > dealt {
                    c.health.bonus = c.health.bonus - dealt;
                    dealt = 0;
                } else {
                    dealt = dealt - c.health.bonus;
                    c.health.bonus = 0;
                }
            }
            c.health.current = (c.health.current - dealt).max(0);
            let conc = c
                .concentration_save(&mut rand::rng(), dealt)
                .map(|s| (s.spell_name, s.broken));
            Ok(Some((dealt, conc)))
        });
        match outcome {
            Ok(Some((dealt, conc))) => {
                let mut line = if self.doc.character.is_dead() {
                    format!("{amount} {:?} -> {dealt} dealt — INSTANT DEATH", kind)
                } else {
                    format!(
                        "{amount} {:?} -> {dealt} dealt (HP {})",
                        kind, self.doc.character.health.current
                    )
                };
                if let Some((name, broken)) = conc {
                    line += &format!(
                        "; concentration on {name} {}",
                        if broken { "BROKEN" } else { "held" }
                    );
                }
                self.report(line, cx);
            }
            Ok(None) => self.report(format!("{amount} damage while down (HP 0)",), cx),
            Err(()) => unreachable!("try_edit closure never errors here"),
        }
        cx.notify();
    }

    pub(super) fn apply_heal(&mut self, amount: i64, cx: &mut Context<Self>) {
        self.doc.edit(|c| {
            c.health.current = (c.health.current + amount).min(c.max_health_total());
        });
        self.report(
            format!("healed {amount} (HP {})", self.doc.character.health.current),
            cx,
        );
        cx.notify();
    }

    pub(super) fn on_roll_death_save(
        &mut self,
        _: &RollDeathSave,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.do_death_save(cx);
    }

    pub(super) fn do_death_save(&mut self, cx: &mut Context<Self>) {
        // The engine resets the pips whenever HP > 0 (SRD: saves end when
        // you're no longer at 0 HP). Rolling from a standing sheet looked
        // like a counter that flip-flopped at 1 (live bug report
        // 2026-11-29) — refuse the roll instead of silently resetting.
        if self.doc.character.health.current > 0 {
            self.report(
                "not at 0 HP — death saves only apply while down \
                 (set saves manually on the Combat rows below)",
                cx,
            );
            return;
        }
        let outcome = self.doc.edit_return(|c| {
            let (roll, outcome) = c.roll_death_save(&mut rand::rng());
            (roll.natural, outcome)
        });
        let ds = &self.doc.character.death_saves;
        self.report(
            format!(
                "death save: nat {:?} -> {:?} ({}S/{}F{})",
                outcome.0,
                outcome.1,
                ds.successes,
                ds.failures,
                if ds.stable { ", stable" } else { "" }
            ),
            cx,
        );
        if self.doc.character.is_dead() {
            self.report("THE CHARACTER IS DEAD", cx);
        }
        cx.notify();
    }

    pub(super) fn do_short_rest(&mut self, cx: &mut Context<Self>) {
        self.doc.edit(|c| c.short_rest());
        self.report("short rest — hit dice and short-rest meters restored", cx);
        cx.notify();
    }

    pub(super) fn do_long_rest(&mut self, cx: &mut Context<Self>) {
        self.doc.edit(|c| c.long_rest());
        self.report("long rest — HP full, slots restored, exhaustion -1", cx);
        cx.notify();
    }

    pub(super) fn on_short_rest(&mut self, _: &ShortRest, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.sell_gem(cx);
            cx.notify();
            return;
        }
        self.do_short_rest(cx);
    }

    pub(super) fn on_long_rest(&mut self, _: &LongRest, _: &mut Window, cx: &mut Context<Self>) {
        self.do_long_rest(cx);
    }

    /// space: activate the selected row (skills/saves toggles, combat actions).
    pub(super) fn on_toggle_row(
        &mut self,
        _: &ToggleRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.section {
            Section::Skills => self.toggle_skill_or_save(cx),
            Section::Combat => self.combat_activate(cx),
            Section::Spells => self.toggle_spell_row(cx),
            Section::Conditions => self.toggle_condition_row(cx),
            Section::Inventory => self.toggle_item_row(cx),
            Section::Purse => self.purse_activate(cx),
            Section::Companions => self.toggle_companion_row(cx),
            Section::Features => self.grant_activate(window, cx),
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn toggle_skill_or_save(&mut self, cx: &mut Context<Self>) {
        if self.sel < 18 {
            let skill = Skill::ALL[self.sel];
            self.doc.edit(|c| {
                c.skills.proficiencies.toggle(skill);
            });
            let prof = self.doc.character.skills.proficiencies.contains(skill);
            self.report(
                format!(
                    "{} {}",
                    skill,
                    if prof { "proficient" } else { "not proficient" }
                ),
                cx,
            );
        } else if let Some((label, kind)) = PROF_LABELS.get(self.sel.saturating_sub(24)) {
            let on = self.doc.try_edit(move |c| {
                match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.toggle(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.toggle(*w),
                }
                Ok::<_, ()>(match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.contains(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.contains(*w),
                })
            });
            if let Ok(on) = on {
                self.report(
                    format!(
                        "{label} {}",
                        if on { "proficient" } else { "not proficient" }
                    ),
                    cx,
                );
            }
        } else if let Some(score) = SCORE_ROWS.get(self.sel - 18).copied() {
            let now = self.doc.try_edit(move |c| {
                let flag = match score {
                    Score::Str => &mut c.saving_throws.str,
                    Score::Dex => &mut c.saving_throws.dex,
                    Score::Con => &mut c.saving_throws.con,
                    Score::Int => &mut c.saving_throws.int,
                    Score::Wis => &mut c.saving_throws.wis,
                    Score::Cha => &mut c.saving_throws.cha,
                };
                *flag = !*flag;
                Ok::<_, ()>(*flag)
            });
            if let Ok(on) = now {
                self.report(
                    format!(
                        "{score} save {}",
                        if on { "proficient" } else { "not proficient" }
                    ),
                    cx,
                );
            }
        }
    }

    pub(super) fn combat_activate(&mut self, cx: &mut Context<Self>) {
        match self.sel {
            0 => {
                self.field = Some((FieldTarget::Amount(true), Field::new("")));
                self.report("damage amount — enter applies", cx);
            }
            1 => {
                self.field = Some((FieldTarget::Amount(false), Field::new("")));
                self.report("heal amount — enter applies", cx);
            }
            3 => {
                let on = self.doc.edit_return(|c| {
                    c.armor_class.flat = match c.armor_class.flat {
                        Some(_) => None,
                        None => Some(c.armor_class_total()),
                    };
                    c.armor_class.flat
                });
                self.report(
                    match on {
                        Some(v) => format!("AC pinned to {v}"),
                        None => "AC derived from gear and Dex again".to_string(),
                    },
                    cx,
                );
            }
            6 => self.do_short_rest(cx),
            7 => self.do_long_rest(cx),
            8 => self.do_spend_hit_die(cx),
            9 => self.do_death_save(cx),
            13 => {
                let on = self.doc.edit_return(|c| {
                    c.death_saves.stable = !c.death_saves.stable;
                    c.death_saves.stable
                });
                self.report(
                    format!(
                        "death saves: {} ({}S/{}F)",
                        if on { "stable" } else { "unstable" },
                        self.doc.character.death_saves.successes,
                        self.doc.character.death_saves.failures
                    ),
                    cx,
                );
            }
            _ => {}
        }
    }

    /// Spend one hit die from the first class that has dice left.
    pub(super) fn do_spend_hit_die(&mut self, cx: &mut Context<Self>) {
        let idx = self
            .doc
            .character
            .classes
            .classes
            .iter()
            .position(|k| k.healing_die_remaining > 0);
        let Some(idx) = idx else {
            self.report("no hit dice remaining", cx);
            return;
        };
        let healed = self.doc.edit_return(|c| c.spend_hit_die(idx, true));
        match healed {
            Some(amount) => {
                self.last_hit_die = Some((idx, amount));
                let c = &self.doc.character;
                self.report(
                    format!(
                        "hit die spent: +{amount} HP ({} / {}){}",
                        c.health.current,
                        c.max_health_total(),
                        if c.classes.classes[idx].healing_die_remaining == 0 {
                            " — last die"
                        } else {
                            ""
                        }
                    ),
                    cx,
                );
            }
            None => self.report("at max HP — no die spent", cx),
        }
    }

    /// +/- inside the Combat section, per selected row.
    /// +/- in the Inventory section: quantity up/down; a decrement that
    /// reaches 0 removes the item entirely.
    pub(super) fn item_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some((name, qty, _)) = self.item_rows().get(self.sel).cloned() else {
            return;
        };
        let new = qty + delta as i32;
        if new <= 0 && qty > 0 && delta < 0 {
            let name_for_edit = name.clone();
            self.doc.edit(move |c| {
                c.inventory.0.remove(&name_for_edit);
            });
            self.report(format!("{name} removed from inventory"), cx);
            self.sel = self
                .sel
                .min(self.doc.character.inventory.0.len().saturating_sub(1));
        } else if new > 0 {
            let name_for_edit = name.clone();
            self.doc.edit(move |c| {
                if let Some(it) = c.inventory.0.get_mut(&name_for_edit) {
                    it.quantity = new;
                }
            });
            self.report(format!("{name} x{new}"), cx);
        }
    }

    pub(super) fn combat_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        match self.sel {
            2 => {
                self.doc.edit(|c| {
                    c.health.bonus = (c.health.bonus + delta).max(0);
                });
                self.report(format!("temp HP {}", self.doc.character.health.bonus), cx);
            }
            4 => {
                self.doc.edit(|c| {
                    c.purse.gp = (c.purse.gp + delta).max(0);
                    c.purse.push_ledger(delta * 100, "Combat gold adjust");
                });
                self.report(format!("purse {}", self.doc.character.purse.display()), cx);
            }
            5 => {
                let lvl = (self.doc.character.exhaustion as i64 + delta).clamp(0, 6) as u8;
                self.doc.edit(|c| c.set_exhaustion(lvl));
                self.report(format!("exhaustion {lvl}"), cx);
            }
            10 => {
                self.doc.edit(|c| {
                    c.xp = (c.xp + delta * 100).max(0);
                });
                let c = &self.doc.character;
                let hint = if c.xp_ready_to_level() {
                    format!(
                        " — enough for level {} (level up when you want)",
                        c.classes.total_level() + 1
                    )
                } else {
                    c.xp_next_threshold()
                        .map_or(String::new(), |t| format!(" (next level at {t})"))
                };
                self.report(format!("xp {}{}", c.xp, hint), cx);
            }
            // Manual death saves (user ask 2026-11-29: external rolls).
            // Three successes stabilize; three failures kill — the
            // `stable` pip follows the successes automatically.
            11 => {
                let v = self.doc.edit_return(|c| {
                    c.death_saves.successes = (c.death_saves.successes + delta as i32).clamp(0, 3);
                    if c.death_saves.successes >= 3 {
                        c.death_saves.stable = true;
                    } else if delta < 0 {
                        c.death_saves.stable = false;
                    }
                    c.death_saves.successes
                });
                self.report(format!("death save successes {v}/3"), cx);
            }
            12 => {
                let v = self.doc.edit_return(|c| {
                    c.death_saves.failures = (c.death_saves.failures + delta as i32).clamp(0, 3);
                    c.death_saves.failures
                });
                let dead = self.doc.character.is_dead();
                self.report(
                    format!(
                        "death save failures {v}/3{}",
                        if dead { " — DEAD" } else { "" }
                    ),
                    cx,
                );
            }
            _ => self.report("+/- does nothing on this row", cx),
        }
        cx.notify();
    }
}
