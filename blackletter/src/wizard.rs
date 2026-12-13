//! New-character creation wizard (plan Task 5.1): a linear step flow from
//! blank sheet to a fully granted level-1 `Character`.
//!
//! Steps: name → race (→ subrace when the race has them) → class →
//! background → ability scores (standard array) → class starting-equipment
//! and skill choices → confirm. Pickers (Task 4.2) drive the corpus lookups;
//! the draft is pure data, and `build_character` is a free function so the
//! grant math is testable without a window.
//!
//! Keyboard contract (WIZARD_CTX): enter advances / confirms, shift-enter
//! steps back, up/down move row selections, space toggles a choice,
//! left/right cycle a score, esc cancels. Picker and name-field steps swap
//! the key context exactly like the sheet does (Task 4.2 lesson: an
//! ancestor context's printable bindings would otherwise steal keystrokes).

use std::sync::Arc;

use blackletter_types::{Character, Score, database::corpus::Corpus, library::Library};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Render, ScrollHandle, SharedString,
    Window, actions, div, prelude::*,
};

use crate::field::{Field, FieldCancel, FieldElement, FieldOwner, FieldSubmit};
use crate::picker::{PickKind, Picker, PickerOutcome};
use crate::theme;
use blackletter_types::build::{
    Draft, SpellPrompt, build_character, execute::spec_from_draft, granted_indexes, spell_prompts,
};

pub const WIZARD_CTX: &str = "Wizard";

actions!(
    wizard,
    [
        WizardNext,
        WizardBack,
        WizardUp,
        WizardDown,
        WizardToggle,
        WizardCycleDown,
        WizardCycleUp,
        WizardClearScore,
        WizardCustom,
        WizardCancel
    ]
);

#[must_use]
pub fn wizard_keys() -> Vec<KeyBinding> {
    let ctx = Some(WIZARD_CTX);
    let kb = vec![
        KeyBinding::new("enter", WizardNext, ctx),
        KeyBinding::new("shift-enter", WizardBack, ctx),
        // [ / ] walk steps, matching the sheet's section nav.
        KeyBinding::new("[", WizardBack, ctx),
        KeyBinding::new("]", WizardNext, ctx),
        KeyBinding::new("up", WizardUp, ctx),
        KeyBinding::new("down", WizardDown, ctx),
        // hjkl mirrors the arrows everywhere in the wizard (the rest of
        // the app is hjkl-first; the picker deliberately keeps plain
        // letters for its filter).
        KeyBinding::new("k", WizardUp, ctx),
        KeyBinding::new("j", WizardDown, ctx),
        KeyBinding::new("h", WizardCycleDown, ctx),
        KeyBinding::new("l", WizardCycleUp, ctx),
        KeyBinding::new("space", WizardToggle, ctx),
        KeyBinding::new("left", WizardCycleDown, ctx),
        KeyBinding::new("right", WizardCycleUp, ctx),
        KeyBinding::new("backspace", WizardClearScore, ctx),
        // TCE "Customizing Your Origin" toggle on the bonus step.
        KeyBinding::new("c", WizardCustom, ctx),
        KeyBinding::new("escape", WizardCancel, ctx),
    ];
    // NOTE: deliberately no field_keys(WIZARD_CTX) here — the name step
    // runs in FIELD_CTX (which carries the field table), and extending it
    // into WIZARD_CTX double-binds enter/esc/left/right to Field actions
    // the wizard does not handle, shadowing WizardNext/WizardCancel/
    // WizardCycleUp (live-check finding).
    kb
}

/// The PHB standard array. Point buy is a planned sibling (Task 5.1 step
/// 5 "point-buy 27 + standard array + manual"); the array ships first.
const STANDARD_ARRAY: [i64; 6] = [15, 14, 13, 12, 10, 8];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Name,
    Race,
    Subrace,
    /// The race row's CHOSEN ability-score bonuses (variant human's two
    /// +1s, half-elf's two free +1s): the row's `ability_bonus_options`,
    /// collected into `draft.ability_bonuses` for `build_character`.
    AbilityBonuses,
    Class,
    Background,
    Scores,
    /// One prompt per class option (equipment alternatives, then skill
    /// choices); the payload is the option's index in `pending_options`.
    Choice(usize),
    /// Starting-spells prompts driven by the class's level-1 row
    /// (cantrips_known / spells_known; the wizard's spellbook six is
    /// prose-only and special-cased in `spell_prompts`).
    Spells,
    Confirm,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::Name => "name",
            Step::Race => "race",
            Step::Subrace => "subrace",
            Step::AbilityBonuses => "ability bonuses",
            Step::Class => "class",
            Step::Background => "background",
            Step::Scores => "ability scores",
            Step::Choice(_) => "starting choices",
            Step::Spells => "spells",
            Step::Confirm => "confirm",
        }
    }
}

pub enum WizardOutcome {
    // Boxed: `Character` is far larger than the unit variant (clippy).
    Finished(Box<Character>),
    Cancelled,
}

type FinishFn = Box<dyn FnMut(WizardOutcome, &mut Window, &mut App) + Send>;

pub struct WizardView {
    corpus: Arc<Corpus>,
    library: Entity<Library>,
    draft: Draft,
    steps: Vec<Step>,
    idx: usize,
    /// Row selection for the scores / choice steps.
    sel: usize,
    picker: Option<Entity<Picker>>,
    /// The slot the open spell picker is filling (prompt, index within
    /// the prompt's list); None while the slot overview shows.
    spell_picking: Option<(SpellPrompt, usize)>,
    field: Field,
    status: Option<SharedString>,
    focus_handle: FocusHandle,
    on_finish: Option<FinishFn>,
    /// Viewport for the step's scrollable row list (short windows).
    scroll: ScrollHandle,
    /// TCE "Customizing Your Origin" (p.8) mode on the bonus step: the
    /// race's increases are reassigned by hand (draft.custom_origin_bonuses
    /// carries the allocation).
    custom_origin: bool,
}

impl WizardView {
    pub fn new(
        corpus: Arc<Corpus>,
        library: Entity<Library>,
        on_finish: impl FnMut(WizardOutcome, &mut Window, &mut App) + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = Field::new("");
        field.caret_to_end();
        let mut me = Self {
            corpus,
            library,
            draft: Draft::default(),
            steps: vec![
                Step::Name,
                Step::Race,
                Step::Class,
                Step::Background,
                Step::Scores,
                Step::Confirm,
            ],
            idx: 0,
            sel: 0,
            picker: None,
            spell_picking: None,
            field,
            status: None,
            focus_handle: cx.focus_handle(),
            on_finish: Some(Box::new(on_finish)),
            scroll: ScrollHandle::new(),
            custom_origin: false,
        };
        me.say("start with a name — enter continues", cx);
        me
    }

    fn say(&mut self, line: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some(line.into());
        cx.notify();
    }

    fn step(&self) -> Step {
        self.steps[self.idx]
    }

    /// The class's "choose X from Y" prompts: equipment alternatives
    /// first, then skill choices (PHB ordering).
    fn pending_options(&self) -> Vec<blackletter_types::database::options::ChoiceOption> {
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
    fn ability_bonus_options(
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
    fn increase_pool(&self) -> Vec<i64> {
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
    fn default_allocation(&self) -> Vec<blackletter_types::sheet::feature::AbilityScoreBonus> {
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
    fn custom_allocation_valid(&self) -> bool {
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
    fn rebuild_steps(&mut self) {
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

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut cb) = self.on_finish.take() {
            cb(WizardOutcome::Cancelled, window, cx);
        }
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_self(window, cx);
        self.picker = None;
        if self.idx + 1 < self.steps.len() {
            self.idx += 1;
            self.sel = 0;
            self.scroll.scroll_to_top_of_item(0);
            self.enter_step(window, cx);
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    fn focus_self(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    /// The class's spell prompts (cantrips, 1st-level, …) with counts.
    fn class_prompts(&self) -> Vec<(SpellPrompt, usize)> {
        self.draft
            .class
            .as_deref()
            .map(|ci| spell_prompts(self.corpus.as_ref(), ci))
            .unwrap_or_default()
    }

    fn spell_len(&self, p: SpellPrompt) -> usize {
        match p {
            SpellPrompt::Cantrips => self.draft.cantrips.len(),
            SpellPrompt::Known => self.draft.known.len(),
        }
    }

    /// Flattened slot list position -> (prompt, index within prompt).
    fn slot_at(&self, sel: usize) -> Option<(SpellPrompt, usize)> {
        let mut off = 0;
        for (p, n) in self.class_prompts() {
            if sel < off + n {
                return Some((p, sel - off));
            }
            off += n;
        }
        None
    }

    fn total_slots(&self) -> usize {
        self.class_prompts().iter().map(|(_, n)| *n).sum()
    }

    /// First unfilled slot in reading order (cantrips first).
    fn first_empty_slot(&self) -> Option<usize> {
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
    fn spell_row(&self, sel: usize) -> usize {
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

    fn spell_counts_status(&self) -> String {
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
    fn scrollable(&self, d: gpui::Div) -> gpui::Stateful<gpui::Div> {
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
    fn enter_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn open_picker(&mut self, kind: PickKind, window: &mut Window, cx: &mut Context<Self>) {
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
    fn open_slot_picker(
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

    fn on_pick(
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
    fn score_pool(&self) -> Vec<i64> {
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
    fn move_sel(&mut self, dir: isize, cx: &mut Context<Self>) {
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

    fn cycle_score(&mut self, dir: isize, cx: &mut Context<Self>) {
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

    fn cycle_custom_bonus(&mut self, cx: &mut Context<Self>) {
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

    fn toggle_ability_bonus(&mut self, cx: &mut Context<Self>) {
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

    fn toggle_choice(&mut self, cx: &mut Context<Self>) {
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
    fn missing(&self) -> Vec<String> {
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

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

// ---- FieldOwner / input / focus / render ----

impl FieldOwner for WizardView {
    fn field(&self) -> &Field {
        &self.field
    }

    fn field_mut(&mut self) -> &mut Field {
        &mut self.field
    }

    fn family(&self) -> SharedString {
        crate::design::MONO.into()
    }

    fn size(&self) -> f32 {
        12.0
    }

    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for WizardView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, used) = self.field.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.caret_selection())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.replace_utf16(range_utf16, new_text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }
}

impl Focusable for WizardView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The name field has no derived state to refresh on text change.
fn after_wiz_name_change(_this: &mut WizardView, _cx: &mut gpui::Context<WizardView>) {}

impl Render for WizardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.step();
        let picker_open = self.picker.is_some();
        let name_active = step == Step::Name && !picker_open;

        // Left rail: the step list with done/current markers.
        let rail: Vec<_> = self
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mark = if i < self.idx {
                    "✓"
                } else if i == self.idx {
                    "▸"
                } else {
                    " "
                };
                div()
                    .text_sm()
                    .text_color(if i == self.idx {
                        theme::text()
                    } else {
                        theme::dim()
                    })
                    .child(format!("{mark} {}", s.label()))
            })
            .collect();

        // Center: the current step's body.
        let body = match step {
            Step::Name => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_lg().child("What is the character's name?"))
                .child(
                    div()
                        .w(gpui::px(360.))
                        .child(FieldElement::new(cx.entity())),
                ),
            Step::Spells => {
                if picker_open {
                    div().child("")
                } else {
                    // Slot overview: one row per spell slot, grouped by
                    // prompt. Scrolls (the wizard class lists nine).
                    let names: std::collections::BTreeMap<&str, &str> = self
                        .class_prompts()
                        .iter()
                        .flat_map(|(p, _)| {
                            self.corpus
                                .class_spell_list(
                                    self.draft.class.as_deref().unwrap_or(""),
                                    p.spell_level(),
                                )
                                .into_iter()
                                .map(|sp| (sp.index.as_str(), sp.name.as_str()))
                        })
                        .collect();
                    let mut rows = Vec::new();
                    let mut gslot = 0usize;
                    for (gi, (p, need)) in self.class_prompts().iter().enumerate() {
                        let have = self.spell_len(*p);
                        rows.push(
                            div()
                                .id(("sphdr", gi))
                                .text_sm()
                                .text_color(theme::faint())
                                .pt_1()
                                .child(format!(
                                    "{} — {} of {need}",
                                    p.label().to_uppercase(),
                                    have
                                )),
                        );
                        let list: &[String] = match p {
                            SpellPrompt::Cantrips => &self.draft.cantrips,
                            SpellPrompt::Known => &self.draft.known,
                        };
                        for i in 0..*need {
                            let cursor = gslot == self.sel;
                            let filled = list.get(i);
                            let label = match filled {
                                Some(idx) => names
                                    .get(idx.as_str())
                                    .map(|n| (*n).to_string())
                                    .unwrap_or_else(|| idx.clone()),
                                None => "— empty —".into(),
                            };
                            rows.push(
                                div()
                                    .id(("slot", gslot))
                                    .px_2()
                                    .rounded_sm()
                                    .flex()
                                    .gap_3()
                                    .when(cursor, |d| d.bg(theme::raised()))
                                    .on_click(cx.listener(move |this, _, _window, _cx| {
                                        this.sel = gslot;
                                    }))
                                    .child(
                                        div()
                                            .w(gpui::px(24.))
                                            .text_color(theme::faint())
                                            .child(format!("{}", i + 1)),
                                    )
                                    .child(
                                        div()
                                            .when(filled.is_none(), |d| {
                                                d.text_color(theme::faint())
                                            })
                                            .child(label),
                                    )
                                    .when(cursor, |d| {
                                        d.child(
                                            div()
                                                .ml_auto()
                                                .text_xs()
                                                .text_color(theme::faint())
                                                .child(if filled.is_some() {
                                                    "space re-picks"
                                                } else {
                                                    "enter picks"
                                                }),
                                        )
                                    }),
                            );
                            gslot += 1;
                        }
                    }
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_lg().child("Spells"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::faint())
                                .child(self.spell_counts_status()),
                        )
                        .child(self.scrollable(div().gap_1()).children(rows))
                }
            }
            Step::Race | Step::Subrace | Step::Class | Step::Background => {
                if picker_open {
                    div().child("")
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(format!("Pick a {}.", step.label()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::faint())
                                .child("enter reopens the picker"),
                        )
                }
            }
            Step::Scores => {
                let pool = self.score_pool();
                let pool_s = pool
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join("  ");
                let rows: Vec<_> = Score::ALL_STR
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let selected = i == self.sel;
                        let v = self.draft.scores[i]
                            .map(|v| v.to_string())
                            .unwrap_or("—".into());
                        div()
                            .id(("score", i))
                            .px_2()
                            .py_0()
                            .rounded_sm()
                            .flex()
                            .gap_3()
                            .when(selected, |d| d.bg(theme::raised()))
                            .on_click(cx.listener(move |this, _, _window, _cx| {
                                this.sel = i;
                            }))
                            .child(
                                div()
                                    .w(gpui::px(70.))
                                    .text_color(theme::faint())
                                    .child(name.to_uppercase()),
                            )
                            .child(div().w(gpui::px(50.)).child(v))
                    })
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child("Assign the standard array"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::faint())
                            .child(format!("pool: {pool_s}")),
                    )
                    .child(self.scrollable(div()).children(rows))
            }
            Step::AbilityBonuses => {
                if self.custom_origin {
                    let rows: Vec<_> = Score::ALL_STR
                        .iter()
                        .enumerate()
                        .map(|(j, name)| {
                            let score = Score::ALL[j];
                            let cur = self
                                .draft
                                .custom_origin_bonuses
                                .iter()
                                .find(|b| b.score == score)
                                .map(|b| b.bonus);
                            let cursor = j == self.sel;
                            div()
                                .id(("cust", j))
                                .px_2()
                                .py_0()
                                .rounded_sm()
                                .flex()
                                .gap_3()
                                .when(cursor, |d| d.bg(theme::raised()))
                                .on_click(cx.listener(move |this, _, _window, _cx| {
                                    this.sel = j;
                                }))
                                .child(
                                    div()
                                        .w(gpui::px(110.))
                                        .text_color(theme::faint())
                                        .child(name.to_uppercase()),
                                )
                                .child(div().w(gpui::px(50.)).child(
                                    cur.map(|b| format!("+{b}")).unwrap_or_else(|| "—".into()),
                                ))
                        })
                        .collect();
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_lg().child(format!(
                            "Custom origin (TCE) — reassign {:?} onto different scores",
                            self.increase_pool()
                        )))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::faint())
                                .child("j/k move · space cycles the row (+1/+2/off) · c back to normal · enter checks"),
                        )
                        .child(self.scrollable(div()).children(rows))
                } else {
                    let opts = self.ability_bonus_options().unwrap_or_default();
                    let rows: Vec<_> = if opts.from.options.is_empty() {
                        // Fixed-bonus race: informational rows only.
                        let mut names: Vec<(String, i64)> = Vec::new();
                        if let Some(r) = self
                            .draft
                            .race
                            .as_deref()
                            .and_then(|ri| self.corpus.race(ri))
                        {
                            for b in &r.ability_bonuses {
                                names.push((b.ability_score.name.clone(), b.bonus));
                            }
                        }
                        if let Some(si) = self.draft.subrace.as_deref()
                            && let Some(sub) = self.corpus.subrace(si)
                        {
                            for b in &sub.ability_bonuses {
                                names.push((b.ability_score.name.clone(), b.bonus));
                            }
                        }
                        names
                            .into_iter()
                            .enumerate()
                            .map(|(j, (name, bonus))| {
                                div()
                                    .id(("fixedbonus", j))
                                    .px_2()
                                    .py_0()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        div()
                                            .w(gpui::px(110.))
                                            .text_color(theme::faint())
                                            .child(name),
                                    )
                                    .child(div().w(gpui::px(50.)).child(format!("+{bonus}")))
                            })
                            .collect()
                    } else {
                        opts.from
                            .options
                            .iter()
                            .enumerate()
                            .map(|(j, o)| {
                                let picked =
                                    self.draft.ability_bonuses.contains(&o.ability_score.index);
                                let cursor = j == self.sel;
                                div()
                                    .id(("bonus", j))
                                    .px_2()
                                    .py_0()
                                    .rounded_sm()
                                    .flex()
                                    .gap_3()
                                    .when(cursor, |d| d.bg(theme::raised()))
                                    .on_click(cx.listener(move |this, _, _window, _cx| {
                                        this.sel = j;
                                    }))
                                    .child(div().w(gpui::px(24.)).child(if picked {
                                        "x"
                                    } else {
                                        ""
                                    }))
                                    .child(
                                        div()
                                            .w(gpui::px(110.))
                                            .text_color(theme::faint())
                                            .child(o.ability_score.name.clone()),
                                    )
                                    .child(div().w(gpui::px(50.)).child(format!("+{}", o.bonus)))
                            })
                            .collect()
                    };
                    div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div().text_lg().child(if opts.choose > 0 {
                            format!("Racial ability bonuses — choose {}", opts.choose)
                        } else {
                            "Racial ability bonuses (fixed)".into()
                        }),
                    )
                    .child(
                        div().text_sm().text_color(theme::faint()).child(if opts.choose > 0 {
                            "j/k move · space toggles · enter confirms · c for TCE custom origin"
                        } else {
                            "enter continues · c for TCE custom origin"
                        }),
                    )
                    .child(self.scrollable(div()).children(rows))
                }
            }
            Step::Choice(i) => {
                let opts = self.pending_options();
                let opt = opts.get(i).cloned().unwrap_or_default();
                let cands = opt.candidates();
                let selected = self.draft.choices.get(i).cloned().unwrap_or_default();
                let granted = granted_indexes(self.corpus.as_ref(), &self.draft);
                let rows: Vec<_> = cands
                    .iter()
                    .enumerate()
                    .map(|(j, cand)| {
                        let is_sel = selected.contains(&j);
                        let cursor = j == self.sel;
                        let have = granted.contains(&cand.index);
                        div()
                            .id(("cand", j))
                            .px_2()
                            .rounded_sm()
                            .when(cursor, |d| d.bg(theme::raised()))
                            .when(have, |d| d.text_color(theme::disabled()))
                            .on_click(cx.listener(move |this, _, _window, _cx| {
                                this.sel = j;
                            }))
                            .child(format!(
                                "{} {}{}",
                                if have {
                                    "[✕]"
                                } else if is_sel {
                                    "[x]"
                                } else {
                                    "[ ]"
                                },
                                if cand.quantity > 1 {
                                    format!("{} ×{}", cand.name, cand.quantity)
                                } else {
                                    cand.name.clone()
                                },
                                if have { " — already gained" } else { "" }
                            ))
                    })
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child(opt.desc.clone()))
                    .child(div().text_sm().text_color(theme::faint()).child(format!(
                        "choose {} — j/k move · space toggles · enter confirms",
                        opt.choose
                    )))
                    .child(self.scrollable(div()).children(rows))
            }
            Step::Confirm => {
                let lines = summary(&self.corpus, &self.draft);
                let missing = self.missing();
                let gate = if missing.is_empty() {
                    div()
                } else {
                    div()
                        .text_sm()
                        .text_color(theme::accent())
                        .child(format!("still needed: {}", missing.join(" · ")))
                };
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child(if missing.is_empty() {
                        "Ready"
                    } else {
                        "Not ready yet"
                    }))
                    .child(gate)
                    .child(
                        self.scrollable(div())
                            .children(lines.into_iter().map(|l| div().text_sm().child(l))),
                    )
            }
        };

        let base = div()
            .track_focus(&self.focus_handle)
            .key_context(if picker_open {
                crate::picker::PICKER_CTX
            } else if name_active {
                crate::dungeon_view::FIELD_CTX
            } else {
                WIZARD_CTX
            })
            .size_full()
            .flex()
            .gap_3()
            .p_2()
            .bg(theme::surface())
            .text_color(theme::text())
            .on_action(
                cx.listener(|this, _: &WizardNext, window, cx| match this.step() {
                    Step::Name => {
                        let name = this.field.text().to_string();
                        if name.trim().is_empty() {
                            this.say("a name is required", cx);
                            return;
                        }
                        this.draft.name = name;
                        this.advance(window, cx);
                    }
                    Step::Scores => {
                        if this.draft.scores.iter().all(Option::is_some) {
                            this.advance(window, cx);
                        } else {
                            this.say("assign all six scores first", cx);
                        }
                    }
                    Step::AbilityBonuses => {
                        if this.custom_origin {
                            if this.custom_allocation_valid() {
                                this.advance(window, cx);
                            } else {
                                let pool = this.increase_pool();
                                this.say(
                                    format!(
                                        "custom origin: assign {pool:?} to different scores — space cycles rows, enter checks"
                                    ),
                                    cx,
                                );
                            }
                        } else {
                            let need =
                                this.ability_bonus_options().map(|o| o.choose).unwrap_or(0);
                            let got = this.draft.ability_bonuses.len() as i64;
                            if got == need {
                                this.advance(window, cx);
                            } else if got > need {
                                this.say(
                                    format!(
                                        "too many: {got} selected, only {need} needed — space unselects"
                                    ),
                                    cx,
                                );
                            } else {
                                this.say(
                                    format!(
                                        "not enough yet: {got} of {need} selected — j/k move, space toggles a row, then enter"
                                    ),
                                    cx,
                                );
                            }
                        }
                    }
                    Step::Choice(i) => {
                        let opts = this.pending_options();
                        let need = opts.get(i).map(|o| o.choose).unwrap_or(0);
                        let got = this
                            .draft
                            .choices
                            .get(i)
                            .map(|s| s.len() as i64)
                            .unwrap_or(0);
                        if got == need {
                            this.advance(window, cx);
                        } else if got > need {
                            this.say(
                                format!(
                                    "too many: {got} selected, only {need} needed — space unselects"
                                ),
                                cx,
                            );
                        } else {
                            this.say(
                                format!(
                                    "not enough yet: {got} of {need} selected — j/k move, space toggles a row, then enter"
                                ),
                                cx,
                            );
                        }
                    }
                    Step::Confirm => this.finish(window, cx),
                    Step::Spells => {
                        // All slots filled: enter continues the wizard.
                        // Otherwise enter acts on the highlighted slot.
                        if this.first_empty_slot().is_none() {
                            this.advance(window, cx);
                        } else if let Some((p, idx)) = this.slot_at(this.sel) {
                            this.open_slot_picker(p, idx, window, cx);
                        }
                    }
                    Step::Race | Step::Subrace | Step::Class | Step::Background => {
                        if this.picker.is_none() {
                            let kind = match this.step() {
                                Step::Race => PickKind::Race,
                                Step::Subrace => PickKind::Subrace,
                                Step::Class => PickKind::Class,
                                _ => PickKind::Background,
                            };
                            this.open_picker(kind, window, cx);
                        }
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &WizardBack, window, cx| this.back(window, cx)))
            .on_action(cx.listener(|this, _: &WizardUp, _window, cx| {
                this.move_sel(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WizardDown, _window, cx| {
                this.move_sel(1, cx);
            }))
            .on_action(cx.listener(|this, _: &WizardToggle, window, cx| {
                if matches!(this.step(), Step::Spells) {
                    // space = edit the highlighted slot even when every
                    // slot is filled (enter would advance instead).
                    if this.picker.is_none()
                        && let Some((p, idx)) = this.slot_at(this.sel)
                    {
                        this.open_slot_picker(p, idx, window, cx);
                    }
                    return;
                }
                if matches!(this.step(), Step::Choice(_)) {
                    this.toggle_choice(cx);
                } else if matches!(this.step(), Step::AbilityBonuses) {
                    if this.custom_origin {
                        this.cycle_custom_bonus(cx);
                    } else {
                        this.toggle_ability_bonus(cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &WizardCustom, window, cx| {
                if this.step() != Step::AbilityBonuses {
                    return;
                }
                this.custom_origin = !this.custom_origin;
                if this.custom_origin {
                    // Custom origin replaces the whole trait: the choice
                    // picks go away, and the allocation starts from the
                    // race's own default mapping.
                    this.draft.ability_bonuses.clear();
                    if this.draft.custom_origin_bonuses.is_empty() {
                        this.draft.custom_origin_bonuses = this.default_allocation();
                    }
                } else {
                    this.draft.custom_origin_bonuses.clear();
                }
                this.sel = 0;
                this.enter_step(window, cx);
            }))
            .on_action(cx.listener(|this, _: &WizardCycleDown, _window, cx| {
                this.cycle_score(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WizardCycleUp, _window, cx| {
                this.cycle_score(1, cx);
            }))
            .on_action(cx.listener(|this, _: &WizardClearScore, _window, cx| {
                if this.step() == Step::Scores {
                    this.draft.scores[this.sel] = None;
                    this.say(
                        format!(
                            "{} cleared · pool: {}",
                            Score::ALL_STR[this.sel].to_uppercase(),
                            this.score_pool()
                                .iter()
                                .map(|v| v.to_string())
                                .collect::<Vec<_>>()
                                .join(" ")
                        ),
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &WizardCancel, window, cx| {
                this.cancel(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FieldSubmit, window, cx| {
                // The name field's enter is the same advance as WizardNext.
                this.on_action_submit(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::field::FieldBackspace, _, cx| {
                this.field_mut().backspace();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::field::FieldDelete, _, cx| {
                this.field_mut().delete_forward();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _, cx| {
                this.field_mut().delete_word_back();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::field::FieldLeft, _, cx| {
                this.field_mut().step_caret(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::field::FieldRight, _, cx| {
                this.field_mut().step_caret(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FieldCancel, window, cx| {
                // The name step's field IS the step: escape there must
                // leave the wizard, not just "cancel" an edit that has
                // no other meaning (live complaint: esc did nothing).
                if this.step() == Step::Name {
                    this.cancel(window, cx);
                } else {
                    this.say("field edit cancelled", cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(gpui::px(150.))
                    .children(rail),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(body),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .px_2()
                    .py_1()
                    .bg(theme::surface_alt())
                    .text_xs()
                    .text_color(theme::faint())
                    .child(
                        self.status
                            .clone()
                            .unwrap_or_else(|| "new character wizard".into()),
                    ),
            )
            // Pickers paint last, over a dim scrim (Task 4.2 ruling).
            .when_some(self.picker.clone(), |d, p| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(p),
                )
            });

        // Selection/clipboard chords for the name field (FIELD_CTX);
        // Backspace/Delete/Left/Right are wired explicitly above.
        crate::field_key_actions!(base, cx, after_wiz_name_change)
    }
}

impl WizardView {
    /// Shared enter path for the name step (FieldSubmit == WizardNext).
    fn on_action_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step() == Step::Name {
            let name = self.field.text().to_string();
            if name.trim().is_empty() {
                self.say("a name is required", cx);
                return;
            }
            self.draft.name = name;
        }
        self.advance(window, cx);
    }
}

/// Human-readable confirm summary (also handy for tests).
fn summary(corpus: &Corpus, draft: &Draft) -> Vec<String> {
    let mut out = vec![format!("Name: {}", draft.name)];
    if let Some(r) = draft.race.as_deref().and_then(|i| corpus.race(i)) {
        let sub = draft
            .subrace
            .as_deref()
            .and_then(|i| corpus.subrace(i))
            .map(|s| format!(" ({})", s.name))
            .unwrap_or_default();
        out.push(format!("Race: {}{sub}", r.name));
        if !draft.custom_origin_bonuses.is_empty() {
            let parts: Vec<String> = draft
                .custom_origin_bonuses
                .iter()
                .map(|b| format!("{} +{}", b.score, b.bonus))
                .collect();
            out.push(format!("Custom origin (TCE): {}", parts.join(", ")));
        } else if !draft.ability_bonuses.is_empty() {
            out.push(format!(
                "Racial bonus picks: {}",
                draft.ability_bonuses.join(", ")
            ));
        }
    }
    if let Some(c) = draft.class.as_deref().and_then(|i| corpus.class(i)) {
        out.push(format!("Class: {} (d{}, level 1)", c.name, c.hit_die));
    }
    if let Some(b) = draft
        .background
        .as_deref()
        .and_then(|i| corpus.background(i))
    {
        out.push(format!("Background: {}", b.name));
    }
    let scores: Vec<String> = Score::ALL_STR
        .iter()
        .zip(draft.scores.iter())
        .map(|(n, v)| format!("{n} {}", v.unwrap_or(0)))
        .collect();
    out.push(format!("Scores: {}", scores.join(" ")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_corpus() -> Arc<Corpus> {
        use blackletter_types::database::reference::Edition;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
    }

    /// A race whose bonuses are a CHOICE (half-elf in the SRD; variant
    /// human in the pack) must get an ability-bonus step: without it the
    /// draft never fills `ability_bonuses` and `build_character` refuses
    /// to create the sheet ("offers 2 ability bonus choice(s)").
    #[gpui::test]
    fn a_choice_bonus_race_gets_an_ability_bonuses_step(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "H a l e enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "h a l f - e enter");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("wizard open");
        assert_eq!(
            wiz.read_with(cx, |w, _| w.step()),
            Step::AbilityBonuses,
            "half-elf's chosen +1s get their own step after race"
        );
        // Enter with nothing selected holds the step.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.step()),
            Step::AbilityBonuses,
            "the step gates on the pick count"
        );
        // Toggle two scores: STR, then j to DEX.
        cx.simulate_keystrokes(window.into(), "space j space");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.ability_bonuses.clone()),
            vec!["str".to_string(), "dex".to_string()],
        );
        // A third toggle is refused (choose 2).
        cx.simulate_keystrokes(window.into(), "j space");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.ability_bonuses.len()),
            2,
            "choose 2 means choose 2"
        );
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Class);

        // Finish the walk: class, background, array, prompts, spells.
        cx.simulate_keystrokes(window.into(), "w i z enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a c o enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "right down right down right down right down right down right enter",
        );
        cx.run_until_parked();
        // Half-elf adds a Skill Versatility prompt after the class's own
        // prompts: three equipment (1 each), wizard skills (2), versatility (2).
        cx.simulate_keystrokes(
            window.into(),
            "space enter space enter space enter space j space enter space j space enter space enter",
        );
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "f i r e enter l i g h t enter m a g e enter m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter enter enter",
        );
        cx.run_until_parked();
        assert!(
            root.read_with(cx, |r, _| r.wizard().is_none()),
            "the half-elf creates: the chosen bonuses reached the draft"
        );
    }

    /// TCE "Customizing Your Origin": `c` on the bonus step switches to
    /// a free allocation of the race's increase pool (prefilled with the
    /// race's own mapping); the allocation validates and reaches the
    /// created sheet.
    #[gpui::test]
    fn custom_origin_mode_reassigns_the_bonus_step(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        use blackletter_types::sheet::feature::AbilityScoreBonus;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "H a l e enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "h a l f - e enter");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("wizard open");
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::AbilityBonuses);
        // `c` enters custom mode prefilled with the race's own mapping:
        // Cha +2 (fixed) plus the two chosen slots on Str and Dex.
        cx.simulate_keystrokes(window.into(), "c");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.custom_origin_bonuses.clone()),
            vec![
                AbilityScoreBonus {
                    score: Score::Cha,
                    bonus: 2
                },
                AbilityScoreBonus {
                    score: Score::Str,
                    bonus: 1
                },
                AbilityScoreBonus {
                    score: Score::Dex,
                    bonus: 1
                },
            ],
            "custom mode prefills the default mapping"
        );
        // Move the Str +1 to Wis: cycle Str off (+1→+2→off), walk to
        // Wis, toggle +1.
        cx.simulate_keystrokes(window.into(), "space space j j j j space");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.custom_origin_bonuses.clone()),
            vec![
                AbilityScoreBonus {
                    score: Score::Cha,
                    bonus: 2
                },
                AbilityScoreBonus {
                    score: Score::Dex,
                    bonus: 1
                },
                AbilityScoreBonus {
                    score: Score::Wis,
                    bonus: 1
                },
            ],
        );
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Class);

        // Finish the walk (same prompt chain as the choice-bonus test).
        cx.simulate_keystrokes(window.into(), "w i z enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a c o enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "right down right down right down right down right down right enter",
        );
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "space enter space enter space enter space j space enter space j space enter space enter",
        );
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "f i r e enter l i g h t enter m a g e enter m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter enter enter",
        );
        cx.run_until_parked();
        assert!(
            root.read_with(cx, |r, _| r.wizard().is_none()),
            "the custom-origin half-elf creates"
        );
    }

    /// Drives the wizard exactly like the live check: open via
    /// ctrl-shift-n, pick through the pickers with `enter`, then press
    /// `right` on the scores step. This is the regression test for the
    /// picker-close focus drop and the shadowed right-arrow binding.
    #[gpui::test]
    fn the_full_picker_flow_leaves_the_scores_step_responsive(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();

        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        // Typo + backspace: FIELD_CTX backspace must reach the field
        // (live bug: the wizard never handled FieldBackspace).
        cx.simulate_keystrokes(window.into(), "T e s t y z backspace enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "e l f enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter"); // first elf subrace
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter"); // fixed racial bonuses
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "w i z enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a c o enter");
        cx.run_until_parked();

        let root = window.root(cx).unwrap();
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("wizard open");
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.name.clone()),
            "Testy",
            "backspace deleted the typo'd z"
        );
        let step = wiz.read_with(cx, |w, _| w.step());
        assert_eq!(step, Step::Scores, "flow reached the scores step");

        // The live bug: after the last picker closed, arrow keys died.
        cx.simulate_keystrokes(window.into(), "right");
        cx.run_until_parked();
        let s0 = wiz.read_with(cx, |w, _| w.draft.scores[0]);
        assert!(s0.is_some(), "right arrow assigned STR ({s0:?})");
        cx.simulate_keystrokes(window.into(), "left");
        cx.run_until_parked();
        let s0b = wiz.read_with(cx, |w, _| w.draft.scores[0]);
        assert_ne!(s0, s0b, "left arrow cycled {s0:?} -> {s0b:?}");
        // Regression (live check): right after an assignment must change
        // the value, not cycle a duplicated pool entry onto itself.
        cx.simulate_keystrokes(window.into(), "right right");
        cx.run_until_parked();
        let s0c = wiz.read_with(cx, |w, _| w.draft.scores[0]);
        assert_ne!(s0b, s0c, "right cycled again {s0b:?} -> {s0c:?}");
        // Backspace clears an assigned score (live check: no way to undo).
        cx.simulate_keystrokes(window.into(), "backspace");
        cx.run_until_parked();
        let s0d = wiz.read_with(cx, |w, _| w.draft.scores[0]);
        assert_eq!(s0d, None, "backspace cleared STR ({s0d:?})");
        cx.simulate_keystrokes(window.into(), "down right");
        cx.run_until_parked();
        let s1 = wiz.read_with(cx, |w, _| w.draft.scores[1]);
        assert!(s1.is_some(), "down+right assigned DEX ({s1:?})");

        // Assign the remaining scores (hjkl works the same as arrows)
        // and advance into the first starting-choices step.
        cx.simulate_keystrokes(
            window.into(),
            // STR was cleared by the backspace above: re-assign DEX's
            // neighbors, walk back up, and fill STR last.
            "l h down l down l down l down l up up up up up l enter",
        );
        cx.run_until_parked();
        let step = wiz.read_with(cx, |w, _| w.step());
        assert_eq!(step, Step::Choice(0), "entered the first choice step");

        // Enter with nothing selected must NOT advance (the confusing
        // live case: no feedback about why enter did nothing).
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.step()),
            Step::Choice(0),
            "insufficient selection holds the step"
        );
        // j moves the candidate cursor, space toggles, enter advances.
        cx.simulate_keystrokes(window.into(), "j space");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.sel), 1, "j moved the selection");
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Choice(1));
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.choices[0].clone()),
            vec![1],
            "space toggled candidate 1"
        );

        // Remaining equipment prompts (1 each), then the skill choice
        // (2 of 5).
        cx.simulate_keystrokes(window.into(), "space enter space enter");
        cx.run_until_parked();
        // Skill choice: Acolyte already grants Insight and Religion,
        // so those rows are crossed off and refuse to toggle.
        cx.simulate_keystrokes(window.into(), "j j space");
        cx.run_until_parked();
        assert!(
            wiz.read_with(cx, |w, _| w.draft.choices[3].is_empty()),
            "background-granted Insight must not be pickable"
        );
        cx.simulate_keystrokes(window.into(), "k k space j space enter");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.choices[3].clone()),
            vec![0, 1],
            "Arcana + History picked instead"
        );
        // The acolyte's holy-symbol choice (background equipment
        // prompt, slot 4): take the amulet.
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Choice(4));
        cx.simulate_keystrokes(window.into(), "space enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_none()),
            "the spells step opens on the slot overview, picker closed"
        );

        // Enter on the highlighted (first empty) slot opens the picker;
        // each pick auto-advances to the next empty slot.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_some()),
            "enter on an empty slot opened its picker"
        );
        cx.simulate_keystrokes(window.into(), "f i r e enter l i g h t enter m a g e enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.draft.cantrips.len()), 3);
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_some()),
            "auto-advance carried into the 1st-level slots"
        );

        // Spellbook slots (six 1st-level spells) finish the chain.
        cx.simulate_keystrokes(
            window.into(),
            "m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter",
        );
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.draft.known.len()), 6);
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_none()),
            "the chain returns to the overview when no slot is empty"
        );
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);

        // Enter on a full overview continues; Confirm creates.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Confirm);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let gone = root.read_with(cx, |r, _| r.wizard().is_none());
        assert!(gone, "wizard closed after confirm");
    }

    /// Shared prefix: open the wizard and walk to the spells step
    /// (wizard class: 3 cantrip slots + six 1st-level slots, overview
    /// showing, picker closed).
    fn wizard_to_spells(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::WindowHandle<crate::root::RootView>,
        gpui::Entity<crate::root::RootView>,
        gpui::Entity<WizardView>,
    ) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "T e s t enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "e l f enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter"); // first elf subrace
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter"); // fixed racial bonuses
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "w i z enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a c o enter");
        cx.run_until_parked();
        // Scores: assign the whole array quickly (right cycles a value in).
        cx.simulate_keystrokes(
            window.into(),
            "right down right down right down right down right down right enter",
        );
        cx.run_until_parked();
        // Class option prompts: space toggles, enter advances (the
        // wizard's skill prompt wants two toggles). The acolyte adds a
        // final holy-symbol equipment prompt.
        cx.simulate_keystrokes(
            window.into(),
            "space enter space enter space enter space j space enter space enter",
        );
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("wizard open");
        (window, root, wiz)
    }

    #[gpui::test]
    fn walking_back_into_the_spells_step_edits_slots_never_overfills(
        cx: &mut gpui::TestAppContext,
    ) {
        let (window, _root, wiz) = wizard_to_spells(cx);
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_none()),
            "the step defaults to the closed-picker overview"
        );
        // Fill every slot through the auto-advancing chain.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "f i r e enter l i g h t enter m a g e enter m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter",
        );
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.draft.cantrips.len()), 3);
        assert_eq!(wiz.read_with(cx, |w, _| w.draft.known.len()), 6);
        // Enter on the full overview advances to Confirm; [ walks back
        // into the overview (cursor lands on slot 1).
        cx.simulate_keystrokes(window.into(), "enter [");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
        assert_eq!(wiz.read_with(cx, |w, _| w.sel), 0);
        // Space on a FILLED slot re-picks it: the old bug appended a
        // 4th cantrip and locked confirm (cantrips (4/3)). Now the
        // slot is replaced and the count stays exact. (Enter on a full
        // overview advances instead — space is the edit key.)
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(wiz.read_with(cx, |w, _| w.picker.is_some()));
        cx.simulate_keystrokes(window.into(), "p r e s t enter");
        cx.run_until_parked();
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.cantrips.len()),
            3,
            "the cantrip count stayed at the prompt's need"
        );
        assert!(
            wiz.read_with(cx, |w, _| w
                .draft
                .cantrips
                .iter()
                .any(|i| i == "prestidigitation")),
            "slot 1 was replaced with the new pick"
        );
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_none()),
            "an edit returns to the overview"
        );
        // Confirm still creates.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Confirm);
    }

    #[gpui::test]
    fn the_slot_overview_chains_pickers_and_esc_returns_to_it(cx: &mut gpui::TestAppContext) {
        let (window, _root, wiz) = wizard_to_spells(cx);
        // Enter opens slot 1's picker; one pick auto-advances to slot 2.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_some()),
            "slot 1 picker open"
        );
        cx.simulate_keystrokes(window.into(), "f i r e enter");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.draft.cantrips.len()), 1);
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_some()),
            "the picker advanced to the next empty slot"
        );
        assert_eq!(
            wiz.read_with(cx, |w, _| w.sel),
            1,
            "cursor followed the chain"
        );
        // Esc at any point returns to the overview with the counts.
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_none()),
            "esc closed the picker"
        );
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.cantrips.len()),
            1,
            "the pick stuck"
        );
        // Enter reopens on the highlighted (still-empty) slot.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_some()),
            "enter reopened the picker"
        );
    }

    #[gpui::test]
    fn the_spell_slot_list_scrolls_in_a_short_window(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        // 9 wizard slots + 2 group headers cannot fit 160px of rows.
        let window = cx.open_window(gpui::size(gpui::px(900.), gpui::px(240.)), |_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "T enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "e l f enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "w i z enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a c o enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "right down right down right down right down right down right enter",
        );
        cx.run_until_parked();
        cx.simulate_keystrokes(
            window.into(),
            "space enter space enter space enter space j space enter space enter",
        );
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("wizard open");
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
        // Walk the cursor to the last slot: the viewport must follow.
        cx.simulate_keystrokes(window.into(), "j j j j j j j j");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.sel), 8, "cursor reached slot 9");
        assert!(
            wiz.read_with(cx, |w, _| w.scroll_offset_y()) < 0.,
            "the slot list scrolled to keep the selection in view"
        );
    }

    #[gpui::test]
    fn escape_on_the_name_step_cancels_the_wizard(cx: &mut gpui::TestAppContext) {
        // Live complaint: esc did nothing on the first step — the name
        // field's FieldCancel swallowed it. The field IS the step, so
        // escape must leave the wizard.
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        assert!(
            root.read_with(cx, |r, _| r.wizard().is_none()),
            "escape on the name step cancelled the wizard"
        );
    }

    #[gpui::test]
    fn escape_cancels_the_wizard_from_a_spell_step(cx: &mut gpui::TestAppContext) {
        let (window, root, wiz) = wizard_to_spells(cx);
        assert_eq!(
            wiz.read_with(cx, |w, _| w.step()),
            Step::Spells,
            "prefix reached the spells overview"
        );
        // Overview (picker closed): esc cancels the wizard outright.
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert!(
            root.read_with(cx, |r, _| r.wizard().is_none()),
            "second escape cancelled the wizard"
        );
    }

    /// Live bug (2026-11-24): after closing the wizard early the keyboard
    /// was dead until a mouse click. gpui clears window focus when the
    /// focused entity is dropped, so the root must reclaim it before the
    /// wizard is released. As a workshop TAB, esc discards the draft and
    /// the tab falls back to its empty state; the keyboard must still
    /// reach the other tabs from there.
    #[gpui::test]
    fn discarding_the_draft_keeps_the_keyboard_alive(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        // Name step: escape is the field's cancel, not the wizard's.
        // Walk to the race step (picker open), then escape closes the
        // picker, escape cancels the wizard.
        cx.simulate_keystrokes(window.into(), "T enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "escape escape");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        assert!(
            root.read_with(cx, |r, _| r.wizard().is_none()),
            "the draft was discarded"
        );
        assert_eq!(
            root.read_with(cx, |r, _| r.mode()),
            crate::root::Mode::Workshop,
            "the workshop tab stays open (empty state)"
        );
        // The keyboard must work with no mouse click: ctrl-1 switches
        // to the sheet, `]` advances its section.
        cx.simulate_keystrokes(window.into(), "ctrl-1 ]");
        cx.run_until_parked();
        let sheet = root
            .read_with(cx, |r, _| r.sheet_view().cloned())
            .expect("sheet view built by the tab switch");
        assert_ne!(
            sheet.read_with(cx, |s, _| s.section()),
            crate::sheet_view::Section::Basic,
            "`]` reached the sheet after the draft was discarded"
        );
    }

    /// Live bug (2026-12-04): the wizard was a render-hijack over every
    /// tab, so switching to Wiki/Dungeon while it was open focused a
    /// view that was not in the tree — the keyboard died and could not
    /// even switch tabs back. As a pane the wizard follows the tab
    /// system: leaving keeps the draft, re-entry refocuses it, and the
    /// keyboard works everywhere in between.
    #[gpui::test]
    fn leaving_the_workshop_tab_keeps_the_draft_and_the_keyboard(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        assert_eq!(
            root.read_with(cx, |r, _| r.mode()),
            crate::root::Mode::Workshop,
            "ctrl-shift-n lands in the workshop tab"
        );
        // Start a draft (name committed), then roam: wiki, back to
        // workshop. The race picker is open; esc closes it first.
        cx.simulate_keystrokes(window.into(), "T enter escape");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "ctrl-3");
        cx.run_until_parked();
        assert_eq!(root.read_with(cx, |r, _| r.mode()), crate::root::Mode::Wiki);
        // The keyboard survived the switch: ctrl-4 returns to the tab.
        cx.simulate_keystrokes(window.into(), "ctrl-4");
        cx.run_until_parked();
        assert_eq!(
            root.read_with(cx, |r, _| r.mode()),
            crate::root::Mode::Workshop
        );
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("the draft survived the tab switch");
        assert_eq!(
            wiz.read_with(cx, |w, _| w.draft.name.clone()),
            "T",
            "the draft survived unrendered"
        );
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Race);
        // Re-entry handed the wizard the keyboard: enter reopens the
        // race picker (no mouse click).
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(
            wiz.read_with(cx, |w, _| w.picker.is_some()),
            "the wizard has the keyboard again after re-entry"
        );
    }

    /// Scroll ruling (2026-11-24): wizard row lists scroll in short
    /// windows and j/k keep the selection in view, like the sheet.
    #[gpui::test]
    fn the_wizard_row_list_scrolls_in_a_short_window(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(wizard_keys());
            Autosave::init(cx);
        });
        let window = cx.open_window(gpui::size(gpui::px(900.), gpui::px(160.)), |_, cx| {
            crate::root::RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "T enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "e l f enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter"); // first elf subrace
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter"); // fixed racial bonuses
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "w i z enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "a c o enter");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        let wiz = root
            .read_with(cx, |r, _| r.wizard().cloned())
            .expect("wizard open");
        assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Scores);
        cx.simulate_keystrokes(window.into(), "j j j j j");
        cx.run_until_parked();
        assert_eq!(wiz.read_with(cx, |w, _| w.sel), 5);
        assert!(
            wiz.read_with(cx, |w, _| w.scroll_offset_y()) < 0.,
            "the score rows scrolled to keep the selection in view"
        );
    }
}
