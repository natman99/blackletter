//! Monster Workshop tab (monster-workshop-plan.md Phase 4): the
//! three-pane Typeset Ledger from the mockup. Left rail: quick-start
//! templates and `clone from SRD`. Center: the structured editor — a
//! flat row list over the `MonsterSpec`, `j/k` cursor, `enter` edits
//! the cursor row through the shared `Field`, `+/-` bump numeric
//! rows, `t` adds a priced trait (picker over the lever table), `a`
//! adds an action, `x` deletes the cursor row. Right rail: BALANCE
//! TELEMETRY — the `BalanceReport` from the shared evaluator,
//! re-computed on every edit (pure, ~microseconds, no executor).
//!
//! The view owns no balance math: it renders whatever
//! `blackletter_types::workshop::evaluate_monster` says, with the
//! fitted weights, so the GUI, `blackletter_cli monster evaluate`,
//! and MCP can never disagree. Export (`ctrl-s`) writes a valid
//! `5e-SRD-Monsters.json`-shaped row into the open campaign's
//! `corpus/` pack, where the wiki, `check --pack`, and MCP pick it
//! up for free.

use std::sync::Arc;

use blackletter_types::database::corpus::Corpus;
use blackletter_types::sheet::Score;
use blackletter_types::sheet::condition::ConditionKind;
use blackletter_types::sheet::damage::DamageType;
use blackletter_types::sheet::roll::Roll;
use blackletter_types::workshop::monster::{
    ActionKind, BalanceReport, BalanceWarning, DamageDefense, MonsterAction, MonsterSpec,
    MonsterTrait, TraitEffect,
};
use blackletter_types::workshop::{
    PartySnapshot, evaluate_monster, fitted_weights, spec_from_monster,
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Render, SharedString, Window,
    actions, div, prelude::*, uniform_list,
};

use crate::design;
use crate::field::{
    Field, FieldBackspace, FieldCancel, FieldDelete, FieldDeleteWordBack, FieldElement, FieldLeft,
    FieldOwner, FieldRight, FieldSubmit, field_keys,
};
use crate::picker::{PickKind, Picker, PickerOutcome};
use crate::theme;

mod edit;
mod export;
pub use export::*;
mod helpers;
pub use helpers::*;
pub use helpers::*;
pub use templates::*;
mod pickers;
mod render;
mod rows;
mod templates;
#[cfg(test)]
mod tests;

pub const MONSTER_CTX: &str = "MonsterWorkshop";
/// While a row's field is open, keys route here: it carries only the
/// field table, so printable characters (digits, j, t, x, /) reach
/// the text input instead of firing template/picker actions.
pub const MONSTER_EDIT_CTX: &str = "MonsterWorkshopEdit";

actions!(
    monster_workshop,
    [
        MonsterUp,
        MonsterDown,
        MonsterBumpUp,
        MonsterBumpDown,
        MonsterAddTrait,
        MonsterAddSkill,
        MonsterAddAction,
        MonsterDelete,
        MonsterClone,
        MonsterExport,
        MonsterTemplateBrute,
        MonsterTemplateSkirmisher,
        MonsterTemplateController,
        MonsterTemplateBoss,
        MonsterCellLeft,
        MonsterCellRight
    ]
);

#[must_use]
pub fn monster_workshop_keys() -> Vec<KeyBinding> {
    // The field table is bound in BOTH contexts: while a row is
    // open the view switches to MONSTER_EDIT_CTX, which carries ONLY
    // the field table — printable keys (digits, j, t, x, /) then
    // reach the text input instead of firing templates and pickers.
    let mut kb = field_keys(MONSTER_CTX);
    kb.extend(field_keys(MONSTER_EDIT_CTX));
    let ctx = Some(MONSTER_CTX);
    let edit_ctx = Some(MONSTER_EDIT_CTX);
    kb.extend([
        // h/l walk ability cells in both modes: while a cell field is
        // open, move_cell commits it and re-opens the next one.
        KeyBinding::new("h", MonsterCellLeft, edit_ctx),
        KeyBinding::new("l", MonsterCellRight, edit_ctx),
        KeyBinding::new("j", MonsterDown, ctx),
        KeyBinding::new("down", MonsterDown, ctx),
        KeyBinding::new("k", MonsterUp, ctx),
        KeyBinding::new("up", MonsterUp, ctx),
        KeyBinding::new("+", MonsterBumpUp, ctx),
        KeyBinding::new("=", MonsterBumpUp, ctx),
        KeyBinding::new("-", MonsterBumpDown, ctx),
        KeyBinding::new("t", MonsterAddTrait, ctx),
        KeyBinding::new("p", MonsterAddSkill, ctx),
        KeyBinding::new("a", MonsterAddAction, ctx),
        KeyBinding::new("x", MonsterDelete, ctx),
        KeyBinding::new("/", MonsterClone, ctx),
        KeyBinding::new("ctrl-s", MonsterExport, ctx),
        KeyBinding::new("h", MonsterCellLeft, ctx),
        KeyBinding::new("l", MonsterCellRight, ctx),
        KeyBinding::new("1", MonsterTemplateBrute, ctx),
        KeyBinding::new("2", MonsterTemplateSkirmisher, ctx),
        KeyBinding::new("3", MonsterTemplateController, ctx),
        KeyBinding::new("4", MonsterTemplateBoss, ctx),
    ]);
    kb
}

/// What the cursor row edits into. Each variant names one spec slot;
/// `apply_edit` parses the field text and writes it. Non-editable
/// rows (trait effect pills) carry `Readonly`.
#[derive(Debug, Clone, PartialEq)]
pub enum EditTarget {
    Readonly,
    Name,
    Size,
    Type,
    TargetCr,
    Ac,
    AcSource,
    HpDice,
    /// One ability score cell on the abilities row (the field holds
    /// only that number; the name and modifier are ghost text).
    Ability(usize),
    SpeedsRow,
    /// Defense list (0 resist, 1 immune, 2 vuln) at an index; a `None`
    /// index is the "+ add" row.
    Defense(usize, Option<usize>),
    ConditionImmunity(Option<usize>),
    SaveProf(Option<usize>),
    SkillProf(Option<usize>),
    Action(usize, ActionField),
    LegendaryActions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionField {
    Kind,
    ToHit,
    Damage,
    SaveDc,
    Recharge,
    Targets,
}

/// One rendered center-pane row.
#[derive(Clone)]
struct EditorRow {
    group: &'static str,
    /// True on the first row of a group: the group column prints its
    /// uppercase header once, not on every row.
    header: bool,
    label: String,
    value: String,
    target: EditTarget,
    /// A warn tint on the value (unpriced trait) — words carry the
    /// meaning, the tint pairs with it (design-language.md).
    flagged: bool,
    /// An empty-row add affordance: its value text is a faint hint,
    /// not data.
    hint: bool,
    /// Ghost text after the value (the defense add rows' example
    /// format). Kept out of `value` so the edit field opens empty,
    /// not pre-filled with the hint.
    ghost: String,
    /// True on a defense add row whose list is empty: the value chip
    /// reads "none" faintly before the ghost hint.
    empty: bool,
    /// An action sub-field: indented under its action header with a
    /// left rule (the disclosure-drawer primitive).
    sub: bool,
    /// Non-empty on the abilities row: six independently editable
    /// score cells (name and modifier are ghost text around them).
    ability_cells: Vec<(&'static str, i64)>,
}

pub struct MonsterWorkshopView {
    focus_handle: FocusHandle,
    corpus: Arc<Corpus>,
    spec: MonsterSpec,
    report: BalanceReport,
    party: PartySnapshot,
    weights: blackletter_types::workshop::BalanceWeights,
    sel: usize,
    editing: Option<usize>,
    /// On multi-cell rows (abilities), the cell the cursor sits on;
    /// h/l move it, enter edits just that cell.
    cell_sel: usize,
    field: Field,
    picker: Option<Entity<Picker>>,
    /// Where ctrl-s exports to (the open campaign root); None = no
    /// campaign, and export says so instead of guessing.
    campaign_root: Option<std::path::PathBuf>,
    status: SharedString,
    /// The view's own entity handle, set by the root right after
    /// creation; needed to hand `FieldElement` an `Entity<Self>`.
    entity: Option<Entity<Self>>,
    /// Modified blocks the author switched away from (PENDING rail).
    /// Saved to the config dir; a draft is dropped on export.
    drafts: Vec<MonsterSpec>,
    /// True when the open block changed since it was loaded.
    dirty: bool,
    list_scroll: gpui::UniformListScrollHandle,
    /// Where drafts persist (overridable in tests; the config dir in
    /// production).
    drafts_path: std::path::PathBuf,
}

impl MonsterWorkshopView {
    pub fn new(corpus: Arc<Corpus>, cx: &mut Context<Self>) -> Self {
        let spec = template("Brute", |_| false);
        let weights = fitted_weights();
        let report = evaluate_monster(&spec, &weights, &PartySnapshot::default());
        Self {
            focus_handle: cx.focus_handle(),
            corpus,
            spec,
            report,
            party: PartySnapshot::default(),
            weights,
            sel: 0,
            editing: None,
            cell_sel: 0,
            field: Field::new(""),
            picker: None,
            campaign_root: None,
            // The hotkey contract lives in the bottom tray (design-
            // language.md §2); the top status line is for transient
            // messages only, so it starts empty.
            status: SharedString::default(),
            entity: None,
            drafts: load_drafts(&crate::session::monster_drafts_path().unwrap_or_default()),
            dirty: false,
            list_scroll: gpui::UniformListScrollHandle::new(),
            drafts_path: crate::session::monster_drafts_path().unwrap_or_default(),
        }
    }

    /// Drafts the PENDING rail shows (tests read them through here).
    pub fn drafts(&self) -> &[MonsterSpec] {
        &self.drafts
    }

    pub fn set_entity(&mut self, entity: Entity<Self>) {
        self.entity = Some(entity);
    }

    /// Attach the live party (the open campaign's characters) for the
    /// matchup rail. Non-mutating: the snapshot copies numbers.
    pub fn set_party(&mut self, party: PartySnapshot, cx: &mut Context<Self>) {
        self.party = party;
        self.reevaluate(cx);
    }

    pub fn set_campaign_root(&mut self, root: Option<std::path::PathBuf>) {
        self.campaign_root = root;
    }

    pub fn spec(&self) -> &MonsterSpec {
        &self.spec
    }

    pub fn report(&self) -> &BalanceReport {
        &self.report
    }

    pub fn status(&self) -> &SharedString {
        &self.status
    }

    pub fn load_spec(&mut self, spec: MonsterSpec, cx: &mut Context<Self>) {
        self.stash_draft(cx);
        self.spec = spec;
        self.sel = 0;
        self.editing = None;
        self.dirty = false;
        self.reevaluate(cx);
    }

    /// Keep a modified block when switching away from it (plan: the
    /// PENDING list). Unmodified blocks are dropped, and a re-stash
    /// of the same index replaces the older copy.
    fn stash_draft(&mut self, _cx: &mut Context<Self>) {
        if !self.dirty {
            return;
        }
        self.drafts.retain(|d| d.index != self.spec.index);
        self.drafts.push(self.spec.clone());
        save_drafts(&self.drafts, &self.drafts_path);
    }

    /// Tests point drafts at a temp file so the run never touches the
    /// real config dir.
    pub fn set_drafts_path(&mut self, path: std::path::PathBuf) {
        self.drafts = load_drafts(&path);
        self.drafts_path = path;
    }

    fn say(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }

    /// The evaluator is pure and ~30 flops: run it inline on every
    /// edit, no background task, no cache invalidation dance.
    fn reevaluate(&mut self, cx: &mut Context<Self>) {
        self.report = evaluate_monster(&self.spec, &self.weights, &self.party);
        cx.notify();
    }
}
