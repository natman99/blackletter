//! The picks slice of `WizardView` (root: `wizard.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl WizardView {
    pub(super) fn open_picker(
        &mut self,
        kind: PickKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lib = self.library.read(cx).clone();
        let corpus = self.corpus.clone();
        let wiz = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::new(
                kind,
                corpus,
                Some(&lib),
                move |outcome, window, cx| {
                    wiz.update(cx, |v, cx| v.on_pick(kind, outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        if kind == PickKind::Subrace
            && let Some(ri) = &self.draft.race
            && let Some(r) = self.corpus.race(ri)
        {
            let allowed: Vec<String> = r.subraces.iter().map(|sr| sr.index.clone()).collect();
            picker.update(cx, |p, _| p.restrict(&allowed));
        }
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.say("type to filter · ↑/↓ move · enter picks · esc closes", cx);
        cx.notify();
    }

    /// Open the searchable picker for one slot. Already-chosen spells
    /// are excluded; picking fills the slot (or replaces it when the
    /// slot already holds a spell), then the picker auto-advances to
    /// the next empty slot. esc returns to the slot overview.
    pub(super) fn open_slot_picker(
        &mut self,
        prompt: SpellPrompt,
        slot: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ci) = self.draft.class.clone() else {
            return;
        };
        let chosen: &[String] = match prompt {
            SpellPrompt::Cantrips => &self.draft.cantrips,
            SpellPrompt::Known => &self.draft.known,
        };
        let allowed: Vec<String> = self
            .corpus
            .class_spell_list(&ci, prompt.spell_level())
            .iter()
            .map(|sp| sp.index.clone())
            .filter(|idx| !chosen.contains(idx))
            .collect();
        self.spell_picking = Some((prompt, slot));
        self.say(
            format!(
                "picking {} slot {} — type to search, enter picks, esc back to the list",
                prompt.label(),
                slot + 1
            ),
            cx,
        );
        self.open_picker(PickKind::Spell, window, cx);
        if let Some(picker) = self.picker.clone() {
            picker.update(cx, |p, _| p.restrict(&allowed));
        }
    }

    pub(super) fn on_pick(
        &mut self,
        kind: PickKind,
        outcome: PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_self(window, cx);
        self.picker = None;
        match outcome {
            PickerOutcome::Cancelled => {
                self.spell_picking = None;
                if matches!(self.step(), Step::Spells) {
                    self.say(
                        format!(
                            "{} — enter picks the highlighted slot",
                            self.spell_counts_status()
                        ),
                        cx,
                    );
                } else {
                    self.say("picker closed — enter reopens it", cx);
                }
            }
            PickerOutcome::Chosen(index) => match kind {
                PickKind::Race => {
                    self.draft.race = Some(index);
                    self.draft.subrace = None;
                    // Chosen bonuses belong to the old race's option set.
                    self.draft.ability_bonuses.clear();
                    self.draft.custom_origin_bonuses.clear();
                    self.custom_origin = false;
                    self.rebuild_steps();
                    self.say("race chosen", cx);
                    self.advance(window, cx);
                }
                PickKind::Subrace => {
                    self.draft.subrace = Some(index);
                    // The subrace's fixed bonuses join the increase pool:
                    // a half-built custom allocation no longer matches.
                    self.draft.custom_origin_bonuses.clear();
                    self.say("subrace chosen", cx);
                    self.advance(window, cx);
                }
                PickKind::Class => {
                    self.draft.class = Some(index);
                    self.draft.choices = vec![Vec::new(); self.pending_options().len()];
                    self.draft.cantrips.clear();
                    self.draft.known.clear();
                    self.rebuild_steps();
                    self.say("class chosen", cx);
                    self.advance(window, cx);
                }
                PickKind::Background => {
                    self.draft.background = Some(index);
                    // Backgrounds carry their own choose-N prompts
                    // (holy symbol, gaming set, instrument): rebuild
                    // the step list and grow the choice slots to match.
                    self.rebuild_steps();
                    self.draft
                        .choices
                        .resize(self.pending_options().len(), Vec::new());
                    self.say("background chosen", cx);
                    self.advance(window, cx);
                }
                PickKind::Spell => {
                    let Step::Spells = self.step() else {
                        self.say("that pick does not belong here", cx);
                        return;
                    };
                    let Some((p, slot)) = self.spell_picking else {
                        return;
                    };
                    self.spell_picking = None;
                    let replacing = match p {
                        SpellPrompt::Cantrips => {
                            if slot < self.draft.cantrips.len() {
                                self.draft.cantrips[slot] = index;
                                true
                            } else {
                                self.draft.cantrips.push(index);
                                false
                            }
                        }
                        SpellPrompt::Known => {
                            if slot < self.draft.known.len() {
                                self.draft.known[slot] = index;
                                true
                            } else {
                                self.draft.known.push(index);
                                false
                            }
                        }
                    };
                    if replacing {
                        // An edit returns to the overview; only filling
                        // an empty slot chains into the next one.
                        self.say(
                            format!("{} replaced — {}", p.label(), self.spell_counts_status()),
                            cx,
                        );
                        cx.notify();
                    } else if let Some(next) = self.first_empty_slot() {
                        // Auto-advance: the next empty slot's picker.
                        self.sel = next;
                        if let Some((p2, i2)) = self.slot_at(next) {
                            self.open_slot_picker(p2, i2, window, cx);
                        }
                    } else {
                        self.say("all spells picked — enter continues", cx);
                        cx.notify();
                    }
                }
                _ => self.say("that pick does not belong here", cx),
            },
        }
    }

    // ---- scores step ----

    /// The unassigned values of the standard array. The selected row's
    /// own value counts as assigned: `cycle_score` re-adds it exactly
    /// once, so leaving it in the pool too would duplicate it and
    /// right-arrow would cycle the value onto itself forever (live-check
    /// finding: right arrow "does nothing" after any assignment).
    pub(super) fn score_pool(&self) -> Vec<i64> {
        let mut pool: Vec<i64> = STANDARD_ARRAY.to_vec();
        for v in self.draft.scores.iter() {
            if let Some(v) = *v
                && let Some(p) = pool.iter().position(|x| *x == v)
            {
                pool.remove(p);
            }
        }
        pool.sort_unstable();
        pool
    }

    /// Up/down (and k/j): walk the selected row of the current step.
    pub(super) fn move_sel(&mut self, dir: isize, cx: &mut Context<Self>) {
        let last = match self.step() {
            Step::Scores => 5,
            Step::AbilityBonuses => {
                if self.custom_origin {
                    5
                } else {
                    self.ability_bonus_options()
                        .map(|o| o.from.options.len().saturating_sub(1))
                        .unwrap_or(0)
                }
            }
            Step::Spells => self.total_slots().saturating_sub(1),
            Step::Choice(i) => {
                let opts = self.pending_options();
                match opts.get(i) {
                    Some(o) => o.candidates().len().saturating_sub(1),
                    None => return,
                }
            }
            _ => return,
        };
        let next = (self.sel as isize + dir).clamp(0, last as isize) as usize;
        if next != self.sel {
            self.sel = next;
            let row = match self.step() {
                Step::Spells => self.spell_row(next),
                _ => next,
            };
            self.scroll.scroll_to_item(row);
            cx.notify();
        }
    }

    pub(super) fn cycle_score(&mut self, dir: isize, cx: &mut Context<Self>) {
        if self.step() != Step::Scores {
            return;
        }
        let row = self.sel;
        // The cycle list is the free pool plus the row's own current value.
        let mut values = self.score_pool();
        if let Some(cur) = self.draft.scores[row] {
            values.push(cur);
            values.sort_unstable();
        }
        if values.is_empty() {
            return;
        }
        let pos = self.draft.scores[row]
            .and_then(|cur| values.iter().position(|v| *v == cur))
            .unwrap_or(values.len());
        let next = (pos as isize + dir).rem_euclid(values.len() as isize) as usize;
        self.draft.scores[row] = Some(values[next]);
        self.say(
            format!(
                "{} = {} · pool: {}",
                Score::ALL_STR[row].to_uppercase(),
                values[next],
                self.score_pool()
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            cx,
        );
    }

    // ---- choice steps ----

    pub(super) fn cycle_custom_bonus(&mut self, cx: &mut Context<Self>) {
        let Some(&score) = Score::ALL.get(self.sel) else {
            return;
        };
        let pos = self
            .draft
            .custom_origin_bonuses
            .iter()
            .position(|b| b.score == score);
        match pos {
            None => self
                .draft
                .custom_origin_bonuses
                .push(blackletter_types::sheet::feature::AbilityScoreBonus { score, bonus: 1 }),
            Some(i) => {
                let cur = self.draft.custom_origin_bonuses[i].bonus;
                if cur < 2 {
                    self.draft.custom_origin_bonuses[i].bonus = cur + 1;
                } else {
                    self.draft.custom_origin_bonuses.remove(i);
                }
            }
        }
        let now = self
            .draft
            .custom_origin_bonuses
            .iter()
            .find(|b| b.score == score)
            .map(|b| format!("+{}", b.bonus))
            .unwrap_or_else(|| "—".into());
        self.say(
            format!(
                "{score} now {now} · pool {:?} · c back to normal",
                self.increase_pool()
            ),
            cx,
        );
        cx.notify();
    }

    pub(super) fn toggle_ability_bonus(&mut self, cx: &mut Context<Self>) {
        let Some(opts) = self.ability_bonus_options() else {
            return;
        };
        let Some(o) = opts.from.options.get(self.sel) else {
            return;
        };
        let index = o.ability_score.index.clone();
        let name = o.ability_score.name.clone();
        match self.draft.ability_bonuses.iter().position(|s| *s == index) {
            Some(p) => {
                self.draft.ability_bonuses.remove(p);
                self.say(format!("{name} unselected"), cx);
            }
            None => {
                if self.draft.ability_bonuses.len() as i64 >= opts.choose {
                    self.say(
                        format!(
                            "only {} bonus(es) — space unselects another first",
                            opts.choose
                        ),
                        cx,
                    );
                    return;
                }
                self.draft.ability_bonuses.push(index);
                self.say(
                    format!(
                        "{name} +{} · {} of {} selected",
                        o.bonus,
                        self.draft.ability_bonuses.len(),
                        opts.choose
                    ),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_choice(&mut self, cx: &mut Context<Self>) {
        let Step::Choice(i) = self.step() else {
            return;
        };
        let opts = self.pending_options();
        let Some(opt) = opts.get(i) else { return };
        let cands = opt.candidates();
        let Some(cand) = cands.get(self.sel) else {
            return;
        };
        let granted = granted_indexes(self.corpus.as_ref(), &self.draft);
        if granted.contains(&cand.index) {
            self.say(
                format!("{} is already gained — pick another", cand.name),
                cx,
            );
            return;
        }
        let idx = self.sel;
        let sel = &mut self.draft.choices[i];
        match sel.iter().position(|c| *c == idx) {
            Some(p) => {
                sel.remove(p);
            }
            None => {
                // A `multiple` bundle ("a martial weapon AND a shield") counts
                // as ONE selection, so its members stay addable once the
                // bundle is already open.
                let bundle_open = opt.candidates()[idx]
                    .bundle
                    .is_some_and(|b| sel.iter().any(|&i| opt.candidates()[i].bundle == Some(b)));
                if bundle_open || (opt.counted_selections(sel) as i64) < opt.choose {
                    sel.push(idx);
                } else {
                    self.say(
                        format!("only {} to choose — unselect one first", opt.choose),
                        cx,
                    );
                    return;
                }
            }
        }
        self.say(
            format!(
                "{} selected of {}",
                opt.counted_selections(&self.draft.choices[i]),
                opt.choose
            ),
            cx,
        );
    }

    // ---- finish ----

    /// Everything the draft still owes before confirm (the confirm step
    /// lists these and finish refuses until they are all filled).
    pub(super) fn missing(&self) -> Vec<String> {
        let mut m = Vec::new();
        if self.draft.name.trim().is_empty() {
            m.push("name".into());
        }
        if self.draft.race.is_none() {
            m.push("race".into());
        }
        if self.steps.contains(&Step::Subrace) && self.draft.subrace.is_none() {
            m.push("subrace".into());
        }
        if self.steps.contains(&Step::AbilityBonuses) {
            if self.custom_origin {
                if !self.custom_allocation_valid() {
                    m.push("ability bonuses".into());
                }
            } else {
                let need = self.ability_bonus_options().map(|o| o.choose).unwrap_or(0);
                if self.draft.ability_bonuses.len() as i64 != need {
                    m.push("ability bonuses".into());
                }
            }
        }
        if self.draft.class.is_none() {
            m.push("class".into());
        }
        if self.draft.background.is_none() {
            m.push("background".into());
        }
        if self.draft.scores.iter().any(Option::is_none) {
            m.push("all six ability scores".into());
        }
        for (i, opt) in self.pending_options().iter().enumerate() {
            let have = self
                .draft
                .choices
                .get(i)
                .map(|s| opt.counted_selections(s))
                .unwrap_or(0);
            let need = usize::try_from(opt.choose).unwrap_or(0);
            if have != need {
                m.push(format!("{} ({have}/{need})", opt.desc));
            }
        }
        if let Some(ci) = self.draft.class.as_deref() {
            for (p, n) in spell_prompts(self.corpus.as_ref(), ci) {
                let have = match p {
                    SpellPrompt::Cantrips => self.draft.cantrips.len(),
                    SpellPrompt::Known => self.draft.known.len(),
                };
                if have != n {
                    m.push(format!("{}s ({have}/{n})", p.label()));
                }
            }
        }
        m
    }

    pub(super) fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let missing = self.missing();
        if !missing.is_empty() {
            self.say(
                format!("cannot create yet — still needed: {}", missing.join(", ")),
                cx,
            );
            return;
        }
        let outcome = match build_character(&self.corpus, &self.draft) {
            Ok(mut c) => {
                // Freeze the recipe into the sheet: the workshop's
                // Planner branches from this spec (workshop plan).
                c.spec = spec_from_draft(&self.corpus, &self.draft);
                WizardOutcome::Finished(Box::new(c))
            }
            Err(e) => {
                self.say(format!("cannot create: {e}"), cx);
                return;
            }
        };
        if let Some(mut cb) = self.on_finish.take() {
            cb(outcome, window, cx);
        }
    }
}
