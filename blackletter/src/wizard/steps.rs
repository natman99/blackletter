//! The steps slice of `WizardView` (root: `wizard.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl WizardView {
    pub(super) fn say(&mut self, line: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some(line.into());
        cx.notify();
    }

    pub(super) fn step(&self) -> Step {
        self.steps[self.idx]
    }

    /// The class's "choose X from Y" prompts: equipment alternatives
    /// first, then skill choices (PHB ordering).
    pub(super) fn pending_options(
        &self,
    ) -> Vec<blackletter_types::database::options::ChoiceOption> {
        let Some(ci) = &self.draft.class else {
            return Vec::new();
        };
        let Some(db) = self.corpus.class(ci) else {
            return Vec::new();
        };
        let mut opts = db.starting_equipment_options.clone();
        opts.extend(db.proficiency_choices.clone());
        opts.extend(blackletter_types::build::trait_proficiency_prompts(
            &self.corpus,
            self.draft.race.as_deref(),
            self.draft.subrace.as_deref(),
        ));
        // Background "choose a type of gaming set / artisan's tools /
        // vehicle" prompts, last in the same ordinal scheme the engine
        // uses for `draft.choices`.
        opts.extend(blackletter_types::build::background_proficiency_prompts(
            &self.corpus,
            self.draft.background.as_deref(),
        ));
        // Background equipment choices (entertainer's instrument),
        // after the proficiency prompts to match the engine's slots.
        opts.extend(blackletter_types::build::background_equipment_options(
            &self.corpus,
            self.draft.background.as_deref(),
        ));
        opts
    }

    /// The race row's chosen-bonus prompt (variant human, half-elf,
    /// variant tiefling...): absent for races with fixed bonuses.
    pub(super) fn ability_bonus_options(
        &self,
    ) -> Option<blackletter_types::database::race::AbilityBonusOptions> {
        self.draft
            .race
            .as_deref()
            .and_then(|ri| self.corpus.race(ri))
            .and_then(|r| r.ability_bonus_options.clone())
    }

    /// The race+subrace increase multiset the bonus step manages: fixed
    /// row bonuses, subrace bonuses, and one per chosen slot.
    pub(super) fn increase_pool(&self) -> Vec<i64> {
        match self
            .draft
            .race
            .as_deref()
            .and_then(|ri| self.corpus.race(ri))
        {
            Some(r) => {
                let sub = self
                    .draft
                    .subrace
                    .as_deref()
                    .and_then(|si| self.corpus.subrace(si));
                blackletter_types::build::race_increase_pool(r, sub)
            }
            None => Vec::new(),
        }
    }

    /// Prefill for entering custom-origin mode: the race's own mapping
    /// (fixed bonuses as-is, chosen slots on the first unused option
    /// scores), so toggling the mode starts from the default build.
    pub(super) fn default_allocation(
        &self,
    ) -> Vec<blackletter_types::sheet::feature::AbilityScoreBonus> {
        use blackletter_types::sheet::feature::AbilityScoreBonus;
        let mut out: Vec<AbilityScoreBonus> = Vec::new();
        let Some(r) = self
            .draft
            .race
            .as_deref()
            .and_then(|ri| self.corpus.race(ri))
        else {
            return out;
        };
        let push = |index: &str, bonus: i64, out: &mut Vec<AbilityScoreBonus>| {
            if let Some(pos) = Score::ALL_STR.iter().position(|k| *k == index) {
                out.push(AbilityScoreBonus {
                    score: Score::ALL[pos],
                    bonus: i32::try_from(bonus).unwrap_or(1),
                });
            }
        };
        for b in &r.ability_bonuses {
            push(&b.ability_score.index, b.bonus, &mut out);
        }
        if let Some(si) = self.draft.subrace.as_deref()
            && let Some(sub) = self.corpus.subrace(si)
        {
            for b in &sub.ability_bonuses {
                push(&b.ability_score.index, b.bonus, &mut out);
            }
        }
        if let Some(opts) = &r.ability_bonus_options {
            let mut need = usize::try_from(opts.choose).unwrap_or(0);
            for o in &opts.from.options {
                if need == 0 {
                    break;
                }
                let taken = out.iter().any(|b| {
                    Score::ALL
                        .iter()
                        .position(|s| *s == b.score)
                        .and_then(|p| Score::ALL_STR.get(p))
                        == Some(&o.ability_score.index.as_str())
                });
                if taken {
                    continue;
                }
                push(&o.ability_score.index, o.bonus, &mut out);
                need -= 1;
            }
        }
        out
    }

    /// Custom-origin allocation is legal when it reassigns exactly the
    /// race's increase multiset onto distinct scores (TCE p.8).
    pub(super) fn custom_allocation_valid(&self) -> bool {
        let pool = self.increase_pool();
        let mut got: Vec<i64> = self
            .draft
            .custom_origin_bonuses
            .iter()
            .map(|b| i64::from(b.bonus))
            .collect();
        got.sort_unstable();
        if got != pool {
            return false;
        }
        let mut seen: Vec<Score> = Vec::new();
        self.draft.custom_origin_bonuses.iter().all(|b| {
            if seen.contains(&b.score) {
                false
            } else {
                seen.push(b.score);
                true
            }
        })
    }

    /// Rebuild the step list after race/class picks: subrace step appears
    /// only for subrace-bearing races; one Choice step per class option.
    pub(super) fn rebuild_steps(&mut self) {
        let mut steps = vec![Step::Name];
        steps.push(Step::Race);
        if let Some(ri) = &self.draft.race
            && let Some(r) = self.corpus.race(ri)
            && !r.subraces.is_empty()
        {
            steps.push(Step::Subrace);
        }
        if !self.increase_pool().is_empty() {
            steps.push(Step::AbilityBonuses);
        }
        steps.push(Step::Class);
        steps.push(Step::Background);
        steps.push(Step::Scores);
        for i in 0..self.pending_options().len() {
            steps.push(Step::Choice(i));
        }
        if let Some(ci) = self.draft.class.as_deref()
            && !spell_prompts(self.corpus.as_ref(), ci).is_empty()
        {
            steps.push(Step::Spells);
        }
        steps.push(Step::Confirm);
        self.steps = steps;
    }

    pub(super) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut cb) = self.on_finish.take() {
            cb(WizardOutcome::Cancelled, window, cx);
        }
    }

    pub(super) fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_self(window, cx);
        self.picker = None;
        if self.idx + 1 < self.steps.len() {
            self.idx += 1;
            self.sel = 0;
            self.scroll.scroll_to_top_of_item(0);
            self.enter_step(window, cx);
        }
    }

    pub(super) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_self(window, cx);
        self.picker = None;
        if self.idx > 0 {
            self.idx -= 1;
            self.sel = 0;
            self.scroll.scroll_to_top_of_item(0);
            self.enter_step(window, cx);
        }
    }

    /// Focus the wizard *before* the closing picker entity is released:
    /// gpui clears window focus when the focused entity is dropped, and
    /// that drop lands after the update frame — reclaiming afterwards
    /// loses to it (live-check finding: every keyboard step went dead
    /// after the first picker closed).
    pub(super) fn focus_self(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    /// The class's spell prompts (cantrips, 1st-level, …) with counts.
    pub(super) fn class_prompts(&self) -> Vec<(SpellPrompt, usize)> {
        self.draft
            .class
            .as_deref()
            .map(|ci| spell_prompts(self.corpus.as_ref(), ci))
            .unwrap_or_default()
    }

    pub(super) fn spell_len(&self, p: SpellPrompt) -> usize {
        match p {
            SpellPrompt::Cantrips => self.draft.cantrips.len(),
            SpellPrompt::Known => self.draft.known.len(),
        }
    }

    /// Flattened slot list position -> (prompt, index within prompt).
    pub(super) fn slot_at(&self, sel: usize) -> Option<(SpellPrompt, usize)> {
        let mut off = 0;
        for (p, n) in self.class_prompts() {
            if sel < off + n {
                return Some((p, sel - off));
            }
            off += n;
        }
        None
    }

    pub(super) fn total_slots(&self) -> usize {
        self.class_prompts().iter().map(|(_, n)| *n).sum()
    }

    /// First unfilled slot in reading order (cantrips first).
    pub(super) fn first_empty_slot(&self) -> Option<usize> {
        let mut off = 0;
        for (p, n) in self.class_prompts() {
            if self.spell_len(p) < n {
                return Some(off + self.spell_len(p));
            }
            off += n;
        }
        None
    }

    /// Row index of slot `sel` in the rendered list (each prompt adds
    /// a group header row before its slots).
    pub(super) fn spell_row(&self, sel: usize) -> usize {
        let mut off = 0;
        let mut row = 0;
        for (_p, n) in self.class_prompts() {
            if sel < off + n {
                return row + 1 + (sel - off);
            }
            off += n;
            row += 1 + n;
        }
        row
    }

    pub(super) fn spell_counts_status(&self) -> String {
        let parts: Vec<String> = self
            .class_prompts()
            .iter()
            .map(|(p, n)| format!("{} {}/{}", p.label(), self.spell_len(*p), n))
            .collect();
        parts.join(" · ")
    }

    /// The step's row list becomes a scroll viewport at short window
    /// heights (same pattern as the sheet sections, Task ruling
    /// 2026-11-24). One tracked div per frame: only one step renders.
    pub(super) fn scrollable(&self, d: gpui::Div) -> gpui::Stateful<gpui::Div> {
        d.flex_1()
            .min_h_0()
            .id("wizard-scroll")
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
    }

    #[cfg(test)] // the scroll regression test's window into the viewport
    pub fn scroll_offset_y(&self) -> f32 {
        self.scroll.offset().y.as_f32()
    }

    /// Side effects on entering a step: picker steps open their picker.
    pub(super) fn enter_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step() {
            Step::Race => self.open_picker(PickKind::Race, window, cx),
            Step::Subrace => self.open_picker(PickKind::Subrace, window, cx),
            Step::Class => self.open_picker(PickKind::Class, window, cx),
            Step::Background => self.open_picker(PickKind::Background, window, cx),
            Step::Scores => self.say("↑/↓ pick · ←/→ cycle the array · backspace clears", cx),
            Step::AbilityBonuses => {
                if self.custom_origin {
                    let pool = self.increase_pool();
                    self.say(
                        format!(
                            "custom origin (TCE) — reassign {pool:?} onto different scores · space cycles a row · c back to normal"
                        ),
                        cx,
                    );
                } else {
                    let need = self.ability_bonus_options().map(|o| o.choose).unwrap_or(0);
                    if need > 0 {
                        self.say(
                            format!(
                                "choose {need} — j/k move · space toggles · enter confirms · c for TCE custom origin"
                            ),
                            cx,
                        );
                    } else {
                        self.say(
                            "fixed racial bonuses — enter continues · c for TCE custom origin",
                            cx,
                        );
                    }
                }
            }
            Step::Choice(i) => {
                let opts = self.pending_options();
                match opts.get(i) {
                    Some(o) => self.say(
                        format!("{} — j/k move · space toggles · enter confirms", o.desc),
                        cx,
                    ),
                    None => self.say("choose", cx),
                }
            }
            Step::Spells => {
                // The overview is the default face of the step: slots
                // listed, picker closed until a slot is chosen.
                self.spell_picking = None;
                self.sel = self.first_empty_slot().unwrap_or(0);
                self.say(
                    format!(
                        "{} — enter picks the highlighted slot · j/k move",
                        self.spell_counts_status()
                    ),
                    cx,
                );
            }
            Step::Confirm => self.say("enter creates the character · [ walks back to edit", cx),
            Step::Name => self.say("start with a name — enter continues", cx),
        }
    }
}
