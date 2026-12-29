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

    // ---- row model ----

    fn rows(&self) -> Vec<EditorRow> {
        let mut rows: Vec<EditorRow> = Vec::new();
        let s = &self.spec;
        // The group column prints its header once per block (the
        // Sheet's COINS/LEVEL pattern): a push into a new group gets
        // `header`, and a blank spacer row separates the blocks.
        let mut push = |group: &'static str,
                        label: String,
                        value: String,
                        target,
                        flagged,
                        hint,
                        sub,
                        ability_cells: Vec<(&'static str, i64)>| {
            let header = rows.last().is_none_or(|r| r.group != group);
            if header && !rows.is_empty() {
                rows.push(EditorRow {
                    group,
                    header: true,
                    label: String::new(),
                    value: String::new(),
                    target: EditTarget::Readonly,
                    flagged: false,
                    hint: false,
                    ghost: String::new(),
                    empty: false,
                    sub: false,
                    ability_cells: Vec::new(),
                });
            }
            rows.push(EditorRow {
                group,
                header,
                label,
                value,
                target,
                flagged,
                hint,
                ghost: String::new(),
                empty: false,
                sub,
                ability_cells,
            });
        };

        push(
            "IDENTITY",
            "name".into(),
            s.name.clone(),
            EditTarget::Name,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "IDENTITY",
            "size".into(),
            s.size.clone(),
            EditTarget::Size,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "IDENTITY",
            "type".into(),
            s.creature_type.clone(),
            EditTarget::Type,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "IDENTITY",
            "target CR".into(),
            fmt_cr(s.target_cr),
            EditTarget::TargetCr,
            false,
            false,
            false,
            Vec::new(),
        );

        // One row, six cells: each score edits on its own (enter on
        // a cell holds ONLY the number in the field); the stat name
        // and the derived modifier are ghost text outside the input.
        let cells: Vec<(&'static str, i64)> = [
            ("str", s.abilities.str.base),
            ("dex", s.abilities.dex.base),
            ("con", s.abilities.con.base),
            ("int", s.abilities.int.base),
            ("wis", s.abilities.wis.base),
            ("cha", s.abilities.cha.base),
        ]
        .into_iter()
        .collect();
        push(
            "STATS",
            "abilities".into(),
            String::new(),
            EditTarget::Readonly,
            false,
            false,
            false,
            cells,
        );

        push(
            "DEFENSES",
            "AC".into(),
            s.ac.to_string(),
            EditTarget::Ac,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "DEFENSES",
            "AC from".into(),
            s.ac_source.clone(),
            EditTarget::AcSource,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "DEFENSES",
            "HP dice".into(),
            dice_text(&s.hp_dice),
            EditTarget::HpDice,
            false,
            false,
            false,
            Vec::new(),
        );
        for (li, (list_name, list)) in [
            ("resist", &s.defenses.resistances),
            ("immune", &s.defenses.immunities),
            ("vuln", &s.defenses.vulnerabilities),
        ]
        .iter()
        .enumerate()
        {
            for (i, d) in list.iter().enumerate() {
                push(
                    "DEFENSES",
                    format!("{list_name} #{i}"),
                    defense_text(d),
                    EditTarget::Defense(li, Some(i)),
                    false,
                    false,
                    false,
                    Vec::new(),
                );
            }
            push(
                "DEFENSES",
                format!("+ {list_name}"),
                String::new(),
                EditTarget::Defense(li, None),
                false,
                true,
                false,
                Vec::new(),
            );
        }
        for (i, c) in s.defenses.condition_immunities.iter().enumerate() {
            push(
                "DEFENSES",
                format!("cond-imm #{i}"),
                condition_text(c),
                EditTarget::ConditionImmunity(Some(i)),
                false,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "DEFENSES",
            "+ cond-imm".into(),
            String::new(),
            EditTarget::ConditionImmunity(None),
            false,
            true,
            false,
            Vec::new(),
        );
        for (i, sv) in s.defenses.save_proficiencies.iter().enumerate() {
            push(
                "DEFENSES",
                format!("save #{i}"),
                format!("{sv:?}").to_lowercase(),
                EditTarget::SaveProf(Some(i)),
                false,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "DEFENSES",
            "+ save".into(),
            String::new(),
            EditTarget::SaveProf(None),
            false,
            true,
            false,
            Vec::new(),
        );
        for (i, sk) in s.defenses.skill_proficiencies.iter().enumerate() {
            push(
                "DEFENSES",
                format!("skill #{i}"),
                format!("{sk} {:+}", skill_bonus(s, sk)),
                EditTarget::SkillProf(Some(i)),
                false,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "DEFENSES",
            "+ skill (p)".into(),
            String::new(),
            EditTarget::SkillProf(None),
            false,
            true,
            false,
            Vec::new(),
        );

        // One row: walk always, the rest only when set (the printed
        // block's convention); editing the row re-reads all five.
        let mut parts = vec![format!("walk {}", s.speeds.walk.unwrap_or(0))];
        for (name, ft) in [
            ("climb", s.speeds.climb),
            ("swim", s.speeds.swim),
            ("fly", s.speeds.fly),
            ("burrow", s.speeds.burrow),
        ] {
            if let Some(ft) = ft {
                parts.push(format!("{name} {ft}"));
            }
        }
        push(
            "SPEED",
            "speeds".into(),
            parts.join("  "),
            EditTarget::SpeedsRow,
            false,
            false,
            false,
            Vec::new(),
        );

        for t in &s.traits {
            let pills: Vec<String> = t.effects.iter().map(effect_pill).collect();
            let flagged = t
                .effects
                .iter()
                .any(|e| matches!(e, TraitEffect::CustomProseOnly));
            push(
                "TRAITS",
                t.name.clone(),
                pills.join(" "),
                EditTarget::Readonly,
                flagged,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "TRAITS",
            "+ trait (t)".into(),
            String::new(),
            EditTarget::Readonly,
            false,
            true,
            false,
            Vec::new(),
        );

        for (i, a) in s.actions.iter().enumerate() {
            push(
                "ACTIONS",
                a.name.clone(),
                kind_label(a.kind).into(),
                EditTarget::Action(i, ActionField::Kind),
                false,
                false,
                false,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "to hit".into(),
                a.to_hit.map_or("-".into(), |v| v.to_string()),
                EditTarget::Action(i, ActionField::ToHit),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "damage".into(),
                a.damage.as_ref().map_or("-".into(), |d| dice_text(d)),
                EditTarget::Action(i, ActionField::Damage),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "save DC".into(),
                a.save.map_or("-".into(), |(ab, dc)| {
                    format!("{:?} {dc}", ab).to_lowercase()
                }),
                EditTarget::Action(i, ActionField::SaveDc),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "recharge".into(),
                a.recharge.map_or("-".into(), |r| r.to_string()),
                EditTarget::Action(i, ActionField::Recharge),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "targets".into(),
                a.targets_assumed.to_string(),
                EditTarget::Action(i, ActionField::Targets),
                false,
                false,
                true,
                Vec::new(),
            );
        }
        push(
            "ACTIONS",
            "+ action (a)".into(),
            String::new(),
            EditTarget::Readonly,
            false,
            true,
            false,
            Vec::new(),
        );

        push(
            "LEGENDARY",
            "actions".into(),
            s.legendary_actions.to_string(),
            EditTarget::LegendaryActions,
            false,
            false,
            false,
            Vec::new(),
        );

        // The defense add rows carry their example format as ghost
        // text (kept out of `value` so the edit field opens empty),
        // and an empty list reads "none" faintly before the ghost.
        for row in &mut rows {
            match row.target {
                EditTarget::Defense(li, None) => {
                    row.ghost = "poison / fire / bps".into();
                    row.empty = match li {
                        0 => s.defenses.resistances.is_empty(),
                        1 => s.defenses.immunities.is_empty(),
                        _ => s.defenses.vulnerabilities.is_empty(),
                    };
                }
                EditTarget::ConditionImmunity(None) => {
                    row.ghost = "stunned / charmed / paralyzed".into();
                    row.empty = s.defenses.condition_immunities.is_empty();
                }
                EditTarget::SaveProf(None) => {
                    row.ghost = "str dex con int wis cha".into();
                    row.empty = s.defenses.save_proficiencies.is_empty();
                }
                _ => {}
            }
        }
        rows
    }

    /// A fresh template block with a name that doesn't collide with
    /// the open block or a pending draft.
    fn new_template(&self, name: &'static str) -> MonsterSpec {
        template(name, |candidate| {
            self.spec.name == candidate
                || self.spec.index == candidate
                || self
                    .drafts
                    .iter()
                    .any(|d| d.name == candidate || d.index == candidate)
        })
    }

    fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let n = self.rows().len().max(1);
        self.sel = (self.sel as isize + delta).rem_euclid(n as isize) as usize;
        self.cell_sel = 0;
        // Keep the cursor in view (the wiki's reveal pattern).
        self.list_scroll
            .scroll_to_item(self.sel, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    fn start_edit(&mut self) {
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        if !row.ability_cells.is_empty() {
            // Only the score number goes into the field; the name and
            // modifier are ghost text around it.
            let cell = self.cell_sel.min(row.ability_cells.len() - 1);
            self.editing = Some(self.sel);
            self.field = Field::new(&row.ability_cells[cell].1.to_string());
            // Pre-select like every other field in the app: the
            // first keystroke replaces the old score.
            self.field.select_all();
            return;
        }
        if row.target != EditTarget::Readonly {
            self.editing = Some(self.sel);
            self.field = Field::new(&row.value);
            self.field.select_all();
        }
    }

    /// h/l: move the cell cursor across a multi-cell row. If a cell
    /// field is open, its value is committed and the NEXT cell opens
    /// in the same keystroke — walk the row without leaving it.
    fn move_cell(&mut self, delta: isize, cx: &mut Context<Self>) {
        let was_editing = self.editing == Some(self.sel);
        self.commit_edit(cx);
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        if row.ability_cells.is_empty() {
            return;
        }
        self.cell_sel =
            (self.cell_sel as isize + delta).rem_euclid(row.ability_cells.len() as isize) as usize;
        if was_editing {
            let cell = self.cell_sel.min(row.ability_cells.len() - 1);
            self.editing = Some(self.sel);
            self.field = Field::new(&row.ability_cells[cell].1.to_string());
            self.field.select_all();
        }
        cx.notify();
    }

    /// Write the field back into the spec through the row's target.
    /// A parse failure says so in the status line and leaves the spec
    /// untouched — the editor never eats a block on a typo.
    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.editing.take() else {
            return;
        };
        let rows = self.rows();
        let Some(row) = rows.get(idx) else {
            return;
        };
        let target = if row.ability_cells.is_empty() {
            row.target.clone()
        } else {
            EditTarget::Ability(self.cell_sel.min(row.ability_cells.len() - 1))
        };
        let text = self.field.text().trim().to_string();
        if !self.apply_edit(&target, &text, cx) {
            self.say(format!("not understood: {text}"), cx);
        }
    }

    fn apply_edit(&mut self, target: &EditTarget, text: &str, cx: &mut Context<Self>) -> bool {
        let s = &mut self.spec;
        let changed = match target {
            EditTarget::Readonly => return true,
            EditTarget::Name => {
                if text.is_empty() {
                    return false;
                }
                s.name = text.to_string();
                true
            }
            EditTarget::Size => {
                s.size = text.to_string();
                true
            }
            EditTarget::Type => {
                s.creature_type = text.to_string();
                true
            }
            EditTarget::TargetCr => match text.parse::<f32>() {
                Ok(v) if (0.0..=30.0).contains(&v) => {
                    s.target_cr = v;
                    true
                }
                _ => false,
            },
            EditTarget::Ac => match text.parse::<u8>() {
                Ok(v) if (1..=40).contains(&v) => {
                    s.ac = v;
                    true
                }
                _ => false,
            },
            EditTarget::AcSource => {
                s.ac_source = text.to_string();
                true
            }
            EditTarget::HpDice => match text.parse::<Roll>() {
                Ok(r) => {
                    s.hp_dice = r;
                    true
                }
                Err(_) => false,
            },
            EditTarget::SpeedsRow => {
                // "walk 30 climb 20 fly 60" (unlisted modes clear).
                let mut got = false;
                let mut speeds = blackletter_types::workshop::monster::Speeds {
                    walk: None,
                    climb: None,
                    swim: None,
                    fly: None,
                    burrow: None,
                    hover: s.speeds.hover,
                };
                let mut words = text.split_whitespace().peekable();
                while let Some(mode) = words.next() {
                    let ft = match words.peek() {
                        Some(w) => w.parse::<i64>().ok(),
                        None => None,
                    };
                    let Some(ft) = ft.filter(|v| *v >= 0) else {
                        return false;
                    };
                    words.next();
                    match mode.to_lowercase().as_str() {
                        "walk" => speeds.walk = Some(ft),
                        "climb" => speeds.climb = Some(ft),
                        "swim" => speeds.swim = Some(ft),
                        "fly" => speeds.fly = Some(ft),
                        "burrow" => speeds.burrow = Some(ft),
                        _ => return false,
                    }
                    got = true;
                }
                if got {
                    s.speeds = speeds;
                }
                got
            }
            EditTarget::Ability(i) => match text.trim().parse::<i64>() {
                Ok(v @ 1..=30) => {
                    let sc = match i {
                        0 => &mut s.abilities.str,
                        1 => &mut s.abilities.dex,
                        2 => &mut s.abilities.con,
                        3 => &mut s.abilities.int,
                        4 => &mut s.abilities.wis,
                        _ => &mut s.abilities.cha,
                    };
                    sc.base = v;
                    true
                }
                _ => false,
            },
            EditTarget::Defense(li, idx) => {
                let Some(d) = DamageDefense::parse_srd(text) else {
                    return false;
                };
                let list = match li {
                    0 => &mut s.defenses.resistances,
                    1 => &mut s.defenses.immunities,
                    _ => &mut s.defenses.vulnerabilities,
                };
                match idx {
                    Some(i) if *i < list.len() => list[*i] = d,
                    _ => list.push(d),
                }
                true
            }
            EditTarget::ConditionImmunity(idx) => {
                let c = condition_from_word(text);
                match idx {
                    Some(i) if *i < s.defenses.condition_immunities.len() => {
                        s.defenses.condition_immunities[*i] = c
                    }
                    _ => s.defenses.condition_immunities.push(c),
                }
                true
            }
            EditTarget::SaveProf(idx) => {
                let Some(sc) = score_from_word(text) else {
                    return false;
                };
                match idx {
                    Some(i) if *i < s.defenses.save_proficiencies.len() => {
                        s.defenses.save_proficiencies[*i] = sc
                    }
                    _ => s.defenses.save_proficiencies.push(sc),
                }
                true
            }
            EditTarget::SkillProf(idx) => {
                let name = skill_title(text);
                if name.is_empty() {
                    return false;
                }
                match idx {
                    Some(i) if *i < s.defenses.skill_proficiencies.len() => {
                        s.defenses.skill_proficiencies[*i] = name
                    }
                    _ => s.defenses.skill_proficiencies.push(name),
                }
                true
            }
            EditTarget::Action(i, field) => {
                let Some(a) = s.actions.get_mut(*i) else {
                    return false;
                };
                match field {
                    ActionField::Kind => {
                        let Some(k) = kind_from_word(text) else {
                            return false;
                        };
                        a.kind = k;
                    }
                    ActionField::ToHit => {
                        if text == "-" || text.is_empty() {
                            a.to_hit = None;
                        } else {
                            match text.parse::<i8>() {
                                Ok(v) => a.to_hit = Some(v),
                                Err(_) => return false,
                            }
                        }
                    }
                    ActionField::Damage => {
                        if text == "-" || text.is_empty() {
                            a.damage = None;
                        } else {
                            match text.parse::<Roll>() {
                                Ok(r) => a.damage = Some(r),
                                Err(_) => return false,
                            }
                        }
                    }
                    ActionField::SaveDc => {
                        if text == "-" || text.is_empty() {
                            a.save = None;
                        } else {
                            let mut parts = text.split_whitespace();
                            let ab = score_from_word(parts.next().unwrap_or(""));
                            let dc = parts.next().and_then(|d| d.parse::<u8>().ok());
                            match (ab, dc) {
                                (Some(ab), Some(dc)) => a.save = Some((ab, dc)),
                                _ => return false,
                            }
                        }
                    }
                    ActionField::Recharge => {
                        if text == "-" || text.is_empty() {
                            a.recharge = None;
                        } else {
                            match text.parse::<u8>() {
                                Ok(v @ 2..=6) => a.recharge = Some(v),
                                _ => return false,
                            }
                        }
                    }
                    ActionField::Targets => match text.parse::<f32>() {
                        Ok(v) if (1.0..=8.0).contains(&v) => a.targets_assumed = v,
                        _ => return false,
                    },
                }
                true
            }
            EditTarget::LegendaryActions => match text.parse::<u8>() {
                Ok(v @ 0..=5) => {
                    s.legendary_actions = v;
                    true
                }
                _ => false,
            },
        };
        if changed {
            self.dirty = true;
            self.reevaluate(cx);
        }
        changed
    }

    /// `+/-` on a numeric row: bump the value without opening the
    /// field (the mockup's stepper behavior).
    fn bump(&mut self, delta: i64, cx: &mut Context<Self>) {
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        let target = row.target.clone();
        let text = row.value.clone();
        if !row.ability_cells.is_empty() {
            // +/- bumps the cell under the cursor.
            let i = self.cell_sel.min(row.ability_cells.len() - 1);
            let cur = row.ability_cells[i].1;
            let new = (cur + delta).clamp(1, 30).to_string();
            self.apply_edit(&EditTarget::Ability(i), &new, cx);
            return;
        }
        let bumped = match &target {
            EditTarget::TargetCr => text
                .parse::<f32>()
                .ok()
                .map(|v| fmt_cr((v + delta as f32 * 0.5).clamp(0.0, 30.0))),
            EditTarget::Ac => text
                .parse::<u8>()
                .ok()
                .map(|v| (i64::from(v) + delta).clamp(1, 40).to_string()),
            EditTarget::SpeedsRow => {
                // +/- bumps the walk speed (the others stay).
                let mut out: Vec<String> = Vec::new();
                let mut words = text.split_whitespace().peekable();
                while let Some(mode) = words.next() {
                    if let Some(Ok(ft)) = words.peek().map(|w| w.parse::<i64>()) {
                        words.next();
                        let ft = if mode == "walk" {
                            (ft + delta * 5).max(0)
                        } else {
                            ft
                        };
                        out.push(format!("{mode} {ft}"));
                    }
                }
                (!out.is_empty()).then(|| out.join(" "))
            }
            EditTarget::Action(i, ActionField::ToHit) => self
                .spec
                .actions
                .get(*i)
                .and_then(|a| a.to_hit)
                .map(|v| (i64::from(v) + delta).clamp(-10, 30).to_string()),
            EditTarget::Action(i, ActionField::Recharge) => self
                .spec
                .actions
                .get(*i)
                .and_then(|a| a.recharge)
                .map(|v| (i64::from(v) + delta).clamp(2, 6).to_string()),
            EditTarget::LegendaryActions => text
                .parse::<u8>()
                .ok()
                .map(|v| (i64::from(v) + delta).clamp(0, 5).to_string()),
            _ => None,
        };
        if let Some(new_text) = bumped {
            self.apply_edit(&target, &new_text, cx);
        }
    }

    fn delete_row(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        let removed = match row.target.clone() {
            EditTarget::Defense(li, Some(i)) => match li {
                0 if i < self.spec.defenses.resistances.len() => {
                    self.spec.defenses.resistances.remove(i);
                    true
                }
                1 if i < self.spec.defenses.immunities.len() => {
                    self.spec.defenses.immunities.remove(i);
                    true
                }
                2 if i < self.spec.defenses.vulnerabilities.len() => {
                    self.spec.defenses.vulnerabilities.remove(i);
                    true
                }
                _ => false,
            },
            EditTarget::ConditionImmunity(Some(i))
                if i < self.spec.defenses.condition_immunities.len() =>
            {
                self.spec.defenses.condition_immunities.remove(i);
                true
            }
            EditTarget::SaveProf(Some(i)) if i < self.spec.defenses.save_proficiencies.len() => {
                self.spec.defenses.save_proficiencies.remove(i);
                true
            }
            EditTarget::SkillProf(Some(i)) if i < self.spec.defenses.skill_proficiencies.len() => {
                self.spec.defenses.skill_proficiencies.remove(i);
                true
            }
            EditTarget::Action(i, _) if i < self.spec.actions.len() => {
                self.spec.actions.remove(i);
                true
            }
            _ => false,
        };
        if removed && self.sel > 0 {
            self.sel -= 1;
        }
        if removed {
            self.dirty = true;
            self.reevaluate(cx);
        }
    }

    // ---- pickers (the planner's weak-handle pattern: the callback
    // holds a downgrade, never the view itself) ----

    fn show_picker(&mut self, picker: Entity<Picker>, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.say("type to filter · j/k move · enter picks · esc closes", cx);
        cx.notify();
    }

    /// Focus the view *before* the closing picker entity is released
    /// (the wizard's picker-close finding: gpui clears window focus
    /// when the focused entity is dropped, and the drop lands after
    /// the update frame).
    fn on_picker_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.picker = None;
        // The picker's hint line belongs to the picker: once it is
        // gone, the status line goes back to empty (the hotkey
        // contract lives in the bottom tray, not up here).
        self.status = SharedString::default();
        cx.notify();
    }

    fn add_trait_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String, String)> =
            blackletter_types::workshop::from_srd::known_traits()
                .into_iter()
                .map(|(name, desc, effects)| {
                    (
                        name.to_string(),
                        name.to_string(),
                        format!(
                            "{desc}  [{}]",
                            effects
                                .iter()
                                .map(effect_pill)
                                .collect::<Vec<_>>()
                                .join(" ")
                        ),
                    )
                })
                .collect();
        let view = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Trait,
                rows,
                move |outcome, window, cx| match outcome {
                    PickerOutcome::Chosen(name) => {
                        view.update(cx, |v, cx| v.apply_trait_choice(&name, cx))
                            .ok();
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                    PickerOutcome::Cancelled => {
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    fn apply_trait_choice(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some((_, _, effects)) = blackletter_types::workshop::from_srd::known_traits()
            .into_iter()
            .find(|(n, _, _)| *n == name)
        {
            self.spec.traits.push(MonsterTrait {
                name: name.to_string(),
                desc: String::new(),
                effects,
            });
            self.dirty = true;
            self.say(format!("added trait {name}"), cx);
            self.reevaluate(cx);
        }
    }

    fn skill_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String, String)> = SKILLS
            .iter()
            .map(|sk| {
                (
                    sk.to_string(),
                    sk.to_string(),
                    format!("+{} at the current scores", skill_bonus(&self.spec, sk)),
                )
            })
            .collect();
        let view = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Feature,
                rows,
                move |outcome, window, cx| match outcome {
                    PickerOutcome::Chosen(name) => {
                        view.update(cx, |v, cx| v.apply_skill_choice(&name, cx))
                            .ok();
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                    PickerOutcome::Cancelled => {
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    fn apply_skill_choice(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = skill_title(name);
        if !self.spec.defenses.skill_proficiencies.contains(&name) {
            self.spec.defenses.skill_proficiencies.push(name.clone());
            self.dirty = true;
            self.say(format!("added skill proficiency {name}"), cx);
            self.reevaluate(cx);
        }
    }

    fn add_action(&mut self, cx: &mut Context<Self>) {
        self.spec.actions.push(MonsterAction {
            name: "New Attack".into(),
            kind: ActionKind::MeleeAttack,
            to_hit: Some(3),
            save: None,
            damage: "1d8+2".parse().ok(),
            damage_type: Some(DamageType::Slashing),
            recharge: None,
            targets_assumed: 1.0,
            rider: None,
            components: Vec::new(),
        });
        self.dirty = true;
        self.reevaluate(cx);
    }

    fn clone_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String, String)> = self
            .corpus
            .monsters
            .iter()
            .map(|m| {
                (
                    m.index.clone(),
                    m.name.clone(),
                    format!(
                        "CR {} · {} hp · AC {}",
                        fmt_cr(m.challenge_rating as f32),
                        m.hit_points,
                        m.armor_class.iter().map(|a| a.value).max().unwrap_or(10)
                    ),
                )
            })
            .collect();
        let view = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Character,
                rows,
                move |outcome, window, cx| match outcome {
                    PickerOutcome::Chosen(index) => {
                        view.update(cx, |v, cx| v.apply_clone(&index, cx)).ok();
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                    PickerOutcome::Cancelled => {
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    fn apply_clone(&mut self, index: &str, cx: &mut Context<Self>) {
        if let Some(m) = self.corpus.monster(index) {
            let spec = spec_from_monster(m);
            self.say(format!("cloned {} from the SRD", spec.name), cx);
            self.load_spec(spec, cx);
        }
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.campaign_root.clone() else {
            self.say("no campaign open — export needs a campaign folder", cx);
            return;
        };
        let dir = crate::session::campaign_corpus_dir(&root);
        let path = dir.join("5e-SRD-Monsters.json");
        let row = workshop_export_row(&self.spec);
        let result = (|| -> anyhow::Result<()> {
            std::fs::create_dir_all(&dir)?;
            let mut rows: Vec<serde_json::Value> = match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e.into()),
            };
            let index = row["index"].as_str().unwrap_or("").to_string();
            rows.retain(|r| r.get("index").and_then(|i| i.as_str()) != Some(&index));
            rows.push(row);
            rows.sort_by_key(|r| {
                r.get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string()
            });
            std::fs::write(&path, serde_json::to_string_pretty(&rows)?)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                // An exported block is no longer pending.
                self.drafts.retain(|d| d.index != self.spec.index);
                save_drafts(&self.drafts, &self.drafts_path);
                self.say(
                    format!("exported {} to {}", self.spec.name, path.display()),
                    cx,
                )
            }
            Err(e) => self.say(format!("export failed: {e}"), cx),
        }
    }
}

// ---- display helpers ----

/// The printed save bonus: ability modifier + the CR's proficiency
/// bonus (the SRD's convention; derived, never stored).
fn save_bonus(spec: &MonsterSpec, sc: Score) -> i64 {
    let base = match sc {
        Score::Str => spec.abilities.str.base,
        Score::Dex => spec.abilities.dex.base,
        Score::Con => spec.abilities.con.base,
        Score::Int => spec.abilities.int.base,
        Score::Wis => spec.abilities.wis.base,
        Score::Cha => spec.abilities.cha.base,
    };
    (base - 10).div_euclid(2) + i64::from(MonsterSpec::proficiency_for_cr(spec.target_cr))
}

/// The printed skill bonus: the ability modifier most associated
/// with the skill + the CR's proficiency bonus.
fn skill_bonus(spec: &MonsterSpec, skill: &str) -> i64 {
    let sc = match skill.to_lowercase().as_str() {
        "athletics" => Score::Str,
        "acrobatics" | "sleight of hand" | "stealth" => Score::Dex,
        "arcana" | "history" | "investigation" | "nature" | "religion" => Score::Int,
        "animal handling" | "insight" | "medicine" | "perception" | "survival" => Score::Wis,
        "deception" | "intimidation" | "performance" | "persuasion" => Score::Cha,
        _ => Score::Wis,
    };
    let base = match sc {
        Score::Str => spec.abilities.str.base,
        Score::Dex => spec.abilities.dex.base,
        Score::Con => spec.abilities.con.base,
        Score::Int => spec.abilities.int.base,
        Score::Wis => spec.abilities.wis.base,
        Score::Cha => spec.abilities.cha.base,
    };
    (base - 10).div_euclid(2) + i64::from(MonsterSpec::proficiency_for_cr(spec.target_cr))
}

/// "perception" / "PERCEPTION" / "animal handling" -> "Animal Handling".
fn skill_title(text: &str) -> String {
    text.trim()
        .split([' ', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The 18 SRD skills, for the `p` picker.
const SKILLS: [&str; 18] = [
    "Acrobatics",
    "Animal Handling",
    "Arcana",
    "Athletics",
    "Deception",
    "History",
    "Insight",
    "Intimidation",
    "Investigation",
    "Medicine",
    "Nature",
    "Perception",
    "Performance",
    "Persuasion",
    "Religion",
    "Sleight of Hand",
    "Stealth",
    "Survival",
];

fn load_drafts(path: &std::path::Path) -> Vec<MonsterSpec> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_drafts(drafts: &[MonsterSpec], path: &std::path::Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(drafts) {
        let _ = std::fs::write(path, text);
    }
}

/// HP displays round (27.5 -> 28), consistently in the header, the
/// telemetry rail, and the band pills — truncation made the header
/// and the warnings disagree.
fn hp_display(hp: f32) -> String {
    format!("{}", (hp + 0.5) as i64)
}

fn fmt_cr(cr: f32) -> String {
    if cr == cr.trunc() {
        format!("{}", cr as i64)
    } else {
        format!("{cr:.1}")
    }
}

fn dice_text(roll: &Roll) -> String {
    // Display prints "6d10 + 12"; the ledger shows the compact form.
    roll.to_string().trim().replace(' ', "")
}

fn defense_text(d: &DamageDefense) -> String {
    match d {
        DamageDefense::NonmagicalBps => "bludgeoning/piercing/slashing (nonmagical)".into(),
        DamageDefense::NonmagicalBpsUnsilvered => {
            "bludgeoning/piercing/slashing (nonmagical, non-silvered)".into()
        }
        DamageDefense::NonmagicalBpsUnadamantine => {
            "bludgeoning/piercing/slashing (nonmagical, non-adamantine)".into()
        }
        DamageDefense::DamageFromSpells => "damage from spells".into(),
        DamageDefense::Type(t) => format!("{t:?}").to_lowercase(),
    }
}

fn condition_text(c: &ConditionKind) -> String {
    match c {
        ConditionKind::Custom(s) => s.clone(),
        other => format!("{other:?}").to_lowercase(),
    }
}

fn condition_from_word(text: &str) -> ConditionKind {
    let w = text.to_lowercase();
    match w.as_str() {
        "blinded" => ConditionKind::Blinded,
        "charmed" => ConditionKind::Charmed,
        "deafened" => ConditionKind::Deafened,
        "exhaustion" | "exhausted" => ConditionKind::Exhaustion,
        "frightened" => ConditionKind::Frightened,
        "grappled" => ConditionKind::Grappled,
        "incapacitated" => ConditionKind::Incapacitated,
        "invisible" => ConditionKind::Invisible,
        "paralyzed" => ConditionKind::Paralyzed,
        "petrified" => ConditionKind::Petrified,
        "poisoned" => ConditionKind::Poisoned,
        "prone" => ConditionKind::Prone,
        "restrained" => ConditionKind::Restrained,
        "stunned" => ConditionKind::Stunned,
        "unconscious" => ConditionKind::Unconscious,
        _ => ConditionKind::Custom(w),
    }
}

fn score_from_word(text: &str) -> Option<Score> {
    match text.to_lowercase().as_str() {
        "str" | "strength" => Some(Score::Str),
        "dex" | "dexterity" => Some(Score::Dex),
        "con" | "constitution" => Some(Score::Con),
        "int" | "intelligence" => Some(Score::Int),
        "wis" | "wisdom" => Some(Score::Wis),
        "cha" | "charisma" => Some(Score::Cha),
        _ => None,
    }
}

fn kind_from_word(text: &str) -> Option<ActionKind> {
    match text.to_lowercase().as_str() {
        "melee" | "meleeattack" | "melee attack" => Some(ActionKind::MeleeAttack),
        "ranged" | "rangedattack" | "ranged attack" => Some(ActionKind::RangedAttack),
        "save" | "saveaoe" | "save aoe" => Some(ActionKind::SaveAoe),
        "multiattack" => Some(ActionKind::Multiattack),
        "control" => Some(ActionKind::Control),
        _ => None,
    }
}

fn kind_label(k: ActionKind) -> &'static str {
    match k {
        ActionKind::MeleeAttack => "melee",
        ActionKind::RangedAttack => "ranged",
        ActionKind::SaveAoe => "save aoe",
        ActionKind::Multiattack => "multiattack",
        ActionKind::Control => "control",
    }
}

fn effect_pill(e: &TraitEffect) -> String {
    match e {
        TraitEffect::AdvantageOnAttacks => "adv-on-attacks".into(),
        TraitEffect::EffectiveAcBonus(b) => format!("eff AC {b:+}"),
        TraitEffect::MagicResistance => "magic-resist".into(),
        TraitEffect::LegendaryResistance(n) => format!("leg-res x{n}"),
        TraitEffect::Regeneration { hp_per_round, .. } => format!("regen {hp_per_round}/rd"),
        TraitEffect::DeathBurst { dice, .. } => format!("death burst {}", dice_text(dice)),
        TraitEffect::Flight => "flight".into(),
        TraitEffect::Burrow => "burrow".into(),
        TraitEffect::Swim => "swim".into(),
        TraitEffect::HardControlRider => "hard rider".into(),
        TraitEffect::CustomProseOnly => "UNPRICED".into(),
    }
}

/// Quick-start templates (the mockup's left rail). Each is a legal
/// block the author mutates; the numbers are starting points, not
/// claims — the telemetry rail grades them immediately.
/// A fresh block from a template archetype. If the name is taken by
/// the open block or a pending draft, the next number is appended
/// ("Brute", "Brute 2", "Brute 3").
#[must_use]
pub fn template(name: &str, taken: impl Fn(&str) -> bool) -> MonsterSpec {
    let mut n = 1;
    let (name, index) = loop {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let candidate_name = format!("{name}{suffix}");
        let candidate_index = format!(
            "workshop-{}{}",
            name.to_lowercase(),
            if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            }
        );
        if !taken(&candidate_name) && !taken(&candidate_index) {
            break (candidate_name, candidate_index);
        }
        n += 1;
    };
    template_named(name, index)
}

fn template_named(name: String, index: String) -> MonsterSpec {
    let archetype = name.clone();
    use blackletter_types::sheet::ability_score::AbilityScore;
    let mut spec = MonsterSpec {
        index,
        name,
        target_cr: 3.0,
        size: "Medium".into(),
        creature_type: "beast".into(),
        abilities: blackletter_types::sheet::AbilityScores {
            str: AbilityScore::new(16, 0),
            dex: AbilityScore::new(12, 0),
            con: AbilityScore::new(14, 0),
            int: AbilityScore::new(6, 0),
            wis: AbilityScore::new(10, 0),
            cha: AbilityScore::new(8, 0),
        },
        ac: 15,
        ac_source: "natural armor".into(),
        hp_dice: "10d10+30".parse().unwrap_or_default(),
        speeds: blackletter_types::workshop::monster::Speeds {
            walk: Some(30),
            climb: None,
            swim: None,
            fly: None,
            burrow: None,
            hover: false,
        },
        defenses: blackletter_types::workshop::monster::DefenseProfile::default(),
        traits: Vec::new(),
        actions: vec![MonsterAction {
            name: "Claw".into(),
            kind: ActionKind::MeleeAttack,
            to_hit: Some(7),
            save: None,
            damage: "2d10+5".parse().ok(),
            damage_type: Some(DamageType::Slashing),
            recharge: None,
            targets_assumed: 1.0,
            rider: None,
            components: Vec::new(),
        }],
        legendary_actions: 0,
    };
    match archetype.as_str() {
        "Skirmisher" => {
            spec.target_cr = 2.0;
            spec.ac = 15;
            spec.abilities.dex.base = 16;
            spec.abilities.str.base = 12;
            spec.hp_dice = "9d8+18".parse().unwrap_or_default();
            spec.speeds.walk = Some(40);
            spec.actions[0].to_hit = Some(6);
            spec.actions[0].damage = "1d8+4".parse().ok();
            spec.traits.push(MonsterTrait {
                name: "Nimble Escape".into(),
                desc: String::new(),
                effects: vec![TraitEffect::EffectiveAcBonus(2.0)],
            });
        }
        "Controller" => {
            spec.target_cr = 4.0;
            spec.abilities.con.base = 18;
            spec.abilities.cha.base = 18;
            spec.abilities.str.base = 12;
            spec.hp_dice = "13d8+39".parse().unwrap_or_default();
            spec.ac = 15;
            spec.traits.push(MonsterTrait {
                name: "Magic Resistance".into(),
                desc: String::new(),
                effects: vec![TraitEffect::MagicResistance],
            });
            spec.actions.push(MonsterAction {
                name: "Command Pulse".into(),
                kind: ActionKind::SaveAoe,
                to_hit: None,
                save: Some((Score::Wis, 15)),
                damage: "6d6".parse().ok(),
                damage_type: Some(DamageType::Psychic),
                recharge: None,
                targets_assumed: 2.0,
                rider: Some(ConditionKind::Frightened),
                components: Vec::new(),
            });
        }
        "Boss" => {
            spec.target_cr = 8.0;
            spec.size = "Large".into();
            spec.ac = 17;
            spec.abilities.str.base = 20;
            spec.abilities.con.base = 20;
            spec.hp_dice = "24d12+72".parse().unwrap_or_default();
            spec.legendary_actions = 3;
            spec.defenses.save_proficiencies = vec![Score::Str, Score::Con];
            spec.traits.push(MonsterTrait {
                name: "Legendary Resistance".into(),
                desc: String::new(),
                effects: vec![TraitEffect::LegendaryResistance(3)],
            });
        }
        _ => {} // Brute is the base shape.
    }
    spec
}

/// The spec as a `5e-SRD-Monsters.json`-shaped row (plan Phase 5):
/// the subset the importer round-trips. The campaign `corpus/` merge
/// upserts by index, so re-exporting the same monster replaces it.
#[must_use]
pub fn workshop_export_row(spec: &MonsterSpec) -> serde_json::Value {
    fn defense_line(list: &[DamageDefense]) -> Vec<String> {
        list.iter().map(defense_text).collect()
    }
    let d = &spec.defenses;
    let dice = |r: &Roll| r.to_string().trim().replace(' ', "");
    let mut speeds = serde_json::Map::new();
    speeds.insert(
        "walk".into(),
        serde_json::json!(format!("{} ft.", spec.speeds.walk.unwrap_or(0))),
    );
    for (key, ft) in [
        ("climb", spec.speeds.climb),
        ("swim", spec.speeds.swim),
        ("fly", spec.speeds.fly),
        ("burrow", spec.speeds.burrow),
    ] {
        if let Some(ft) = ft {
            speeds.insert(key.into(), serde_json::json!(format!("{ft} ft.")));
        }
    }
    serde_json::json!({
        "index": spec.index,
        "name": spec.name,
        "size": spec.size,
        "type": spec.creature_type,
        "subtype": "",
        "alignment": "",
        // SRD armor_class.type is a category ("natural armor",
        // "armor", "unarmored"); the author's free text goes in desc,
        // otherwise a multi-word source wraps the trait rows below it.
        "armor_class": [{"type": "natural armor", "value": spec.ac, "desc": spec.ac_source.clone()}],
        "hit_points": spec.average_hp().round() as i64,
        "hit_dice": dice(&spec.hp_dice),
        "hit_points_roll": dice(&spec.hp_dice),
        "speed": serde_json::Value::Object(speeds),
        "strength": spec.abilities.str.base,
        "dexterity": spec.abilities.dex.base,
        "constitution": spec.abilities.con.base,
        "intelligence": spec.abilities.int.base,
        "wisdom": spec.abilities.wis.base,
        "charisma": spec.abilities.cha.base,
        "proficiencies": d
            .save_proficiencies
            .iter()
            .map(|sc| {
                serde_json::json!({"value": save_bonus(spec, *sc), "proficiency": {
                    "index": format!("saving-throw-{}", format!("{sc:?}").to_lowercase()),
                    "name": format!("Saving Throw: {sc:?}"),
                    "url": "",
                }})
            })
            .chain(d.skill_proficiencies.iter().map(|sk| {
                serde_json::json!({"value": skill_bonus(spec, sk), "proficiency": {
                    "index": format!("skill-{}", sk.to_lowercase().replace(' ', "-")),
                    "name": format!("Skill: {sk}"),
                    "url": "",
                }})
            }))
            .collect::<Vec<_>>(),
        "challenge_rating": spec.target_cr,
        "proficiency_bonus": 2 + (spec.target_cr / 4.0) as i64,
        "damage_resistances": defense_line(&d.resistances),
        "damage_immunities": defense_line(&d.immunities),
        "damage_vulnerabilities": defense_line(&d.vulnerabilities),
        "condition_immunities": d.condition_immunities.iter().map(|c| {
            serde_json::json!({"index": condition_text(c), "name": condition_text(c), "url": ""})
        }).collect::<Vec<_>>(),
        "special_abilities": spec.traits.iter().map(|t| {
            serde_json::json!({"name": t.name, "desc": t.desc})
        }).collect::<Vec<_>>(),
        "actions": spec.actions.iter().map(|a| {
            serde_json::json!({
                "name": a.name,
                "desc": "",
                "attack_bonus": a.to_hit.map(i64::from),
                "damage": a.damage.as_ref().map(|d| vec![serde_json::json!({
                    "damage_type": {"index": format!("{:?}", d).to_lowercase(), "name": "", "url": ""},
                    "damage_dice": dice(d),
                })]).unwrap_or_default(),
                "dc": a.save.map(|(ab, dc)| serde_json::json!({
                    "dc_type": {"index": format!("{ab:?}").to_lowercase(), "name": "", "url": ""},
                    "dc_value": i64::from(dc),
                    "success_type": "none",
                })),
                "usage": a.recharge.map(|r| serde_json::json!({
                    "type": "recharge on roll", "dice": "1d6", "min_value": i64::from(r),
                })),
            })
        }).collect::<Vec<_>>(),
        "legendary_actions": [],
        "url": format!("/api/2014/monsters/{}", spec.index),
    })
}

impl FieldOwner for MonsterWorkshopView {
    fn field(&self) -> &Field {
        &self.field
    }
    fn field_mut(&mut self) -> &mut Field {
        &mut self.field
    }
    fn family(&self) -> SharedString {
        design::MONO.into()
    }
    fn size(&self) -> f32 {
        12.0
    }
    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for MonsterWorkshopView {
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

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }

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
}

impl Focusable for MonsterWorkshopView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// `$after` hook for `field_key_actions!`: the view commits edits
/// through its own row machinery, so the macro's text-change hook is
/// a no-op (same shape as the form's).
fn after_monster_change(_v: &mut MonsterWorkshopView, _cx: &mut Context<MonsterWorkshopView>) {}

impl Render for MonsterWorkshopView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(entity) = self.entity.clone() else {
            return div()
                .child("monster workshop: internal error (no entity handle)")
                .into_any_element();
        };
        let rows = self.rows();

        let template_button = |_this: &mut MonsterWorkshopView,
                               cx: &mut Context<Self>,
                               key: &'static str,
                               label: &'static str,
                               name: &'static str| {
            div()
                .id(SharedString::from(format!("tpl-{name}")))
                .h(gpui::px(design::ROW))
                .flex()
                .items_center()
                .gap_2()
                .rounded_sm()
                .bg(theme::surface_alt())
                .px_2()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let spec = this.new_template(name);
                    this.load_spec(spec, cx);
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::faint())
                        .child(key.to_string()),
                )
                .child(div().child(label.to_string()))
        };

        let left_rail = div()
            .id("left-rail")
            .w(gpui::px(200.))
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .overflow_y_scroll()
            .bg(theme::surface())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::faint())
                    .child("QUICK START"),
            )
            .child(template_button(self, cx, "1", "Brute", "Brute"))
            .child(template_button(self, cx, "2", "Skirmisher", "Skirmisher"))
            .child(template_button(self, cx, "3", "Controller", "Controller"))
            .child(template_button(self, cx, "4", "Boss", "Boss"))
            .children(self.drafts.iter().enumerate().map(|(i, d)| {
                let spec = d.clone();
                let label = d.name.clone();
                div()
                    .id(format!("draft-{i}"))
                    .h(gpui::px(design::ROW))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_sm()
                    .bg(theme::surface_alt())
                    .px_2()
                    .text_ellipsis()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_spec(spec.clone(), cx);
                    }))
                    .child(div().text_xs().text_color(theme::faint()).child("draft"))
                    // (the clone above is the captured draft)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(label),
                    )
            }))
            .child(
                div()
                    .id("clone-open")
                    .mt_2()
                    .h(gpui::px(design::ROW))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_sm()
                    .bg(theme::surface_alt())
                    .px_2()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clone_picker(window, cx);
                    }))
                    .child(div().text_xs().text_color(theme::faint()).child("/"))
                    .child(div().child("clone from SRD")),
            );

        // Uniform list: fixed-height rows, virtualized, and the
        // scroll handle lets j/k reveal the cursor row.
        let row_count = rows.len();
        let editing = self.editing;
        let sel = self.sel;
        let cell_sel = self.cell_sel;
        let view_weak = entity.downgrade();
        let row_data = std::sync::Arc::new(rows);
        let list_entity = Entity::clone(&entity);
        let editor_list = uniform_list("mw-editor", row_count, {
            let row_data = std::sync::Arc::clone(&row_data);
            move |range: std::ops::Range<usize>, _window, _cx| {
                range
                    .map(|i| {
                        let row = &row_data[i];
                        let selected = i == sel;
                        // The cursor row: raised fill plus the 2px
                        // accent left bar (the wiki's selection idiom).
                        let base = div()
                            .id(format!("mw-row-{i}"))
                            .h(gpui::px(design::ROW))
                            // uniform_list measures rows at content
                            // width unless they ask for the full line
                            // (the gpui list examples carry w_full).
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .bg(if selected {
                                theme::raised()
                            } else {
                                theme::surface_alt()
                            })
                            .when(selected, |d| d.border_l_2().border_color(theme::accent()));
                        // The value rides a bordered chip that fills
                        // the rest of the row (the mockup's boxes):
                        // every row visibly spans the pane, and the
                        // chip is the click/edit target.
                        let value_cell = if editing == Some(i) {
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(gpui::px(22.))
                                .flex()
                                .items_center()
                                .px_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(theme::accent())
                                .bg(theme::surface())
                                .child(FieldElement::new(Entity::clone(&list_entity)))
                                .into_any_element()
                        } else {
                            // Hint rows (the "+ add" affordances):
                            // an empty list reads "none" faintly, and
                            // the example format rides after it as
                            // ghost text — never as data.
                            let chip = div()
                                .flex_1()
                                .min_w_0()
                                .h(gpui::px(22.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .rounded_sm()
                                .border_1()
                                .border_color(theme::border())
                                .bg(theme::surface())
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap();
                            let chip = if row.hint {
                                chip.when(!row.value.is_empty(), |d| {
                                    d.child(
                                        div().text_color(theme::faint()).child(row.value.clone()),
                                    )
                                })
                                .when(row.empty, |d| {
                                    d.child(div().text_color(theme::faint()).child("none"))
                                })
                                .when(
                                    !row.ghost.is_empty(),
                                    |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::dim())
                                                .child(row.ghost.clone()),
                                        )
                                    },
                                )
                            } else {
                                chip.text_color(if row.flagged {
                                    theme::warn()
                                } else {
                                    theme::subtext()
                                })
                                .child(row.value.clone())
                            };
                            chip.into_any_element()
                        };
                        let view = view_weak.clone();
                        // The group column prints its header once per
                        // block; sub-fields indent under a left rule.
                        let group_cell = if row.label.is_empty() {
                            div().w(gpui::px(84.)).into_any_element()
                        } else if row.header {
                            div()
                                .w(gpui::px(84.))
                                .text_xs()
                                .text_color(theme::faint())
                                .child(row.group.to_uppercase())
                                .into_any_element()
                        } else {
                            div().w(gpui::px(84.)).into_any_element()
                        };
                        let label_cell = div()
                            .w(gpui::px(150.))
                            .text_color(theme::text())
                            .when(row.sub, |d| {
                                d.pl_2().border_l_2().border_color(theme::border_strong())
                            })
                            .child(row.label.clone());
                        // Multi-cell rows (abilities): each score is
                        // its own item; the name and derived modifier
                        // are ghost text OUTSIDE the input, and the
                        // modifier gets its own color.
                        if !row.ability_cells.is_empty() {
                            let cells: Vec<_> = row
                                .ability_cells
                                .iter()
                                .enumerate()
                                .map(|(c, (name, base))| {
                                    let mod_ = (base - 10).div_euclid(2);
                                    let cell_selected = selected && c == cell_sel;
                                    let inner = if editing == Some(i) && cell_selected {
                                        div()
                                            .w(gpui::px(46.))
                                            .child(FieldElement::new(Entity::clone(&list_entity)))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .w(gpui::px(46.))
                                            .text_color(theme::text())
                                            .child(base.to_string())
                                            .into_any_element()
                                    };
                                    div()
                                        .id(format!("mw-cell-{i}-{c}"))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_1()
                                        .py_px()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(if cell_selected {
                                            theme::accent()
                                        } else {
                                            theme::border()
                                        })
                                        .when(cell_selected, |d| d.bg(theme::raised()))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::faint())
                                                .child(name.to_string()),
                                        )
                                        .child(inner)
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::dim())
                                                .child(format!("{mod_:+}")),
                                        )
                                        .on_click({
                                            let view = view_weak.clone();
                                            move |_, _, cx| {
                                                view.update(cx, |v, cx| {
                                                    v.commit_edit(cx);
                                                    v.sel = i;
                                                    v.cell_sel = c;
                                                })
                                                .ok();
                                            }
                                        })
                                        .into_any_element()
                                })
                                .collect();
                            return base
                                .child(group_cell)
                                .child(label_cell)
                                .child(div().flex().items_center().gap_2().children(cells))
                                .child(div().flex_1())
                                .into_any_element();
                        }
                        base.child(group_cell)
                            .child(label_cell)
                            // value_cell is flex_1: the row spans the
                            // full list width, so clicks anywhere on it
                            // land on the row.
                            .child(value_cell)
                            .on_click(move |_, _, cx| {
                                view.update(cx, |v, cx| {
                                    v.commit_edit(cx);
                                    v.sel = i;
                                })
                                .ok();
                            })
                            .into_any_element()
                    })
                    .collect()
            }
        });
        let center = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_lg().child(self.spec.name.clone()))
                    .child(div().text_sm().text_color(theme::faint()).child(format!(
                        "CR {} · {} hp",
                        fmt_cr(self.spec.target_cr),
                        hp_display(self.spec.average_hp())
                    ))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    // A uniform_list with no explicit size lays out at
                    // zero height (the wiki's list carries size_full
                    // for the same reason).
                    .child(editor_list.track_scroll(&self.list_scroll).size_full()),
            );

        let r = &self.report;
        let cr_line = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme::faint())
                    .child("TARGET CR"),
            )
            .child(
                div()
                    .font_family(design::MONO)
                    .text_lg()
                    .child(fmt_cr(self.spec.target_cr)),
            )
            .child(div().text_xs().text_color(theme::faint()).child("COMPUTED"))
            .child(
                div()
                    .font_family(design::MONO)
                    .text_lg()
                    .child(fmt_cr(r.computed_cr)),
            );
        let split = div()
            .flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .bg(theme::surface())
                    .rounded_sm()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::faint())
                            .child("OFFENSIVE CR"),
                    )
                    .child(
                        div()
                            .font_family(design::MONO)
                            .text_lg()
                            .child(fmt_cr(r.offensive_cr)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .bg(theme::surface())
                    .rounded_sm()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::faint())
                            .child("DEFENSIVE CR"),
                    )
                    .child(
                        div()
                            .font_family(design::MONO)
                            .text_lg()
                            .child(fmt_cr(r.defensive_cr)),
                    ),
            );
        // raw -> eff when both sides exist; a single right-hand value
        // when there is no raw counterpart (no dangling arrows).
        let stat = |label: &'static str, raw: String, eff: String| {
            let d = div()
                .h(gpui::px(design::ROW))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(gpui::px(110.))
                        .text_xs()
                        .text_color(theme::faint())
                        .child(label.to_string()),
                );
            let d = if raw.is_empty() {
                d
            } else {
                d.child(div().font_family(design::MONO).child(raw))
                    .child(div().text_xs().text_color(theme::faint()).child("->"))
            };
            d.child(div().font_family(design::MONO).child(eff))
        };
        let mut tele_rows = vec![
            stat("HP", hp_display(r.raw_hp), hp_display(r.effective_hp)),
            stat(
                "AC",
                self.spec.ac.to_string(),
                format!("{:.0}", r.effective_ac),
            ),
            stat("DPR (3-rd)", String::new(), format!("{:.1}", r.dpr_3_round)),
            stat(
                "Atk/DC eff",
                String::new(),
                format!("{:.1}", r.effective_attack_or_dc),
            ),
            stat(
                "traits adj",
                String::new(),
                format!("{:+.1}", r.trait_cr_adjust),
            ),
        ];
        for w in &r.warnings {
            let (label, danger) = match w {
                BalanceWarning::Skew { delta } => (format!("skew {delta:.0} CR"), *delta > 8.0),
                BalanceWarning::UnpricedTrait { name } => (format!("{name} unpriced"), false),
                BalanceWarning::TargetMiss { delta } => {
                    (format!("CR off {delta:+.1}"), delta.abs() > 4.0)
                }
                BalanceWarning::HardRider { name } => (format!("{name}: hard rider"), false),
                BalanceWarning::PartyOneShotRisk {
                    character,
                    hit_avg,
                    max_hp,
                } => (
                    format!("one-shot {character} ({hit_avg:.0} > {max_hp})"),
                    true,
                ),
                BalanceWarning::OutOfBand {
                    cr,
                    which,
                    value,
                    band,
                } => (
                    format!(
                        "{which} {} outside CR {} band {}-{r}",
                        if *which == "hp" {
                            hp_display(*value)
                        } else {
                            format!("{value:.0}")
                        },
                        fmt_cr(*cr),
                        if *which == "hp" {
                            hp_display(band[0])
                        } else {
                            format!("{:.0}", band[0])
                        },
                        r = if *which == "hp" {
                            hp_display(band[2])
                        } else {
                            format!("{:.0}", band[2])
                        },
                    ),
                    false,
                ),
                BalanceWarning::PartyResistanceReality {
                    defense,
                    paper_pct,
                    party_pct,
                } => (
                    format!("{defense}: {paper_pct:.0}% -> {party_pct:.0}% vs party"),
                    false,
                ),
            };
            tele_rows.push(
                div()
                    .h(gpui::px(design::ROW))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .rounded_sm()
                    .bg(if danger {
                        theme::danger().opacity(0.15)
                    } else {
                        theme::warn().opacity(0.12)
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(if danger {
                                theme::danger()
                            } else {
                                theme::warn()
                            })
                            .child(label),
                    ),
            );
        }
        if !self.party.members.is_empty() {
            let bps = self.party.bps_value(&self.spec, &self.weights);
            tele_rows.push(
                div()
                    .h(gpui::px(design::ROW))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::faint()).child("PARTY"))
                    .child(div().font_family(design::MONO).text_xs().child(format!(
                        "bps worth {bps:+.0}% vs {} members",
                        self.party.members.len()
                    ))),
            );
        }
        let right_rail = div()
            .id("right-rail")
            .w(gpui::px(280.))
            .flex()
            .flex_col()
            .gap_2()
            .px_2()
            .py_1()
            .overflow_y_scroll()
            .bg(theme::surface())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::faint())
                    .child("BALANCE TELEMETRY"),
            )
            .child(cr_line)
            .child(split)
            .child(div().flex().flex_col().gap_1().children(tele_rows));

        let base = div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(if self.editing.is_some() {
                MONSTER_EDIT_CTX
            } else {
                MONSTER_CTX
            })
            .on_action(cx.listener(|this, _: &MonsterUp, _, cx| this.move_sel(-1, cx)))
            .on_action(cx.listener(|this, _: &MonsterDown, _, cx| this.move_sel(1, cx)))
            .on_action(cx.listener(|this, _: &MonsterCellLeft, _, cx| this.move_cell(-1, cx)))
            .on_action(cx.listener(|this, _: &MonsterCellRight, _, cx| this.move_cell(1, cx)))
            .on_action(cx.listener(|this, _: &MonsterBumpUp, _, cx| this.bump(1, cx)))
            .on_action(cx.listener(|this, _: &MonsterBumpDown, _, cx| this.bump(-1, cx)))
            .on_action(cx.listener(|this, _: &FieldSubmit, _window, cx| {
                if this.editing.is_some() {
                    this.commit_edit(cx);
                } else {
                    this.start_edit();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &FieldCancel, _window, cx| {
                if this.editing.take().is_some() {
                    cx.notify();
                }
            }))
            // The full FieldOwner handler set (picker lesson): an
            // unwired action fires into the void.
            .on_action(cx.listener(|this, _: &FieldBackspace, _window, cx| {
                this.field.backspace();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FieldDelete, _window, cx| {
                this.field.delete_forward();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FieldDeleteWordBack, _window, cx| {
                this.field.delete_word_back();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FieldLeft, _window, cx| {
                this.field.step_caret(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FieldRight, _window, cx| {
                this.field.step_caret(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MonsterAddTrait, window, cx| {
                this.add_trait_picker(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &MonsterAddSkill, window, cx| this.skill_picker(window, cx)),
            )
            .on_action(cx.listener(|this, _: &MonsterAddAction, _, cx| this.add_action(cx)))
            .on_action(cx.listener(|this, _: &MonsterDelete, _, cx| this.delete_row(cx)))
            .on_action(
                cx.listener(|this, _: &MonsterClone, window, cx| this.clone_picker(window, cx)),
            )
            .on_action(cx.listener(|this, _: &MonsterExport, _, cx| this.export(cx)))
            .on_action(cx.listener(|this, _: &MonsterTemplateBrute, _, cx| {
                let spec = this.new_template("Brute");
                this.load_spec(spec, cx);
            }))
            .on_action(cx.listener(|this, _: &MonsterTemplateSkirmisher, _, cx| {
                let spec = this.new_template("Skirmisher");
                this.load_spec(spec, cx);
            }))
            .on_action(cx.listener(|this, _: &MonsterTemplateController, _, cx| {
                let spec = this.new_template("Controller");
                this.load_spec(spec, cx);
            }))
            .on_action(cx.listener(|this, _: &MonsterTemplateBoss, _, cx| {
                let spec = this.new_template("Boss");
                this.load_spec(spec, cx);
            }))
            .when(!self.status.is_empty(), |d| {
                d.child(
                    div().flex().gap_2().px_2().py_1().child(
                        div()
                            .text_sm()
                            .text_color(theme::faint())
                            .child(self.status.clone()),
                    ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_2()
                    .child(left_rail)
                    .child(center)
                    .child(right_rail),
            );

        div()
            .relative()
            .size_full()
            .child(base)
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
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn corpus() -> Arc<Corpus> {
        Arc::new(Corpus::load_vendored().expect("vendored SRD"))
    }

    fn view(cx: &mut TestAppContext) -> gpui::WindowHandle<MonsterWorkshopView> {
        cx.update(|cx| {
            cx.bind_keys(monster_workshop_keys());
            cx.bind_keys(crate::picker::picker_keys());
        });
        let window = cx.add_window({
            let corpus = corpus();
            move |_, cx| MonsterWorkshopView::new(corpus.clone(), cx)
        });
        let entity = window.root(cx).unwrap();
        window.update(cx, |v, _, _| v.set_entity(entity)).unwrap();
        // Drafts go to a per-test temp file, never the real config dir.
        let drafts = std::env::temp_dir().join(format!(
            "blackletter-drafts-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("test")
                .rsplit("::")
                .next()
                .unwrap_or("test")
        ));
        let _ = std::fs::remove_file(&drafts);
        window
            .update(cx, |v, _, _| v.set_drafts_path(drafts))
            .unwrap();
        window
            .update(cx, |v, window, cx| window.focus(&v.focus_handle(cx), cx))
            .unwrap();
        window
    }

    #[gpui::test]
    fn view_starts_with_a_template_and_telemetry(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, _| {
            assert_eq!(v.spec.name, "Brute");
            assert!(v.report.computed_cr > 0.0);
        })
        .unwrap();
    }

    #[gpui::test]
    fn empty_defense_lists_read_none_with_a_ghost_hint(cx: &mut TestAppContext) {
        let view = view(cx);
        // The Brute template starts with no defenses at all: every
        // add row must read "none" (empty) and carry its example
        // format as ghost text, never as the editable value.
        view.update(cx, |v, _, _| {
            let rows = v.rows();
            let add = |label: &str| {
                rows.iter()
                    .find(|r| r.label == label)
                    .unwrap_or_else(|| panic!("no {label} row"))
            };
            for label in ["+ resist", "+ immune", "+ vuln", "+ cond-imm", "+ save"] {
                let row = add(label);
                assert!(row.hint, "{label} is an add row");
                assert!(row.empty, "{label} reads none on an empty list");
                assert!(!row.ghost.is_empty(), "{label} carries a ghost hint");
                assert!(row.value.is_empty(), "{label} value stays out of the field");
            }
            // A filled list clears the "none".
            v.spec.defenses.resistances.push(
                blackletter_types::workshop::monster::DamageDefense::Type(DamageType::Poison),
            );
            let row = v
                .rows()
                .into_iter()
                .find(|r| r.label == "+ resist")
                .unwrap();
            assert!(!row.empty, "a non-empty list does not read none");
        })
        .unwrap();
    }

    #[gpui::test]
    fn editing_hp_moves_the_computed_cr(cx: &mut TestAppContext) {
        let view = view(cx);
        let before = view.read_with(cx, |v, _| v.report.computed_cr).unwrap();
        view.update(cx, |v, _, cx| {
            assert!(v.apply_edit(&EditTarget::HpDice, "20d10+60", cx));
        })
        .unwrap();
        let after = view.read_with(cx, |v, _| v.report.computed_cr).unwrap();
        // The blend halves the defensive log move; ~1 CR is the right
        // order for quadrupling HP, and it must be clearly positive.
        assert!(after > before + 0.5, "{before} -> {after}");
    }

    #[gpui::test]
    fn a_bad_edit_is_refused_and_leaves_the_spec_alone(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            assert!(!v.apply_edit(&EditTarget::HpDice, "tough hide", cx));
            assert_eq!(dice_text(&v.spec.hp_dice), "10d10+30");
        })
        .unwrap();
    }

    #[gpui::test]
    fn cloning_an_srd_row_loads_the_imported_spec(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            v.apply_clone("aboleth", cx);
            assert_eq!(v.spec.name, "Aboleth");
            assert_eq!(v.spec.target_cr, 10.0);
        })
        .unwrap();
    }

    #[gpui::test]
    fn export_writes_a_row_the_corpus_type_parses(cx: &mut TestAppContext) {
        let dir =
            std::env::temp_dir().join(format!("blackletter-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            v.set_campaign_root(Some(dir.clone()));
            assert!(v.apply_edit(&EditTarget::Name, "Test Golem", cx));
            v.export(cx);
        })
        .unwrap();
        let path = dir.join("corpus/5e-SRD-Monsters.json");
        let text = std::fs::read_to_string(&path).expect("exported file");
        let rows: Vec<blackletter_types::database::monster::DatabaseMonster> =
            serde_json::from_str(&text).expect("rows parse as the corpus type");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Test Golem");
        // The exported row must survive the importer round-trip.
        let spec = spec_from_monster(&rows[0]);
        assert_eq!(spec.name, "Test Golem");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn templates_are_all_legal_and_grade_differently(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            let mut crs = Vec::new();
            for name in ["Brute", "Skirmisher", "Controller", "Boss"] {
                v.load_spec(template(name, |_| false), cx);
                crs.push(v.report.computed_cr);
            }
            // Each template grades differently (they are different
            // blocks, not one block renamed).
            assert!(crs.windows(2).all(|w| w[0] != w[1]), "{crs:?}");
        })
        .unwrap();
    }

    #[gpui::test]
    fn switching_templates_preserves_modified_blocks_and_names_duplicates(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            // Modify the open Brute, then switch to a second Brute.
            assert!(v.apply_edit(&EditTarget::Ac, "19", cx));
            let second = v.new_template("Brute");
            assert_eq!(second.name, "Brute 2", "duplicate names get a number");
            v.load_spec(second, cx);
            assert_eq!(v.drafts().len(), 1);
            assert_eq!(v.drafts()[0].ac, 19, "the modified block is pending");
            // An UNMODIFIED switch drops nothing.
            let third = v.new_template("Brute");
            assert_eq!(third.name, "Brute 3");
            v.load_spec(third, cx);
            assert_eq!(v.drafts().len(), 1);
        })
        .unwrap();
    }

    #[gpui::test]
    fn skill_proficiencies_round_trip_through_the_editor(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            v.apply_skill_choice("Perception", cx);
            assert_eq!(
                v.spec.defenses.skill_proficiencies,
                vec!["Perception".to_string()]
            );
            // The exported row carries the SRD proficiency shape.
            let row = workshop_export_row(v.spec());
            let profs = row["proficiencies"].as_array().unwrap();
            assert!(
                profs
                    .iter()
                    .any(|p| p["proficiency"]["index"] == "skill-perception")
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn h_l_walk_ability_cells_and_edit_them_in_one_flow(cx: &mut TestAppContext) {
        let view = view(cx);
        // Position the cursor on the abilities row.
        view.update(cx, |v, _, _| {
            v.sel = v
                .rows()
                .iter()
                .position(|r| !r.ability_cells.is_empty())
                .unwrap();
        })
        .unwrap();
        // Dispatch h/l as ACTIONS through the focused window: this
        // exercises the keybinding -> on_action wiring, not just the
        // method (a missing handler fails here, as it did once).
        view.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(MonsterCellRight), cx);
        })
        .unwrap();
        view.update(cx, |v, _, _| assert_eq!(v.cell_sel, 1))
            .unwrap();
        // enter opens THAT cell's field with only the number.
        view.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(FieldSubmit), cx);
        })
        .unwrap();
        view.update(cx, |v, _, _| {
            assert_eq!(v.field.text(), v.spec().abilities.dex.base.to_string());
        })
        .unwrap();
        // Type a new score, then l: the edit commits and the NEXT
        // cell opens in one keystroke.
        view.update(cx, |v, _, cx| {
            v.field_mut().select_all();
            v.field_mut().insert("17");
            cx.notify();
        })
        .unwrap();
        view.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(MonsterCellRight), cx);
        })
        .unwrap();
        view.update(cx, |v, _, _| {
            assert_eq!(v.spec().abilities.dex.base, 17, "the edit committed");
            assert_eq!(v.cell_sel, 2);
            assert_eq!(v.field.text(), "14");
        })
        .unwrap();
        view.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(MonsterCellLeft), cx);
        })
        .unwrap();
        view.update(cx, |v, _, cx| {
            assert_eq!(v.cell_sel, 1);
            v.commit_edit(cx);
            assert_eq!(v.spec().abilities.dex.base, 17);
        })
        .unwrap();
    }

    #[gpui::test]
    fn ability_cells_edit_one_score_at_a_time(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            // Each cell parses ONLY its number (the name and modifier
            // are ghost text, never part of the field).
            assert!(v.apply_edit(&EditTarget::Ability(0), "16", cx));
            assert_eq!(v.spec().abilities.str.base, 16);
            assert!(v.apply_edit(&EditTarget::Ability(5), "8", cx));
            assert_eq!(v.spec().abilities.cha.base, 8);
            // Ghost text or junk in the field is refused.
            assert!(!v.apply_edit(&EditTarget::Ability(0), "str 16 +3", cx));
            assert!(!v.apply_edit(&EditTarget::Ability(0), "42", cx));
            // The speeds row re-reads every mode; unlisted modes clear.
            assert!(v.apply_edit(&EditTarget::SpeedsRow, "walk 30 fly 60", cx));
            assert_eq!(v.spec().speeds.fly, Some(60));
            assert_eq!(v.spec().speeds.climb, None);
            assert!(!v.apply_edit(&EditTarget::SpeedsRow, "walk thirty", cx));
        })
        .unwrap();
    }

    #[gpui::test]
    fn hp_display_rounds_instead_of_truncating(cx: &mut TestAppContext) {
        assert_eq!(hp_display(27.5), "28");
        assert_eq!(hp_display(27.4), "27");
    }

    #[gpui::test]
    fn fmt_cr_caps_at_one_decimal(cx: &mut TestAppContext) {
        assert_eq!(fmt_cr(1.0551223), "1.1");
        assert_eq!(fmt_cr(3.0), "3");
        assert_eq!(fmt_cr(0.125), "0.1");
    }

    #[gpui::test]
    fn trait_picker_choice_adds_a_priced_trait(cx: &mut TestAppContext) {
        let view = view(cx);
        view.update(cx, |v, _, cx| {
            let before = v.spec.traits.len();
            v.apply_trait_choice("Pack Tactics", cx);
            assert_eq!(v.spec.traits.len(), before + 1);
            assert!(
                v.spec
                    .traits
                    .last()
                    .unwrap()
                    .effects
                    .iter()
                    .any(|e| matches!(e, TraitEffect::AdvantageOnAttacks))
            );
        })
        .unwrap();
    }
}
