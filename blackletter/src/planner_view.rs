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

    fn say(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }

    fn fork(&mut self, cx: &mut Context<Self>) {
        let Some(spec) = self.spec.clone() else {
            self.say("nothing to fork — no spec loaded", cx);
            return;
        };
        self.branch = Some(spec);
        self.branch_gen += 1;
        self.branch_char = None;
        self.deltas.clear();
        self.say(
            "branch forked — +/- level, j/k cursor, a/t/s edit, r re-executes",
            cx,
        );
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.compute = None; // cancels any in-flight build
        self.branch_gen += 1;
        self.busy = false;
        self.branch = None;
        self.branch_char = None;
        self.deltas.clear();
        self.say("branch discarded", cx);
    }

    /// Nudge the branch's total level. `+` grows the class entry under
    /// the rail cursor (entry 0 by default); `-` peels character levels
    /// off the END of the progression, exactly mirroring how the
    /// executor sequences them. For stacks with an explicit
    /// `progression.level_order` the order list is grown/shrunk in
    /// lockstep — a stale order list is the invalid-branch bug the
    /// scaffold used to produce (live check 2026-12-11). ASI levels and
    /// spell growth are auto-filled deterministically by `autofill` so
    /// the spec stays VALID against the Levels rows; the user edits the
    /// details through the diff, not by fighting validation.
    fn bump_level(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some(branch) = self.branch.clone() else {
            self.say("f forks a branch first", cx);
            return;
        };
        let total: i64 = branch.classes.iter().map(|e| e.levels).sum();
        let next = total + delta;
        if !(1..=20).contains(&next) {
            self.say("branch level stays within 1..=20", cx);
            return;
        }
        let mut branch = branch;
        if delta > 0 {
            // The rail cursor names the gaining entry when it sits on
            // one of that entry's rows; otherwise entry 0 (the
            // single-class scaffold default).
            let pos = self
                .cursor_class()
                .map_or(0, |(pos, _)| pos.min(branch.classes.len() - 1));
            branch.classes[pos].levels += delta;
            if let Some(order) = branch.progression.level_order.as_mut() {
                order.push(branch.classes[pos].class.clone());
            }
        } else if let Some(order) = branch.progression.level_order.clone() {
            // Peel the last entered levels off the order; an entry
            // entering at class level 1 costs a level with no order
            // entry of its own (its class entry disappears at 0).
            let mut remaining = usize::try_from(-delta).unwrap_or(1);
            let mut levels: Vec<i64> = branch.classes.iter().map(|e| e.levels).collect();
            let mut order = order;
            while remaining > 0 {
                if let Some(name) = order.pop() {
                    if let Some(p) = branch
                        .classes
                        .iter()
                        .position(|c| c.class.eq_ignore_ascii_case(&name))
                    {
                        levels[p] -= 1;
                    }
                } else {
                    match levels.iter().rposition(|&l| l > 0) {
                        Some(p) => levels[p] -= 1,
                        None => break,
                    }
                }
                remaining -= 1;
            }
            for (e, l) in branch.classes.iter_mut().zip(levels) {
                e.levels = l;
            }
            branch.classes.retain(|e| e.levels > 0);
            branch.progression.level_order = Some(order);
        } else {
            for e in branch.classes.iter_mut().rev() {
                let take = e.levels.min(-delta);
                e.levels -= take;
                if take >= -delta {
                    break;
                }
            }
            branch.classes.retain(|e| e.levels > 0);
        }
        self.autofill(&mut branch);
        self.branch = Some(branch);
        self.branch_gen += 1;
        self.branch_char = None; // stale result must not diff against a new spec
        self.say(format!("branch level {next} — r re-executes"), cx);
    }

    /// Fill what validation demands, per CLASS ENTRY (multiclass-aware):
    /// ASI entries at the character levels where the sequence enters a
    /// class whose row grants one (+2 to the highest base,
    /// deterministic); subclass picks only from options whose archetype
    /// level is reached AND whose race prerequisite the spec's race
    /// satisfies (the old first-subclass-always pick handed the
    /// custom-lineage hexvoker an elf-only bladesinging); spell and
    /// Mystic Arcanum top-ups from each entry's own class list,
    /// inserted at the entry's POSITIONAL slice offset (picks are
    /// positional across the stack — appending broke a warlock entry
    /// whose slice sits after the wizard's).
    fn autofill(&mut self, branch: &mut BuildSpec) {
        // Walk the level sequence (levels 2..=total) tracking each
        // entry's running class level.
        let order: Vec<usize> = match &branch.progression.level_order {
            Some(names) => names
                .iter()
                .filter_map(|n| {
                    branch
                        .classes
                        .iter()
                        .position(|c| c.class.eq_ignore_ascii_case(n))
                })
                .collect(),
            None => (0..branch.classes.len())
                .flat_map(|p| {
                    let n = branch.classes[p].levels - if p == 0 { 1 } else { 0 };
                    vec![p; n.max(0) as usize]
                })
                .collect(),
        };
        // Mirror validate_spec's walk EXACTLY (validate.rs:427-471):
        // each entry starts at class level 0, its first occurrence in
        // the sequence is the class-entry level (grants no ASI), and
        // every later occurrence plans from the level the entry is AT.
        // Seeding this with each entry's TOTAL levels (the old code)
        // computed ASI levels from class levels like 17..20, so peeling
        // a multiclass spec left real ASI levels unbacked ("level 18
        // grants an ASI — the spec must give feat or asi for it").
        let mut cur: Vec<i64> = vec![0; branch.classes.len()];
        if let Some(first) = cur.first_mut() {
            // Entry 0's class-entry level is character level 1, which
            // the sequence list omits by convention.
            *first = 1;
        }
        let mut asi_char_levels: Vec<i64> = Vec::new();
        for (k, &pos) in order.iter().enumerate() {
            let char_level = k as i64 + 2;
            if cur[pos] == 0 {
                cur[pos] = 1; // a later entry's class-entry level
                continue;
            }
            let cl = cur[pos];
            cur[pos] += 1;
            if let Some(ct) = branch.classes[pos].class.parse().ok()
                && let Some(plan) =
                    blackletter_types::sheet::levelup::plan_level_up(&self.corpus, &ct, cl, None, 0)
                && plan.asi_points > 0
            {
                asi_char_levels.push(char_level);
            }
        }
        // Keep entries at ASI levels plus features-only entries (named
        // picks ride those); drop feat/ASI entries the new sequence no
        // longer grants.
        branch.progression.levels.retain(|lc| {
            asi_char_levels.contains(&lc.level) || (lc.feat.is_none() && lc.asi.is_empty())
        });
        // Cap headroom rides on base + RACIAL bumps + ASI already
        // allocated, and must persist ACROSS ASI levels: recomputing
        // from the spec's base scores each time handed the same INT +2
        // at 4, 8 and 12 (elf INT 16 -> 22 at level 12). Allocation is
        // deterministic: +2 to the highest score below 20, spilling to
        // the next when that would breach the cap (2014 ASI = +2 or
        // +1/+1).
        let mut running: BTreeMap<String, i64> = branch.scores.clone();
        let bump = |rows: &[blackletter_types::database::race::Race],
                    want: &str,
                    running: &mut BTreeMap<String, i64>| {
            if let Some(r) = rows.iter().find(|r| {
                r.index == want || blackletter_types::database::grants::name_eq(&r.name, want)
            }) {
                for ab in &r.ability_bonuses {
                    *running.entry(ab.ability_score.index.clone()).or_default() += ab.bonus;
                }
            }
        };
        bump(&self.corpus.races, &branch.race, &mut running);
        if let Some(want) = branch.subrace.clone()
            && let Some(s) = self.corpus.subraces.iter().find(|s| {
                s.index == want
                    || blackletter_types::database::grants::name_eq(&s.name, want.as_str())
            })
        {
            for ab in &s.ability_bonuses {
                *running.entry(ab.ability_score.index.clone()).or_default() += ab.bonus;
            }
        }
        for lc in branch.progression.levels.iter() {
            for (k, v) in &lc.asi {
                *running.entry(k.clone()).or_default() += v;
            }
        }
        for l in asi_char_levels {
            if branch.progression.levels.iter().any(|lc| lc.level == l) {
                continue;
            }
            let mut slots: Vec<(String, i64)> = running.clone().into_iter().collect();
            slots.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let mut points = 2i64;
            let mut asi: BTreeMap<String, i64> = BTreeMap::new();
            for (k, v) in slots {
                if points == 0 {
                    break;
                }
                if v >= 20 {
                    continue;
                }
                let give = points.min(20 - v).min(2);
                *running.entry(k.clone()).or_default() += give;
                asi.insert(k, give);
                points -= give;
            }
            branch
                .progression
                .levels
                .push(blackletter_types::build::LevelChoice {
                    level: l,
                    asi,
                    ..Default::default()
                });
        }
        branch.progression.levels.sort_by_key(|lc| lc.level);
        // Subclass: only options whose archetype level is reached and
        // whose race prerequisite the spec's race satisfies.
        let race = branch.race.clone();
        let subrace = branch.subrace.clone();
        for entry in &mut branch.classes {
            if entry.subclass.is_some() {
                continue;
            }
            let Some(class) = self.corpus.class(&entry.class) else {
                continue;
            };
            let reached = |s: &&blackletter_types::database::reference::Reference| {
                subclass_archetype_level(&self.corpus, &s.index).is_some_and(|a| entry.levels >= a)
            };
            let eligible = |s: &&blackletter_types::database::reference::Reference| {
                race_prereq_ok(&self.corpus, &s.index, &race, subrace.as_deref())
            };
            // Prefer a prerequisite-clean option; if every reached
            // option is gated out, take the first reached one anyway so
            // the validator NAMES the violation on `r` rather than
            // silently leaving the archetype unpicked.
            let pick = class
                .subclasses
                .iter()
                .find(|s| reached(s) && eligible(s))
                .or_else(|| class.subclasses.iter().find(|s| reached(s)))
                .map(|s| s.index.clone());
            if pick.is_some() {
                entry.subclass = pick;
            }
        }
        // Spell growth: per-entry expectations from that entry's Levels
        // rows, topped up from that entry's class list at the entry's
        // positional offset.
        let mut c_off = 0usize;
        let mut k_off = 0usize;
        for entry in branch.classes.clone() {
            let expect = |spell_level: i64| -> usize {
                corpus_spell_count(&self.corpus, &entry.class, entry.levels, spell_level)
            };
            let want_c = expect(0);
            let list = self.corpus.class_spell_list(&entry.class, 0);
            spell_fit(&mut branch.spells.cantrips, c_off, c_off + want_c, &list);
            c_off += want_c;
            let full_list = matches!(entry.class.as_str(), "cleric" | "druid");
            if !full_list {
                let want_k = spell_expect(&self.corpus, &entry.class, entry.levels);
                let mut list = self.corpus.class_spell_list_with_expanded(
                    &entry.class,
                    entry.subclass.as_deref(),
                    1,
                );
                // The expectation is a TOTAL across the stack, and the
                // validator's membership check accepts any castable
                // level — a level-12 wizard needs 28 known but the SRD
                // level-1 wizard list is shorter than that, so widen
                // the pool instead of leaving the branch a pick short.
                let mut lvl = 2;
                while list.len() < want_k && lvl <= 9 {
                    list.extend(self.corpus.class_spell_list_with_expanded(
                        &entry.class,
                        entry.subclass.as_deref(),
                        lvl,
                    ));
                    lvl += 1;
                }
                spell_fit(&mut branch.spells.known, k_off, k_off + want_k, &list);
                k_off += want_k;
            }
        }
        // Mystic Arcanum: warlock levels 17..20 grant one pick each at
        // spell levels 6..9.
        if let Some(war) = branch
            .classes
            .iter()
            .find(|e| e.class.eq_ignore_ascii_case("warlock"))
        {
            let want = match war.levels {
                l if l >= 17 => 4,
                l if l >= 15 => 3,
                l if l >= 13 => 2,
                l if l >= 11 => 1,
                _ => 0,
            };
            if branch.spells.mystic_arcanum.len() < want {
                for sl in 6..=9 {
                    if branch.spells.mystic_arcanum.len() >= want {
                        break;
                    }
                    let list = self.corpus.class_spell_list_with_expanded(
                        "warlock",
                        war.subclass.as_deref(),
                        sl,
                    );
                    let off = branch.spells.mystic_arcanum.len();
                    spell_top_up(&mut branch.spells.mystic_arcanum, off, off + 1, &list);
                }
            }
        }
    }

    fn recompute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.branch.clone() else {
            self.say("f forks a branch first", cx);
            return;
        };
        // Supersede: dropping the old task cancels it; the new build
        // owns the slot.
        // Supersede: dropping the old task cancels it; the new build
        // owns the slot.
        self.compute = None;
        self.busy = true;
        let generation = self.branch_gen;
        self.say("computing branch…", cx);
        let corpus = self.corpus.clone();
        let entity = cx.entity().downgrade();
        self.compute = Some(cx.spawn(async move |_, cx| {
            let built = cx
                .background_executor()
                .spawn(async move { execute_build(&corpus, &branch, Some(7)) })
                .await;
            let Some(entity) = entity.upgrade() else {
                return;
            };
            entity.update(cx, |v, cx| {
                v.busy = false;
                v.compute = None;
                if v.branch_gen != generation {
                    // The branch moved on (or was discarded) mid-build:
                    // this result is orphaned — drop it, don't apply.
                    return;
                }
                match built {
                    Ok(c) => {
                        v.branch_char = Some(c);
                        v.rebuild_diff();
                        v.say("branch built — c commits, d discards", cx);
                    }
                    Err(e) => {
                        v.branch_char = None;
                        v.deltas.clear();
                        v.say(format!("branch invalid: {e:#}"), cx);
                    }
                }
                cx.notify();
            });
            let _ = window;
        }));
    }

    fn rebuild_diff(&mut self) {
        self.deltas.clear();
        if let (Some(a), Some(b)) = (&self.base, &self.branch_char) {
            self.deltas = diff_characters(a, b);
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.branch_char.clone() else {
            self.say("nothing to commit — r builds the branch first", cx);
            return;
        };
        (self.on_commit)(c, window, cx);
        self.branch = None;
        self.branch_char = None;
        self.deltas.clear();
        self.say("branch committed to the sheet (ctrl-z there undoes)", cx);
    }

    // ---- rail cursor + branch choice editing (Phase 1 task 3) ----

    fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rail = self.rail_spec();
        let len = rail.as_ref().map_or(0, |s| self.rail_entries(s).len());
        if len == 0 {
            return;
        }
        let next = self.sel as isize + delta;
        self.sel = next.clamp(0, len as isize - 1) as usize;
        cx.notify();
    }

    /// The rail follows the branch when one is open — the branch is
    /// what the user is editing; the base shows through the diff.
    fn rail_spec(&self) -> Option<BuildSpec> {
        self.branch.clone().or_else(|| self.spec.clone())
    }

    /// One entry per character level: label, class-entry position, and
    /// that class's running level at this row.
    fn rail_entries(&self, spec: &BuildSpec) -> Vec<(String, usize, i64)> {
        rail_entries(&self.corpus, spec)
    }

    /// (class position, class level) at the cursor, from the branch.
    fn cursor_class(&self) -> Option<(usize, i64)> {
        let branch = self.branch.as_ref()?;
        self.rail_entries(branch)
            .get(self.sel)
            .map(|&(_, pos, lvl)| (pos, lvl))
    }

    fn touch_branch(&mut self, cx: &mut Context<Self>) {
        self.branch_gen += 1;
        self.branch_char = None;
        self.deltas.clear();
        self.say("branch edited — r re-executes", cx);
    }

    /// Focus the planner *before* the closing picker entity is
    /// released: gpui clears window focus when the focused entity is
    /// dropped, and that drop lands after the update frame (the
    /// wizard's picker-close finding — reclaiming afterwards loses).
    fn on_picker_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.picker = None;
        cx.notify();
    }

    fn show_picker(
        &mut self,
        picker: gpui::Entity<crate::picker::Picker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.say("type to filter · ↑/↓ move · enter picks · esc closes", cx);
        cx.notify();
    }

    /// Index of the cursor level's `LevelChoice`, creating it if the
    /// spec hasn't recorded that level yet.
    fn ensure_level(branch: &mut BuildSpec, level: i64) -> usize {
        if !branch.progression.levels.iter().any(|lc| lc.level == level) {
            branch
                .progression
                .levels
                .push(blackletter_types::build::LevelChoice {
                    level,
                    ..Default::default()
                });
            branch.progression.levels.sort_by_key(|lc| lc.level);
        }
        branch
            .progression
            .levels
            .iter()
            .position(|lc| lc.level == level)
            .unwrap()
    }

    /// `a`: open a picker over the six abilities; the pick makes the
    /// cursor level an ASI +2 to that score.
    fn open_asi_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.branch.clone() else {
            self.say("f forks a branch first", cx);
            return;
        };
        let Some((_pos, lvl)) = self.cursor_class() else {
            return;
        };
        let level = self.sel as i64 + 1;
        let class_name = branch.classes[_pos].class.clone();
        if !corpus_asi_at(&self.corpus, &class_name, lvl) {
            self.say(format!("{class_name} {lvl} grants no ASI"), cx);
            return;
        }
        let rows: Vec<(String, String, String)> = blackletter_types::sheet::Score::ALL_STR
            .iter()
            .map(|k| {
                let base = branch.scores.get(*k).copied().unwrap_or(0);
                (
                    (*k).to_string(),
                    k.to_uppercase(),
                    format!("base {base} → {} with +2", base + 2),
                )
            })
            .collect();
        let planner = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            crate::picker::Picker::with_rows(
                crate::picker::PickKind::Ability,
                rows,
                move |outcome, window, cx| match outcome {
                    crate::picker::PickerOutcome::Chosen(index) => {
                        planner
                            .update(cx, |v, cx| v.apply_asi(level, index, window, cx))
                            .ok();
                    }
                    crate::picker::PickerOutcome::Cancelled => {
                        planner
                            .update(cx, |v, cx| v.on_picker_done(window, cx))
                            .ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    fn apply_asi(
        &mut self,
        level: i64,
        index: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_picker_done(window, cx);
        let Some(mut branch) = self.branch.clone() else {
            return;
        };
        let li = Self::ensure_level(&mut branch, level);
        let lc = &mut branch.progression.levels[li];
        lc.feat = None;
        lc.asi = [(index.clone(), 2)].into_iter().collect();
        self.branch = Some(branch);
        self.touch_branch(cx);
        self.say(
            format!("level {level}: ASI +2 {}", index.to_uppercase()),
            cx,
        );
    }

    /// `t`: open a picker over the corpus feats; the pick swaps the
    /// cursor level's ASI for that feat. Prereq violations surface on
    /// `r` as the validator's own message, naming what's wrong.
    fn open_feat_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.branch.clone() else {
            self.say("f forks a branch first", cx);
            return;
        };
        let Some((_pos, lvl)) = self.cursor_class() else {
            return;
        };
        let level = self.sel as i64 + 1;
        let class_name = branch.classes[_pos].class.clone();
        if !corpus_asi_at(&self.corpus, &class_name, lvl) {
            self.say(format!("{class_name} {lvl} grants no ASI/feat"), cx);
            return;
        }
        if self.corpus.feats.is_empty() {
            self.say("corpus has no feats", cx);
            return;
        }
        let planner = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            crate::picker::Picker::new(
                crate::picker::PickKind::Feat,
                self.corpus.clone(),
                None,
                move |outcome, window, cx| match outcome {
                    crate::picker::PickerOutcome::Chosen(index) => {
                        planner
                            .update(cx, |v, cx| v.apply_feat(level, index, window, cx))
                            .ok();
                    }
                    crate::picker::PickerOutcome::Cancelled => {
                        planner
                            .update(cx, |v, cx| v.on_picker_done(window, cx))
                            .ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    fn apply_feat(
        &mut self,
        level: i64,
        index: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_picker_done(window, cx);
        let Some(mut branch) = self.branch.clone() else {
            return;
        };
        // The spec records feats by NAME; the picker answers with the
        // row index.
        let name = self
            .corpus
            .feats
            .iter()
            .find(|f| f.index == index)
            .map(|f| f.name.clone())
            .unwrap_or(index);
        let li = Self::ensure_level(&mut branch, level);
        let lc = &mut branch.progression.levels[li];
        lc.asi.clear();
        lc.feat = Some(name.clone());
        self.branch = Some(branch);
        self.touch_branch(cx);
        self.say(format!("level {level}: feat {name}"), cx);
    }

    /// `s`: open a picker over the cursor class entry's corpus subclass
    /// options (race-gated options filtered out).
    fn open_subclass_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.branch.clone() else {
            self.say("f forks a branch first", cx);
            return;
        };
        let Some((pos, _)) = self.cursor_class() else {
            return;
        };
        let class_name = branch.classes[pos].class.clone();
        let Some(options) = self.corpus.class(&class_name).map(|c| {
            c.subclasses
                .iter()
                .filter(|s| {
                    // Race-gated subclasses (bladesinging: "Elf or
                    // Half-Elf") only pick for eligible races.
                    race_prereq_ok(
                        &self.corpus,
                        &s.index,
                        &branch.race,
                        branch.subrace.as_deref(),
                    )
                })
                .map(|s| {
                    // The class row only references subclasses; the
                    // prerequisite prose lives on the full row.
                    let prereq = self
                        .corpus
                        .subclasses
                        .iter()
                        .find(|r| r.index == s.index)
                        .map(|r| r.prerequisite.clone())
                        .unwrap_or_default();
                    (
                        s.index.clone(),
                        s.name.clone(),
                        if prereq.is_empty() {
                            String::new()
                        } else {
                            format!("Prerequisite: {prereq}")
                        },
                    )
                })
                .collect::<Vec<_>>()
        }) else {
            return;
        };
        if options.is_empty() {
            self.say(format!("{class_name} has no subclasses"), cx);
            return;
        }
        let planner = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            crate::picker::Picker::with_rows(
                crate::picker::PickKind::Subclass,
                options,
                move |outcome, window, cx| match outcome {
                    crate::picker::PickerOutcome::Chosen(index) => {
                        planner
                            .update(cx, |v, cx| v.apply_subclass(pos, index, window, cx))
                            .ok();
                    }
                    crate::picker::PickerOutcome::Cancelled => {
                        planner
                            .update(cx, |v, cx| v.on_picker_done(window, cx))
                            .ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    fn apply_subclass(
        &mut self,
        pos: usize,
        index: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_picker_done(window, cx);
        let Some(mut branch) = self.branch.clone() else {
            return;
        };
        branch.classes[pos].subclass = Some(index.clone());
        self.branch = Some(branch);
        self.touch_branch(cx);
        self.say(format!("{index} subclass set (r re-executes)"), cx);
    }

    // ---- assertions (Phase 1 task 5) ----

    fn recheck_assertions(&mut self) {
        self.assert_broken.clear();
        let (Some(path), Some(base)) = (self.assert_path.as_ref(), self.base.as_ref()) else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        if let Ok(e) = blackletter_types::build::expect::parse_expect(&text) {
            self.assert_broken = blackletter_types::build::expect::diff(&self.corpus, base, &e);
        }
    }

    /// `x`: pin the current sheet as the assertion file (same format
    /// the CLI suite pins).
    fn pin_assertions(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.assert_path.clone() else {
            self.say("assertions need a SAVED sheet (save it first)", cx);
            return;
        };
        let Some(base) = self.base.clone() else {
            self.say("no sheet loaded", cx);
            return;
        };
        let json = serde_json::to_string_pretty(&blackletter_types::build::expect::snapshot(
            &self.corpus,
            &base,
        ))
        .expect("snapshot serializes");
        match std::fs::write(&path, json) {
            Ok(()) => {
                self.recheck_assertions();
                self.say(format!("assertions pinned: {}", path.display()), cx);
            }
            Err(e) => self.say(format!("pin failed: {e}"), cx),
        }
        cx.notify();
    }

    /// `shift-x`: remove the assertion file.
    fn unpin_assertions(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.assert_path.clone() else {
            self.say("no assertion file for this sheet", cx);
            return;
        };
        match std::fs::remove_file(&path) {
            Ok(()) => {
                self.assert_broken.clear();
                self.say(format!("assertions cleared: {}", path.display()), cx);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.assert_broken.clear();
                self.say("no assertion file to clear", cx);
            }
            Err(e) => self.say(format!("clear failed: {e}"), cx),
        }
        cx.notify();
    }
}

/// True when the class's Levels row grants an ASI at class level `l`.
/// The SRD's `ability_score_bonuses` is a CUMULATIVE count (wizard: 1
/// at levels 4..=7), so the ASI lands where the count increments.
/// First class level at which the subclass's own Levels rows start.
fn subclass_archetype_level(corpus: &Corpus, subclass_index: &str) -> Option<i64> {
    corpus
        .levels
        .iter()
        .filter(|l| {
            l.subclass
                .as_ref()
                .is_some_and(|s| s.index == subclass_index)
        })
        .map(|l| i64::from(l.level))
        .min()
}

/// Does the spec's race (and subrace) satisfy the subclass row's prose
/// race gate ("Elf or Half-Elf", "Mountain Dwarf")? An empty/absent
/// gate passes.
fn race_prereq_ok(
    corpus: &Corpus,
    subclass_index: &str,
    race: &str,
    subrace: Option<&str>,
) -> bool {
    let Some(sub) = corpus.subclasses.iter().find(|s| s.index == subclass_index) else {
        return true;
    };
    let Some(r) = corpus.race(race) else {
        return true;
    };
    let subrace = subrace.and_then(|w| corpus.subrace(w));
    let names: Vec<&str> = std::iter::once(r.name.as_str())
        .chain(std::iter::once(r.index.as_str()))
        .chain(
            subrace
                .iter()
                .flat_map(|s| [s.name.as_str(), s.index.as_str()]),
        )
        .collect();
    blackletter_types::database::grants::race_gate_ok(&sub.prerequisite, &names)
}

/// Expected known/spellbook count for one class entry (mirrors the
/// validator: cumulative Levels column, wizard prose spellbook 6+2(L-1)).
fn spell_expect(corpus: &Corpus, class_index: &str, levels: i64) -> usize {
    // Wizard mirrors the validator: the spellbook is prose (6 + 2 per
    // level above 1), and the Levels row's spells_known column is the
    // stale level-1 constant, not the growth curve.
    if class_index == "wizard" {
        6 + 2 * (levels as usize - 1)
    } else if let Some(n) = corpus
        .level_row(class_index, levels as i32)
        .and_then(|r| r.spellcasting.as_ref())
        .and_then(|sc| sc.spells_known)
    {
        usize::try_from(n).unwrap_or(0)
    } else {
        0
    }
}

/// Grow or shrink `picks` to `want`. Growth inserts at `off` (the
/// entry's positional slice) so later entries keep their slots; shrink
/// trims the tail, mirroring how `-` peels levels off the END of the
/// progression.
fn spell_fit(
    picks: &mut Vec<String>,
    off: usize,
    want: usize,
    list: &[&blackletter_types::database::spell::DatabaseSpell],
) {
    if picks.len() > want {
        picks.truncate(want);
    }
    spell_top_up(picks, off, want, list)
}

/// Insert missing spells from `list` into `picks` so its total reaches
/// `want`; insertion lands at `off` (the entry's positional slice),
/// never appended past later entries.
fn spell_top_up(
    picks: &mut Vec<String>,
    off: usize,
    want: usize,
    list: &[&blackletter_types::database::spell::DatabaseSpell],
) {
    let mut at = off.min(picks.len());
    for sp in list {
        if picks.len() >= want {
            break;
        }
        // Match tolerantly: sheet-rebuilt branches carry display-name
        // picks ("Burning Hands") while the corpus list is indexed.
        let have = picks.iter().any(|q| {
            blackletter_types::database::grants::name_eq(q, &sp.index)
                || blackletter_types::database::grants::name_eq(q, &sp.name)
        });
        if !have {
            picks.insert(at, sp.index.clone());
            at += 1;
        }
    }
}

fn corpus_asi_at(corpus: &Corpus, class_index: &str, level: i64) -> bool {
    let asb = |l: i64| {
        corpus
            .level_row(class_index, l as i32)
            .map_or(0, |r| r.ability_score_bonuses)
    };
    asb(level) > asb(level - 1)
}

/// Total cantrips/known the class expects at `levels` — mirroring the
/// engine's own expected-count logic (execute.rs): the Levels rows'
/// `cantrips_known`/`spells_known`, with the wizard's rule-driven
/// 6 + 2/level fallback the SRD rows don't carry. Classes the rows
/// can't speak for return 0 (no autofill; validation will say so).
fn corpus_spell_count(corpus: &Corpus, class_index: &str, levels: i64, spell_level: i64) -> usize {
    let sc = corpus
        .level_row(class_index, levels as i32)
        .and_then(|r| r.spellcasting.clone())
        .unwrap_or_default();
    match spell_level {
        0 => sc.cantrips_known.unwrap_or(0).max(0) as usize,
        _ => match sc.spells_known.filter(|n| *n > 0) {
            Some(n) => n.max(0) as usize,
            None if class_index == "wizard" => (6 + 2 * (levels - 1)).max(0) as usize,
            None => 0,
        },
    }
}

impl Focusable for PlannerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PlannerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base_line = match (&self.base, &self.spec) {
            (Some(c), Some(_)) => format!(
                "{} — level {} — {}",
                c.name,
                c.classes.total_level(),
                if self.reconstructed {
                    "reconstructed spec"
                } else {
                    "stored spec"
                }
            ),
            (Some(c), None) => format!("{} — no spec", c.name),
            (None, _) => "no sheet loaded".into(),
        };

        // The rail follows the branch when one is open (that's what
        // the cursor edits); the base shows through the diff.
        let mut rail = Vec::new();
        if let Some(spec) = self.rail_spec() {
            for (i, (label, _pos, _lvl)) in self.rail_entries(&spec).into_iter().enumerate() {
                let selected = i == self.sel;
                rail.push(
                    div()
                        .id(("rail", i))
                        .flex()
                        .gap_3()
                        .px_2()
                        .when(selected, |d| d.bg(theme::raised()))
                        .child(
                            div()
                                .w(gpui::px(28.))
                                .text_color(if selected {
                                    theme::accent()
                                } else {
                                    theme::faint()
                                })
                                .child(format!("{}", i + 1)),
                        )
                        .child(div().child(label)),
                );
            }
        }

        // Branch panel: spec summary + deltas (or the busy state).
        let branch_panel = match (&self.branch, self.busy) {
            (None, _) => div()
                .text_sm()
                .text_color(theme::faint())
                .child("no branch — f forks one; +/- level, j/k cursor, a/t/s edit; r re-executes"),
            (Some(b), true) => div()
                .text_sm()
                .child(format!("computing branch {} — hold on…", stack_label(b))),
            (Some(b), false) => {
                let mut rows = vec![
                    div()
                        .text_sm()
                        .child(format!("branch: {}", stack_label(b)))
                        .into_any_element(),
                ];
                if self.deltas.is_empty() && self.branch_char.is_some() {
                    rows.push(
                        div()
                            .text_sm()
                            .text_color(theme::faint())
                            .child("no meaningful differences")
                            .into_any_element(),
                    );
                }
                for (i, d) in self.deltas.iter().enumerate() {
                    rows.push(
                        div()
                            .id(("delta", i))
                            .flex()
                            .gap_3()
                            .px_2()
                            .child(
                                div()
                                    .w(gpui::px(160.))
                                    .text_color(theme::faint())
                                    .child(d.field.clone()),
                            )
                            .child(div().w(gpui::px(200.)).child(d.a.clone()))
                            .child(div().child(d.b.clone()))
                            .into_any_element(),
                    );
                }
                div().flex().flex_col().gap_1().children(rows)
            }
        };

        let base = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .track_focus(&self.focus_handle)
            .key_context(PLANNER_CTX)
            .on_action(cx.listener(|this, _: &PlannerFork, _, cx| this.fork(cx)))
            .on_action(cx.listener(|this, _: &PlannerDiscard, _, cx| this.discard(cx)))
            .on_action(cx.listener(|this, _: &PlannerRecompute, w, cx| this.recompute(w, cx)))
            .on_action(cx.listener(|this, _: &PlannerCommit, w, cx| this.commit(w, cx)))
            .on_action(cx.listener(|this, _: &PlannerLevelUp, _, cx| this.bump_level(1, cx)))
            .on_action(cx.listener(|this, _: &PlannerLevelDown, _, cx| this.bump_level(-1, cx)))
            .on_action(cx.listener(|this, _: &PlannerUp, _, cx| this.move_sel(-1, cx)))
            .on_action(cx.listener(|this, _: &PlannerDown, _, cx| this.move_sel(1, cx)))
            .on_action(cx.listener(|this, _: &PlannerAsi, w, cx| this.open_asi_picker(w, cx)))
            .on_action(cx.listener(|this, _: &PlannerFeat, w, cx| this.open_feat_picker(w, cx)))
            .on_action(
                cx.listener(|this, _: &PlannerSubclass, w, cx| this.open_subclass_picker(w, cx)),
            )
            .on_action(cx.listener(|this, _: &PlannerPin, _, cx| this.pin_assertions(cx)))
            .on_action(cx.listener(|this, _: &PlannerUnpin, _, cx| this.unpin_assertions(cx)))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .px_2()
                    .child(div().text_lg().child("Planner"))
                    .child(div().text_sm().text_color(theme::faint()).child(base_line)),
            )
            .child({
                let (color, line) = if !self.assert_broken.is_empty() {
                    (
                        theme::warn(),
                        format!(
                            "assertions: {} broken — {}",
                            self.assert_broken.len(),
                            self.assert_broken[0]
                        ),
                    )
                } else if self.assert_path.as_ref().is_some_and(|p| p.exists()) {
                    (
                        theme::good(),
                        "assertions hold (x re-pins, shift-x clears)".into(),
                    )
                } else if self.assert_path.is_some() {
                    (
                        theme::faint(),
                        "no assertions — x pins this sheet's current state".into(),
                    )
                } else {
                    (theme::faint(), "assertions need a saved sheet".into())
                };
                div().px_2().text_sm().text_color(color).child(line)
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_4()
                    .px_1()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .id("planner-rail")
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .flex()
                            .flex_col()
                            .gap_px()
                            .children(rail),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(branch_panel),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .text_sm()
                    .text_color(theme::faint())
                    .child(self.status.clone()),
            );
        // The picker overlay lives OUTSIDE the key-context div: gpui
        // walks ancestor contexts for unmatched keys, so the planner's
        // single-letter chords fire mid-typing otherwise (the "t" in
        // "int" reopened the feat picker — caught by test). Same
        // ruling as the wizard's Task 4.2 overlay.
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
    }
}

fn stack_label(spec: &BuildSpec) -> String {
    spec.classes
        .iter()
        .map(|e| format!("{} {}", e.class, e.levels))
        .collect::<Vec<_>>()
        .join(" / ")
}

/// One display row per character level: the class gain, plus subclass
/// and ASI/feat markers from the spec — alongside the (class-entry
/// position, running class level) the edit keys need.
fn rail_entries(corpus: &Corpus, spec: &BuildSpec) -> Vec<(String, usize, i64)> {
    let total: i64 = spec.classes.iter().map(|e| e.levels).sum();
    // Resolve the per-level class order (explicit or contiguous).
    let mut order: Vec<&str> = vec![spec.classes[0].class.as_str()];
    match &spec.progression.level_order {
        Some(o) => order.extend(o.iter().map(String::as_str)),
        None => {
            let mut left: Vec<(&str, i64)> = spec
                .classes
                .iter()
                .map(|e| (e.class.as_str(), e.levels))
                .collect();
            left[0].1 -= 1;
            for (name, n) in left.iter_mut() {
                while *n > 0 {
                    order.push(*name);
                    *n -= 1;
                }
            }
        }
    }
    // Per-class running level as we walk the order.
    let mut running: Vec<i64> = vec![0; spec.classes.len()];
    let mut rows = Vec::new();
    for (li, cls) in order.iter().enumerate().take(total as usize) {
        let pos = spec
            .classes
            .iter()
            .position(|e| e.class.as_str() == *cls)
            .unwrap_or(0);
        running[pos] += 1;
        let mut parts = vec![format!("{cls} {}", running[pos])];
        if let Some(entry) = spec.classes.get(pos)
            && let Some(sub) = &entry.subclass
            // The subclass marker lands on the class level the corpus
            // first carries the subclass's rows for (wizard 2, cleric 2,
            // fighter 3...).
            && corpus
                .levels_for(cls, Some(sub))
                .first()
                .is_some_and(|l| i64::from(l.level) == running[pos])
        {
            parts.push(format!("subclass {sub}"));
        }
        if let Some(lc) = spec
            .progression
            .levels
            .iter()
            .find(|lc| lc.level == (li + 1) as i64)
        {
            if let Some(f) = &lc.feat {
                parts.push(format!("feat {f}"));
            } else if !lc.asi.is_empty() {
                parts.push(format!(
                    "ASI {}",
                    lc.asi
                        .iter()
                        .map(|(k, v)| format!("+{v} {}", k.to_uppercase()))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        rows.push((parts.join("  ·  "), pos, running[pos]));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_types::build::{BuildSpec, ClassEntry};
    use blackletter_types::database::reference::Edition;
    use gpui::TestAppContext;

    fn test_corpus() -> Arc<Corpus> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
    }

    fn spec() -> BuildSpec {
        BuildSpec {
            name: "Testey".into(),
            race: "elf".into(),
            subrace: Some("high-elf".into()),
            classes: vec![ClassEntry {
                class: "wizard".into(),
                levels: 1,
                subclass: Some("evocation".into()),
            }],
            background: "acolyte".into(),
            scores: [
                ("str", 13),
                ("dex", 14),
                ("con", 15),
                ("int", 16),
                ("wis", 12),
                ("cha", 8),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            choices: blackletter_types::build::Choices {
                skills: ["arcana", "history"].map(String::from).to_vec(),
                equipment: ["quarterstaff", "component-pouch", "scholars-pack", "amulet"]
                    .map(String::from)
                    .to_vec(),
                ..Default::default()
            },
            spells: blackletter_types::build::SpellPicks {
                cantrips: ["fire-bolt", "light", "mage-hand"]
                    .map(String::from)
                    .to_vec(),
                known: [
                    "magic-missile",
                    "shield",
                    "detect-magic",
                    "burning-hands",
                    "charm-person",
                    "feather-fall",
                ]
                .map(String::from)
                .to_vec(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    thread_local! {
        static COMMIT: std::cell::RefCell<Option<Character>> =
            const { std::cell::RefCell::new(None) };
    }

    fn planner(cx: &mut TestAppContext) -> gpui::WindowHandle<PlannerView> {
        planner_with(cx, test_corpus())
    }

    fn planner_with(cx: &mut TestAppContext, c: Arc<Corpus>) -> gpui::WindowHandle<PlannerView> {
        cx.update(|cx| {
            cx.bind_keys(planner_keys());
            cx.bind_keys(crate::picker::picker_keys());
        });
        let window = cx.add_window(|_, cx| {
            PlannerView::new(
                c.clone(),
                move |ch, _w, _cx| COMMIT.with(|s| *s.borrow_mut() = Some(ch)),
                cx,
            )
        });
        window
            .update(cx, |view, window, cx| {
                window.focus(&view.focus_handle(cx), cx)
            })
            .unwrap();
        window
    }

    fn press(window: &gpui::WindowHandle<PlannerView>, key: &str, cx: &mut TestAppContext) {
        cx.simulate_keystrokes((*window).into(), key);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn forking_leveling_and_building_a_branch_diffs_against_the_sheet(cx: &mut TestAppContext) {
        let view = planner(cx);
        let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
        view.update(cx, |p, _w, cx| p.load(&base, None, cx))
            .unwrap();
        assert!(view.read_with(cx, |p, _| p.spec.is_some()).unwrap());
        press(&view, "f", cx);
        assert!(view.read_with(cx, |p, _| p.branch.is_some()).unwrap());
        for _ in 0..4 {
            press(&view, "+", cx);
        }
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(b.classes[0].levels, 5);
            assert!(
                b.progression.levels.iter().any(|lc| lc.level == 4),
                "ASI autofilled at 4"
            );
            assert!(b.spells.known.len() >= 7, "spellbook autofilled");
        })
        .unwrap();
        press(&view, "r", cx);
        view.update(cx, |p, _, _| {
            assert!(!p.busy, "compute settled");
            let bc = p.branch_char.clone().unwrap_or_else(|| {
                panic!("build failed: {}", p.status);
            });
            assert_eq!(bc.classes.total_level(), 5);
            assert!(!p.deltas.is_empty(), "diff populated");
            assert!(p.deltas.iter().any(|d| d.field == "level"));
        })
        .unwrap();
        press(&view, "c", cx);
        let committed = COMMIT.with(|s| s.borrow_mut().take());
        assert_eq!(committed.unwrap().classes.total_level(), 5);
    }

    #[gpui::test]
    fn cursor_edits_swap_an_asi_for_a_feat_and_cycle_the_subclass(cx: &mut TestAppContext) {
        let view = planner(cx);
        let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
        view.update(cx, |p, _w, cx| p.load(&base, None, cx))
            .unwrap();
        press(&view, "f", cx);
        for _ in 0..4 {
            press(&view, "+", cx);
        }
        // Cursor to character level 4 (the autofilled ASI row), swap it
        // for a feat: the SRD corpus's only feat is Grappler (STR 13).
        for _ in 0..3 {
            press(&view, "j", cx);
        }
        press(&view, "t", cx);
        // `t` opens the feat picker; enter takes the highlighted row.
        assert!(
            view.read_with(cx, |p, _| p.picker.is_some()).unwrap(),
            "t opened the feat picker"
        );
        press(&view, "enter", cx);
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            let lc = b
                .progression
                .levels
                .iter()
                .find(|lc| lc.level == 4)
                .unwrap();
            assert_eq!(lc.feat.as_deref(), Some("Grappler"), "feat pick landed");
            assert!(lc.asi.is_empty(), "ASI cleared by the feat");
        })
        .unwrap();
        press(&view, "r", cx);
        view.update(cx, |p, _, _| {
            let bc = p
                .branch_char
                .clone()
                .unwrap_or_else(|| panic!("build failed: {}", p.status));
            assert!(
                bc.feats.iter().any(|f| f.name == "Grappler"),
                "feat granted on the branch sheet"
            );
        })
        .unwrap();
        // `a` on the same level: the ability picker replaces the feat
        // with +2 to the filtered pick.
        press(&view, "a", cx);
        assert!(
            view.read_with(cx, |p, _| p.picker.is_some()).unwrap(),
            "a opened the ability picker"
        );
        press(&view, "i n t enter", cx);
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            let lc = b
                .progression
                .levels
                .iter()
                .find(|lc| lc.level == 4)
                .unwrap();
            assert_eq!(lc.asi.get("int").copied(), Some(2), "ability pick landed");
            assert!(lc.feat.is_none(), "the feat cleared by the ASI");
        })
        .unwrap();
        // Subclass picking on the same branch. The SRD publishes one
        // wizard school (Evocation), so the picker has one row — what
        // must be visible is that the pick landed and reported.
        press(&view, "s", cx);
        assert!(
            view.read_with(cx, |p, _| p.picker.is_some()).unwrap(),
            "s opened the subclass picker"
        );
        press(&view, "enter", cx);
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(b.classes[0].subclass.as_deref(), Some("evocation"));
            assert!(
                p.status.contains("subclass set"),
                "pick reported: {}",
                p.status
            );
            assert!(p.picker.is_none(), "the picker closed on the pick");
        })
        .unwrap();
    }

    #[gpui::test]
    fn x_pins_assertions_beside_the_sheet_and_edits_turn_them_red(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("blackletter-assert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sheet_path = dir.join("testey.json");
        let view = planner(cx);
        let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
        view.update(cx, |p, _w, cx| p.load(&base, Some(&sheet_path), cx))
            .unwrap();
        press(&view, "x", cx);
        let expect_path = dir.join("testey-expect.json");
        assert!(expect_path.exists(), "pin wrote the expect file");
        view.update(cx, |p, _, _| {
            assert!(p.assert_broken.is_empty(), "fresh pin holds")
        })
        .unwrap();
        // An edit that breaks a pin turns the line red on the next load.
        let mut bumped = base.clone();
        bumped.health.max += 5;
        view.update(cx, |p, _w, cx| p.load(&bumped, Some(&sheet_path), cx))
            .unwrap();
        view.update(cx, |p, _, _| {
            assert!(!p.assert_broken.is_empty(), "broken pin surfaces");
            assert!(p.assert_broken.iter().any(|m| m.starts_with("hp_total")));
        })
        .unwrap();
        press(&view, "shift-x", cx);
        assert!(!expect_path.exists(), "shift-x cleared the file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_subrace_level_prerequisite_resolves_against_the_subrace_row() {
        // SCAG battlerager's gate is "Mountain Dwarf": the parent race
        // (Dwarf) does NOT satisfy it, the SUBRACE row does. The
        // vendored SRD only ships hill-dwarf, so the gate is modeled
        // with that subrace (the pack corpus covers mountain-dwarf in
        // the CLI suite).
        let mut corpus = Corpus::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            Edition::Y2014,
        )
        .expect("vendored corpus loads");
        if let Some(ev) = corpus
            .subclasses
            .iter_mut()
            .find(|s| s.index == "evocation")
        {
            ev.prerequisite = "Hill Dwarf".into();
        }
        assert!(race_prereq_ok(
            &corpus,
            "evocation",
            "dwarf",
            Some("hill-dwarf")
        ));
        assert!(!race_prereq_ok(&corpus, "evocation", "dwarf", None));
        assert!(!race_prereq_ok(
            &corpus,
            "evocation",
            "elf",
            Some("high-elf")
        ));
    }

    #[gpui::test]
    fn multiclass_level_bumps_keep_level_order_and_stay_buildable(cx: &mut TestAppContext) {
        // The 2026-12-11 live-check hole: `+` grew classes[0] but left
        // progression.level_order stale, so every multiclass branch
        // rebuilt invalid. The order list must move in lockstep.
        let view = planner(cx);
        let s = BuildSpec {
            name: "McTest".into(),
            race: "human".into(),
            classes: vec![
                ClassEntry {
                    class: "wizard".into(),
                    levels: 3,
                    subclass: Some("evocation".into()),
                },
                ClassEntry {
                    class: "fighter".into(),
                    levels: 1,
                    subclass: None,
                },
            ],
            background: "acolyte".into(),
            scores: [
                ("str", 14),
                ("dex", 14),
                ("con", 14),
                ("int", 15),
                ("wis", 10),
                ("cha", 8),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            choices: blackletter_types::build::Choices {
                skills: ["arcana", "history"].map(String::from).to_vec(),
                equipment: ["quarterstaff", "component-pouch", "scholars-pack", "amulet"]
                    .map(String::from)
                    .to_vec(),
                ..Default::default()
            },
            spells: blackletter_types::build::SpellPicks {
                cantrips: ["fire-bolt", "light", "mage-hand"]
                    .map(String::from)
                    .to_vec(),
                known: [
                    "magic-missile",
                    "shield",
                    "detect-magic",
                    "burning-hands",
                    "charm-person",
                    "feather-fall",
                    "identify",
                    "illusory-script",
                    "jump",
                    "longstrider",
                ]
                .map(String::from)
                .to_vec(),
                ..Default::default()
            },
            progression: blackletter_types::build::Progression {
                level_order: Some(["wizard", "wizard", "fighter"].map(String::from).to_vec()),
                ..Default::default()
            },
            ..Default::default()
        };
        let base = execute_build(&test_corpus(), &s, Some(7)).expect("mc base builds");
        view.update(cx, |p, _w, cx| p.load(&base, None, cx))
            .unwrap();
        press(&view, "f", cx);
        press(&view, "+", cx);
        press(&view, "+", cx);
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(b.classes[0].levels, 5, "cursor-less + grows entry 0");
            let order = b.progression.level_order.clone().unwrap();
            assert_eq!(order.len(), 5, "order grew in lockstep: {order:?}");
            assert_eq!(order[4], "wizard");
            assert_eq!(b.classes[0].subclass.as_deref(), Some("evocation"));
            assert_eq!(b.spells.cantrips.len(), 4);
            assert_eq!(b.spells.known.len(), 14);
        })
        .unwrap();
        press(&view, "r", cx);
        view.update(cx, |p, _, _| {
            assert!(p.branch_char.is_some(), "branch builds: {}", p.status);
        })
        .unwrap();
        // Four peels from level 6: three wizard levels, then the
        // fighter's only level, which drops the entry and its order
        // mention outright.
        for _ in 0..4 {
            press(&view, "-", cx);
        }
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(b.classes.len(), 1, "fighter entry peeled away");
            assert_eq!(b.classes[0].levels, 2);
            assert_eq!(b.progression.level_order.clone().unwrap().len(), 1);
            assert_eq!(b.spells.cantrips.len(), 3, "spell counts shrink");
            assert_eq!(b.spells.known.len(), 8);
        })
        .unwrap();
        press(&view, "r", cx);
        view.update(cx, |p, _, _| {
            assert!(p.branch_char.is_some(), "peeled stack builds: {}", p.status)
        })
        .unwrap();
    }

    #[gpui::test]
    fn asi_autofill_tracks_the_sequence_and_the_score_cap(cx: &mut TestAppContext) {
        // Live check 2026-12-12 (mc_sorlock peel): autofill seeded its
        // ASI walk with each entry's TOTAL levels, so ASI levels came
        // out of class levels like 17..20 — the real ASI levels lost
        // their entries ("level 18 grants an ASI — the spec must give
        // feat or asi for it") and the retained ones were dropped.
        // Grow a level-1 wizard to 12: ASIs must land at 4/8/12, and
        // after peeling to 10 at 4/8, building both times. The cap
        // matters too: INT 16 -> 18 -> 20 -> 22 is rejected, so the
        // third ASI must spill to the next score below 20.
        let view = planner(cx);
        let base = execute_build(&test_corpus(), &spec(), Some(3)).expect("base builds");
        view.update(cx, |p, _w, cx| p.load(&base, None, cx))
            .unwrap();
        press(&view, "f", cx);
        for _ in 0..11 {
            press(&view, "+", cx);
        }
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(b.classes[0].levels, 12);
            let mut rows: Vec<i64> = b
                .progression
                .levels
                .iter()
                .filter(|lc| !lc.asi.is_empty() || lc.feat.is_some())
                .map(|lc| lc.level)
                .collect();
            rows.sort();
            assert_eq!(rows, vec![4, 8, 12], "ASI rows track the sequence");
            let third = b
                .progression
                .levels
                .iter()
                .find(|lc| lc.level == 12)
                .unwrap();
            assert!(
                third
                    .asi
                    .iter()
                    .all(|(k, v)| { b.scores.get(k).is_none_or(|base| base + v <= 20) }),
                "ASI respects the 20 cap: {:?}",
                third.asi
            );
        })
        .unwrap();
        press(&view, "r", cx);
        view.update(cx, |p, _, _| {
            assert!(p.branch_char.is_some(), "grown stack builds: {}", p.status)
        })
        .unwrap();
        for _ in 0..2 {
            press(&view, "-", cx);
        }
        view.update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(b.classes[0].levels, 10);
            let mut rows: Vec<i64> = b
                .progression
                .levels
                .iter()
                .filter(|lc| !lc.asi.is_empty() || lc.feat.is_some())
                .map(|lc| lc.level)
                .collect();
            rows.sort();
            assert_eq!(rows, vec![4, 8], "the ungranted ASI row is dropped");
        })
        .unwrap();
        press(&view, "r", cx);
        view.update(cx, |p, _, _| {
            assert!(p.branch_char.is_some(), "peeled stack builds: {}", p.status)
        })
        .unwrap();
    }

    #[gpui::test]
    fn subclass_race_prerequisite_gates_autofill_and_cycling(cx: &mut TestAppContext) {
        // TCE bladesinging's "Prerequisite: Elf or Half-Elf" modeled as
        // the subclass row's `prerequisite`. A gated race's branch must
        // (a) never cycle INTO the gated subclass via `s`, and (b) if
        // the archetype is forced (only option), rebuild with the
        // validator NAMING the violation.
        let mut corpus = Corpus::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            Edition::Y2014,
        )
        .expect("vendored corpus loads");
        if let Some(ev) = corpus
            .subclasses
            .iter_mut()
            .find(|s| s.index == "evocation")
        {
            ev.prerequisite = "Elf or Half-Elf".into();
        }
        let corpus = std::sync::Arc::new(corpus);
        // Base sheet is the (legal) high elf; the DWARF only appears as
        // a branch race mutation — execute_build enforces the gate, so
        // a dwarf+evocation base could not be built at all.
        let mut s = spec();
        s.classes[0].levels = 2;
        s.spells.known.extend(
            ["identify", "illusory-script"]
                .map(String::from)
                .into_iter(),
        );
        let base = execute_build(&corpus, &s, Some(7)).expect("elf wizard 2 builds");
        let window = planner_with(cx, corpus.clone());
        window
            .update(cx, |p, _w, cx| p.load(&base, None, cx))
            .unwrap();
        press(&window, "f", cx);
        window
            .update(cx, |p, _, _| {
                let mut b = p.branch.clone().unwrap();
                b.race = "dwarf".into();
                b.subrace = None;
                b.choices.race_cantrips.clear();
                b.choices.tools = ["smiths-tools"].map(String::from).to_vec();
                p.branch = Some(b);
            })
            .unwrap();
        press(&window, "+", cx); // to level 3: archetype prompt at 2
        window
            .update(cx, |p, _, _| {
                let b = p.branch.clone().unwrap();
                assert_eq!(
                    b.classes[0].subclass.as_deref(),
                    Some("evocation"),
                    "forced pick so validation can name the gate"
                );
            })
            .unwrap();
        press(&window, "r", cx);
        window
            .update(cx, |p, _, _| {
                assert!(
                    p.branch_char.is_none() && p.status.contains("requires prerequisite"),
                    "validator names the gate: {}",
                    p.status
                );
            })
            .unwrap();
        // `s` on an ungated race still cycles normally; on the dwarf
        // the gated option never enters the cycle list.
        window
            .update(cx, |_p, _, _| {
                let elf = spec();
                let dwarf = BuildSpec {
                    race: "dwarf".into(),
                    subrace: None,
                    ..spec()
                };
                assert!(race_prereq_ok(
                    &corpus,
                    "evocation",
                    &elf.race,
                    elf.subrace.as_deref()
                ));
                assert!(!race_prereq_ok(
                    &corpus,
                    "evocation",
                    &dwarf.race,
                    dwarf.subrace.as_deref()
                ));
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_discarded_branch_and_its_in_flight_build_leave_nothing_behind(cx: &mut TestAppContext) {
        let view = planner(cx);
        let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
        view.update(cx, |p, _w, cx| p.load(&base, None, cx))
            .unwrap();
        press(&view, "f", cx);
        press(&view, "+", cx);
        press(&view, "r", cx); // build in flight
        press(&view, "d", cx); // discard mid-flight
        view.update(cx, |p, _, _| {
            assert!(p.branch.is_none() && p.branch_char.is_none() && p.deltas.is_empty());
            assert!(!p.busy);
        })
        .unwrap();
    }
}
