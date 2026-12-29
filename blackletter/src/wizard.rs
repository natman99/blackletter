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

mod picks;
mod render;
mod steps;
mod summary;
use summary::summary;
#[cfg(test)]
mod tests;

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
