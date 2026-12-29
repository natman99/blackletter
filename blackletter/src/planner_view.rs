//! Workshop Planner (workshop plan, Phase 1): the 1–20 spec rail, the
//! A/B branch diff, branch choice editing, and sheet assertions. The
//! character's `BuildSpec` (stored on the sheet, or reconstructed from
//! it) renders as a level-by-level rail; `f` forks the spec into an
//! ephemeral branch, `+`/`-` walk the branch's total level, `j`/`k`
//! move the rail cursor, and on the branch the cursor edits choices:
//! `a` opens an ability picker for the cursor level's ASI, `t` a feat
//! picker (swapping that level's ASI), `s` a subclass picker for the
//! cursor class entry.
//! `r` re-executes the branch on a BACKGROUND executor (the GUI thread
//! never builds) and the meaningful-changes diff lands side-by-side;
//! invalid edits surface as the validator's own error, naming valid
//! options. `c` commits the branch character to the sheet in one undo
//! snapshot; `d` discards it.
//!
//! Assertions (Phase 1 task 5): `x` pins the current sheet into the
//! `<sheet-stem>-expect.json` format next to the sheet file — the
//! SAME format the CLI suite and `ledger --expect` read (the engine's
//! `build::expect` module); `shift-x` clears it. The planner re-checks
//! the pins whenever the sheet loads and shows a green/red assertion
//! line, so any edit that breaks a pin turns the line red on return.
//!
//! Compute discipline (user ruling 2026-12-04): heavy math runs on the
//! background executor with a visible "computing" state; a superseded
//! recompute drops (cancels) the old task, and results are cached on
//! the entity — leaving the tab never orphans work, the entity
//! survives unrendered and the finished build is simply there on
//! return.

use crate::theme;
use blackletter_types::build::BuildSpec;
use blackletter_types::build::execute::execute_build;
use blackletter_types::database::corpus::Corpus;
use blackletter_types::sheet::Character;
use blackletter_types::sheet::diff::{Delta, diff_characters};
use gpui::{
    App, Context, FocusHandle, Focusable, KeyBinding, Render, SharedString, Window, actions, div,
    prelude::*,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const PLANNER_CTX: &str = "Planner";

actions!(
    planner,
    [
        PlannerFork,
        PlannerDiscard,
        PlannerCommit,
        PlannerRecompute,
        PlannerLevelUp,
        PlannerLevelDown,
        PlannerUp,
        PlannerDown,
        PlannerAsi,
        PlannerFeat,
        PlannerSubclass,
        PlannerPin,
        PlannerUnpin
    ]
);

#[must_use]
pub fn planner_keys() -> Vec<KeyBinding> {
    let ctx = Some(PLANNER_CTX);
    vec![
        KeyBinding::new("f", PlannerFork, ctx),
        KeyBinding::new("d", PlannerDiscard, ctx),
        KeyBinding::new("c", PlannerCommit, ctx),
        KeyBinding::new("r", PlannerRecompute, ctx),
        KeyBinding::new("+", PlannerLevelUp, ctx),
        KeyBinding::new("=", PlannerLevelUp, ctx),
        KeyBinding::new("-", PlannerLevelDown, ctx),
        KeyBinding::new("j", PlannerDown, ctx),
        KeyBinding::new("down", PlannerDown, ctx),
        KeyBinding::new("k", PlannerUp, ctx),
        KeyBinding::new("up", PlannerUp, ctx),
        KeyBinding::new("a", PlannerAsi, ctx),
        KeyBinding::new("t", PlannerFeat, ctx),
        KeyBinding::new("s", PlannerSubclass, ctx),
        KeyBinding::new("x", PlannerPin, ctx),
        KeyBinding::new("shift-x", PlannerUnpin, ctx),
    ]
}

type CommitFn = Box<dyn FnMut(Character, &mut Window, &mut App) + Send>;

pub struct PlannerView {
    focus_handle: FocusHandle,
    corpus: Arc<Corpus>,
    /// The live sheet character the planner was loaded from.
    base: Option<Character>,
    /// The base character's recipe (stored or reconstructed).
    spec: Option<BuildSpec>,
    /// True when `spec` was reconstructed from the sheet, not stored.
    reconstructed: bool,
    /// The ephemeral branch (forked spec).
    branch: Option<BuildSpec>,
    branch_char: Option<Character>,
    deltas: Vec<Delta>,
    /// Bumped on every branch mutation; an in-flight build carries the
    /// generation it started from and a finished result only lands if
    /// the generation still matches (a stale result never overwrites a
    /// newer branch's diff).
    branch_gen: u64,
    busy: bool,
    compute: Option<gpui::Task<()>>,
    status: SharedString,
    scroll: gpui::ScrollHandle,
    /// Rail cursor (index into the rendered rail rows).
    sel: usize,
    /// Assertion file for the loaded sheet (`<sheet-stem>-expect.json`
    /// beside the sheet file), and the current base-vs-pins mismatches.
    assert_path: Option<std::path::PathBuf>,
    assert_broken: Vec<String>,
    /// Cursor-edit picker (ASI target, feat, subclass). `a`/`t`/`s`
    /// open one; the choice lands on the cursor level (ruling
    /// 2026-12-13: pickers replace the old repeat-to-cycle keys, which
    /// were unusable once the corpus grew past a handful of rows).
    picker: Option<gpui::Entity<crate::picker::Picker>>,
    /// Hands the committed character back to the owner (the sheet,
    /// through one undo snapshot).
    on_commit: CommitFn,
}

mod diff;
mod edit;
mod helpers;
mod labels;
mod picks;
mod render;
#[cfg(test)]
mod tests;
use helpers::*;
use labels::*;

impl PlannerView {
    pub fn new(
        corpus: Arc<Corpus>,
        on_commit: impl FnMut(Character, &mut Window, &mut App) + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            corpus,
            base: None,
            spec: None,
            reconstructed: false,
            branch: None,
            branch_char: None,
            deltas: Vec::new(),
            branch_gen: 0,
            busy: false,
            compute: None,
            status: "open a sheet, then f to fork a branch".into(),
            scroll: gpui::ScrollHandle::new(),
            sel: 0,
            assert_path: None,
            assert_broken: Vec::new(),
            picker: None,
            on_commit: Box::new(on_commit),
        }
    }

    /// Load the planner from the live sheet character. Keeps an
    /// in-flight branch across re-entry: only the base refreshes, and
    /// only when the sheet character actually changed. `sheet_path`
    /// locates the assertion file (`<stem>-expect.json` beside it).
    pub fn load(
        &mut self,
        c: &Character,
        sheet_path: Option<&std::path::Path>,
        cx: &mut Context<Self>,
    ) {
        let same = self.base.as_ref().is_some_and(|b| {
            b.name == c.name && b.classes.total_level() == c.classes.total_level()
        });
        self.assert_path = sheet_path.map(|p| {
            p.with_file_name(format!(
                "{}-expect.json",
                p.file_stem().unwrap_or_default().to_string_lossy()
            ))
        });
        if same {
            self.base = Some(c.clone());
            self.recheck_assertions();
            cx.notify();
            return;
        }
        self.base = Some(c.clone());
        self.reconstructed = c.spec.is_none();
        self.spec = c
            .spec
            .clone()
            .or_else(|| blackletter_types::build::execute::spec_from_sheet(&self.corpus, c));
        self.status = match &self.spec {
            Some(_) if self.reconstructed => {
                "spec reconstructed from the sheet — treat the rebuild as a theory".into()
            }
            Some(_) => "spec loaded from the sheet".into(),
            None => "no spec for this sheet (identity missing?)".into(),
        };
        self.sel = 0;
        self.recheck_assertions();
        cx.notify();
    }
}
