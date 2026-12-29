//! The levelup slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn on_level_up(&mut self, _: &LevelUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.levelup.is_some() || self.picker.is_some() || self.form.is_some() {
            return;
        }
        // User ruling 2026-11-29: a level-up only happens through the
        // level-up screen, and only for the class selected on the Basic
        // tab — where that selection is visible. Everywhere else `+`
        // means the section-local increment (scores, quantities,
        // durations, row values), never a hidden level bump.
        match self.section {
            Section::Basic => {}
            Section::Abilities
            | Section::Combat
            | Section::Inventory
            | Section::Purse
            | Section::Companions
            | Section::Conditions => {
                self.on_adjust(1, cx);
                return;
            }
            _ => {
                self.report("+ does nothing on this tab ([ ] to switch)", cx);
                return;
            }
        }
        // No corpus means no level rows to drive the flow: fall back to
        // the quick +1 bump so the key never becomes a dead end.
        let Some(corpus) = self.corpus.clone() else {
            self.on_adjust(1, cx);
            return;
        };
        let Some((plan, _con)) = crate::levelup_view::LevelUpView::plan_for(
            &corpus,
            &self.doc.character,
            self.class_sel,
        ) else {
            self.report(
                "no level-up available (level 20, or class not in corpus)",
                cx,
            );
            return;
        };
        let cl = &self.doc.character.classes.classes[self.class_sel];
        let label = format!("{} {}", cl.class, cl.get_level());
        let sheet = cx.entity().downgrade();
        let view = cx.new(|cx| {
            crate::levelup_view::LevelUpView::new(
                plan,
                label,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_levelup_done(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.levelup = Some(view.clone());
        window.focus(&view.read(cx).focus_handle(cx), cx);
        self.report("level up: follow the steps (enter next, esc cancel)", cx);
        cx.notify();
    }

    /// The level-up overlay's answer. When the level grants an ASI the
    /// sheet is NOT touched yet: the feat picker (leading with the ASI
    /// row, which opens the ASI menu) must resolve the feat-or-ASI
    /// decision first — cancelling that chain cancels the whole
    /// level-up, so a character can never end up with an unspent ASI.
    /// Without an ASI the level applies in one undo snapshot.
    pub(super) fn on_levelup_done(
        &mut self,
        outcome: crate::levelup_view::LevelUpOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Focus back BEFORE releasing the overlay entity (gpui clears
        // window focus after the update frame when the focused entity
        // is dropped mid-frame).
        window.focus(&self.focus_handle, cx);
        self.levelup = None;
        let crate::levelup_view::LevelUpOutcome::Apply {
            hp_gain,
            subclass,
            asi_granted,
        } = outcome
        else {
            self.report("level-up cancelled", cx);
            cx.notify();
            return;
        };
        self.pending_levelup = Some(PendingLevelUp {
            class_pos: self.class_sel,
            hp_gain,
            subclass,
        });
        if asi_granted {
            self.open_levelup_feat_picker(window, cx);
            cx.notify();
            return;
        }
        self.finish_level_up(None, &[], cx);
    }

    /// The chained feat picker for a level-up that granted an ASI. It
    /// leads with the synthetic ASI row; cancelling it cancels the
    /// whole level-up (the sheet has not been touched yet).
    pub(super) fn open_levelup_feat_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.pending_levelup = None;
            self.report("SRD corpus not found — level-up aborted", cx);
            return;
        };
        let lib = self.library.read(cx).clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::new(
                crate::picker::PickKind::Feat,
                corpus,
                Some(&lib),
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_levelup_feat_pick(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        picker.update(cx, |p, _| p.add_asi_row());
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            "level up: pick a feat or the ASI row (esc cancels the level-up)",
            cx,
        );
        cx.notify();
    }

    pub(super) fn on_levelup_feat_pick(
        &mut self,
        outcome: PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            PickerOutcome::Chosen(index) if index == "asi" => {
                // The synthetic ASI row: swap the feat picker for the
                // ASI menu (budget of 2, PHB rules).
                self.open_levelup_asi_menu(2, window, cx);
            }
            PickerOutcome::Chosen(index) => self.finish_level_up(Some(&index), &[], cx),
            PickerOutcome::Cancelled => {
                self.pending_levelup = None;
                self.report("level-up cancelled (the ASI/feat decision is required)", cx);
            }
        }
        cx.notify();
    }

    /// ASI menu chained from a level-up's feat picker. Its answer
    /// completes (or cancels) the pending level-up.
    pub(super) fn open_levelup_asi_menu(
        &mut self,
        budget: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scores = self.doc.character.ability_scores.clone();
        // Racial/trait bumps live in the grant layer, not in
        // ability_scores; the menu needs them for both its display and
        // its 20 cap (see AsiView::new).
        let mods = self.doc.character.modifiers();
        let bonus = std::array::from_fn(|i| mods.score_bonus(Score::ALL[i]));
        let sheet = cx.entity().downgrade();
        let view = cx.new(|cx| {
            crate::asi_view::AsiView::new(
                &scores,
                bonus,
                budget,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_levelup_asi_done(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.asi = Some(view.clone());
        let fh = view.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        self.report(
            "ASI: j/k score, h/l bump, enter applies, esc cancels the level-up",
            cx,
        );
        cx.notify();
    }

    pub(super) fn on_levelup_asi_done(
        &mut self,
        outcome: AsiOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.asi = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            AsiOutcome::Apply(deltas) => self.finish_level_up(None, &deltas, cx),
            AsiOutcome::Cancelled => {
                self.pending_levelup = None;
                self.report("level-up cancelled (ASI not spent)", cx);
            }
        }
        cx.notify();
    }

    /// Commit the pending level-up in ONE undo snapshot: level, HP,
    /// subclass, class grants, PB/slot resync, plus the feat OR the ASI
    /// distribution. Any failure (bad class slot, duplicate feat)
    /// aborts the whole thing — the sheet stays untouched.
    pub(super) fn finish_level_up(
        &mut self,
        feat_index: Option<&str>,
        asi: &[(Score, i64)],
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_levelup.take() else {
            return;
        };
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — level-up aborted", cx);
            return;
        };
        let class_pos = pending.class_pos;
        let sub = pending.subclass.clone();
        let feat_index = feat_index.map(ToString::to_string);
        let asi = asi.to_vec();
        let mut missing_spells: Vec<String> = Vec::new();
        let res = self.doc.try_edit(|c| {
            let plan = crate::levelup_view::LevelUpView::plan_for(&corpus, c, class_pos)
                .ok_or(())?
                .0;
            if !c.apply_level_up(
                class_pos,
                &plan,
                pending.hp_gain,
                &asi,
                sub.as_ref().map(|(i, n)| (i.as_str(), n.as_str())),
            ) {
                return Err(());
            }
            if let Some((i, _)) = &sub {
                c.grant_subclass_features(class_pos, &corpus, &plan.class_index, i, plan.new_level);
                if let Err(m) = c.grant_subclass_spells(&corpus, i, plan.new_level) {
                    missing_spells = m;
                }
            } else {
                let sub_idx = c
                    .classes
                    .classes
                    .get(class_pos)
                    .map(|cls| cls.subclass.clone())
                    .unwrap_or_default();
                if !sub_idx.is_empty() {
                    // Subclass features land at EVERY level once chosen
                    // (champion's Improved Critical at 15 lives on a
                    // subclass Levels row, not the pick level).
                    c.grant_subclass_features(
                        class_pos,
                        &corpus,
                        &plan.class_index,
                        &sub_idx,
                        plan.new_level,
                    );
                    if let Err(m) = c.grant_subclass_spells(&corpus, &sub_idx, plan.new_level) {
                        missing_spells = m;
                    }
                }
            }
            if let Some(idx) = &feat_index {
                let db = corpus.feats.iter().find(|f| f.index == *idx).ok_or(())?;
                let feat = blackletter_types::sheet::feat::Feat::try_from_database(db.clone());
                if c.has_grant(&feat.name) {
                    return Err(());
                }
                c.add_feat(feat.clone());
                // Provenance: the ledger records the feat swap too, so
                // a level-down revokes it alongside the level.
                c.tag_level_feat(class_pos, plan.new_level, &feat.name);
            }
            // Racial trait spell prereqs are CHARACTER levels (infernal
            // legacy at 3/5, drow magic at 3/5): the batch executor
            // re-runs this pass per level; the interactive path must
            // too, or tieflings never learn hellish rebuke.
            blackletter_types::build::refresh_racial_trait_grants(&corpus, c);
            // Companions ride the same per-level refresh as trait grants
            // (the batch executor hard-errors on an unresolvable
            // definition row; the pack check validates the GUI's layers).
            let _ = blackletter_types::build::refresh_companions(&corpus, c);
            // Feature-granted spell entries (Pact of the Chain's find
            // familiar) ride the same per-level refresh.
            blackletter_types::build::refresh_feature_spell_grants(&corpus, c);
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            c.sync_health_bonuses();
            Ok(())
        });
        match &res {
            Ok(()) => {
                let c = &self.doc.character;
                let cl = &c.classes.classes[class_pos];
                self.report(
                    format!(
                        "{} is level {} (+{} HP, PB {})",
                        cl.class,
                        cl.get_level(),
                        pending.hp_gain,
                        c.skills.proficiency_bonus
                    ),
                    cx,
                );
            }
            Err(_) => self.report(
                "level-up not applied (feat already granted or plan failed)",
                cx,
            ),
        }
        if !missing_spells.is_empty() {
            self.report(
                format!(
                    "expanded spells missing from the corpus: {}",
                    missing_spells.join(", ")
                ),
                cx,
            );
        }
        cx.notify();
    }

    /// Multiclass: add a second class at level 1 (plan Task 5.2). The
    /// class picker's answer is gated by the SRD multiclass prerequisite
    /// table at pick time; PHB grants only the reduced proficiency set
    /// and the class's level-1 features (no skills, no equipment).
    pub(super) fn on_add_class(
        &mut self,
        _: &AddClass,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.levelup.is_some() || self.picker.is_some() || self.form.is_some() {
            return;
        }
        if self.section == Section::Companions {
            self.companion_count(1, cx);
            cx.notify();
            return;
        }
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — pickers disabled", cx);
            return;
        };
        let lib = self.library.read(cx).clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::new(
                crate::picker::PickKind::Class,
                corpus,
                Some(&lib),
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_add_class_pick(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            "add class: type to filter, enter picks (prerequisites checked)",
            cx,
        );
        cx.notify();
    }

    pub(super) fn on_add_class_pick(
        &mut self,
        outcome: crate::picker::PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Focus back BEFORE releasing the picker entity (gpui drop rule).
        window.focus(&self.focus_handle, cx);
        self.picker = None;
        let crate::picker::PickerOutcome::Chosen(index) = outcome else {
            self.report("add class cancelled", cx);
            cx.notify();
            return;
        };
        self.add_multiclass(&index, cx);
        cx.notify();
    }

    pub(super) fn add_multiclass(&mut self, class_index: &str, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let Some(db) = corpus.class(class_index) else {
            self.report("corpus class vanished", cx);
            return;
        };
        if !blackletter_types::sheet::levelup::meets_multiclass_prerequisites(
            &self.doc.character.effective_scores(),
            class_index,
            db.multi_classing.as_ref(),
        ) {
            let need: Vec<String> = db
                .multi_classing
                .as_ref()
                .map(|mc| {
                    mc.prerequisites
                        .iter()
                        .map(|p| format!("{} {}", p.ability_score.index, p.minimum_score))
                        .collect()
                })
                .unwrap_or_default();
            self.report(
                format!(
                    "{class_index} needs {} — multiclass prerequisite not met",
                    if need.is_empty() {
                        "the class rule".to_string()
                    } else {
                        need.join(" and ")
                    }
                ),
                cx,
            );
            return;
        }
        let res = self.doc.try_edit(|c| {
            let fresh = blackletter_types::sheet::class::Class::try_from_database(db);
            if c.classes.classes.iter().any(|cl| cl.class == fresh.class) {
                anyhow::bail!("{class_index} is already in the class stack");
            }
            // Level-1 HP rule for the new class: full die + CON mod.
            let hp = i64::from(fresh.hit_dice.max()) + c.effective_scores().con.modifier();
            c.classes.classes.push(fresh);
            c.health.max += hp;
            c.health.current += hp;
            // REDUCED multiclass proficiencies only (Wiki/03:87); PHB
            // grants no skill proficiencies or equipment to a new class.
            if let Some(mc) = &db.multi_classing {
                c.gain_multiclass_proficiencies(mc);
            }
            for f in corpus.level_features(class_index, 1) {
                if !c.has_grant(&f.name) {
                    let effects = blackletter_types::sheet::feature::charge_meter(
                        &f.name,
                        &f.desc.join("\n"),
                    )
                    .map_or_else(Vec::new, |m| {
                        vec![blackletter_types::feature::Effect::Meter(m)]
                    });
                    c.add_feature(blackletter_types::feature::Feature {
                        roll_triggers: Vec::new(),
                        name: f.name.clone(),
                        source: Some(blackletter_types::sheet::source::Source::Single(
                            "SRD (2014)".into(),
                        )),
                        effects,
                    });
                }
            }
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            c.sync_health_bonuses();
            Ok(())
        });
        match &res {
            Ok(()) => {
                let c = &self.doc.character;
                let pos = c.classes.classes.len() - 1;
                let cl = &c.classes.classes[pos];
                self.class_sel = pos;
                let mut note = format!(
                    "{} {} added (total {}, PB {})",
                    cl.class,
                    cl.get_level(),
                    c.classes.total_level(),
                    c.skills.proficiency_bonus
                );
                if corpus
                    .class(class_index)
                    .is_some_and(|d| d.spellcasting.is_some())
                {
                    note.push_str(" — spell slots resynced");
                }
                self.report(note, cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    pub(super) fn on_level_down(&mut self, _: &LevelDown, _: &mut Window, cx: &mut Context<Self>) {
        self.on_adjust(-1, cx);
    }

    /// `+`/`-` is section-aware: class level in Basic, ability score in
    /// Abilities, exhaustion in Combat.
    pub(super) fn on_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        match self.section {
            Section::Basic => self.change_level(delta, cx),
            Section::Companions => self.companion_adjust(delta, cx),
            Section::Abilities => {
                let idx = self.sel.min(5);
                let _ = self.doc.try_edit(|c| {
                    let mut scores = [
                        &mut c.ability_scores.str,
                        &mut c.ability_scores.dex,
                        &mut c.ability_scores.con,
                        &mut c.ability_scores.int,
                        &mut c.ability_scores.wis,
                        &mut c.ability_scores.cha,
                    ];
                    let s = &mut scores[idx];
                    s.base = (s.base + delta).clamp(1, 30);
                    Ok::<_, ()>(Some(()))
                });
                cx.notify();
            }
            Section::Combat => self.combat_adjust(delta, cx),
            Section::Inventory => self.item_adjust(delta, cx),
            Section::Purse => self.purse_adjust(delta, cx),
            Section::Conditions => self.adjust_condition_duration(delta, cx),
            _ => {}
        }
    }

    pub(super) fn change_level(&mut self, delta: i64, cx: &mut Context<Self>) {
        let corpus = self.corpus.clone();
        let changed = self.doc.try_edit(|c| {
            let Some(class) = c.classes.classes.get_mut(self.class_sel) else {
                return Err(());
            };
            let next = class.level.0 + delta;
            if !(1..=20).contains(&next) {
                return Err(());
            }
            class.level.0 = next;
            // Level-down provenance: the ledger says exactly what the
            // level being left gave (HP, features, ASI bumps, swap
            // feat) — revoke all of it. No entry (pre-ledger sheet or
            // a level granted outside the flow) revokes nothing but is
            // reported honestly.
            let revoked = if delta < 0 {
                c.revoke_level_grants(self.class_sel, next + 1)
            } else {
                None
            };
            // Peeling below the archetype level must un-pick the
            // subclass: the ledger revoked its features, but a stale
            // subclass string left on the class entry suppressed the
            // level-up overlay's archetype step forever after (live
            // repro 2026-12-12: fighter 3 → `-` → `+` skipped the
            // martial archetype pick).
            if delta < 0
                && let Some(corpus) = &corpus
                && let Some(cl) = c.classes.classes.get(self.class_sel)
                && !cl.subclass.is_empty()
            {
                let below_archetype = corpus
                    .levels_for(&cl.class.index().to_string(), Some(&cl.subclass))
                    .first()
                    .is_some_and(|l| i64::from(l.level) > next);
                if below_archetype {
                    c.classes.classes[self.class_sel].subclass = String::new();
                }
            }
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            Ok(revoked)
        });
        match changed {
            Ok(Some(grant)) => {
                let c = &self.doc.character;
                let name = c.classes.classes[self.class_sel].class.to_string();
                let lvl = c.classes.classes[self.class_sel].level.0;
                let mut parts: Vec<String> = vec![format!("HP -{}", grant.hp)];
                parts.extend(grant.deltas.iter().map(|(s, n)| format!("{s:?} -{n}")));
                for f in grant
                    .feature_names
                    .iter()
                    .chain(&grant.subclass_feature_names)
                {
                    parts.push(format!("feature {f}"));
                }
                if let Some(f) = &grant.feat {
                    parts.push(format!("feat {f}"));
                }
                self.report(
                    format!(
                        "{name} is level {lvl} (PB {}; revoked: {})",
                        c.skills.proficiency_bonus,
                        parts.join(", ")
                    ),
                    cx,
                );
            }
            Ok(None) => {
                let c = &self.doc.character;
                let name = c.classes.classes[self.class_sel].class.to_string();
                let lvl = c.classes.classes[self.class_sel].level.0;
                self.report(
                    format!("{name} is level {lvl} (PB {})", c.skills.proficiency_bonus),
                    cx,
                );
            }
            Err(()) => self.report("level unchanged (bounds 1-20, or no class)", cx),
        }
        cx.notify();
    }

    // ---- combat: damage/heal/rest/death saves (engine is the source) ----
}
