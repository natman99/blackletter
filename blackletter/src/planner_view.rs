//! Workshop Planner (workshop plan, Phase 1): the 1–20 spec rail and
//! the A/B branch diff. The character's `BuildSpec` (stored on the
//! sheet, or reconstructed from it) renders as a level-by-level rail;
//! `f` forks the spec into an ephemeral branch, `+`/`-` walk the
//! branch's total level, `r` re-executes the branch on a BACKGROUND
//! executor (the GUI thread never builds), and the meaningful-changes
//! diff lands side-by-side. `c` commits the branch character to the
//! sheet in one undo snapshot; `d` discards it.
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
        PlannerLevelDown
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
            on_commit: Box::new(on_commit),
        }
    }

    /// Load the planner from the live sheet character. Keeps an
    /// in-flight branch across re-entry: only the base refreshes, and
    /// only when the sheet character actually changed.
    pub fn load(&mut self, c: &Character, cx: &mut Context<Self>) {
        let same = self.base.as_ref().is_some_and(|b| {
            b.name == c.name && b.classes.total_level() == c.classes.total_level()
        });
        if same {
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
        self.say("branch forked — +/- set its level, r re-executes", cx);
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

    /// Nudge the branch's total level. ASI levels and the wizard-style
    /// spellbook growth are auto-filled deterministically (bumps to the
    /// highest base; alphabetically-first new spells from the class
    /// list) so the spec stays VALID against the Levels rows — the
    /// branch is a theorycraft scaffold, and the user edits the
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
            // The first class entry carries the gain (single-class
            // scaffold; interleaved orders are edited in Phase 2).
            branch.classes[0].levels += delta;
        } else {
            for e in branch.classes.iter_mut().rev() {
                let take = e.levels.min(-delta);
                e.levels -= take;
                if e.levels == 0 {
                    // keep the stack well-formed: drop emptied entries
                }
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

    /// Fill ASI entries and spellbook growth the validation demands.
    fn autofill(&mut self, branch: &mut BuildSpec) {
        let class_name = branch.classes[0].class.clone();
        let class_levels = branch.classes[0].levels;
        let asi_levels: Vec<i64> = (1..=class_levels)
            .filter(|l| corpus_asi_at(&self.corpus, &class_name, *l))
            .collect();
        branch
            .progression
            .levels
            .retain(|lc| asi_levels.contains(&lc.level));
        for l in asi_levels {
            if branch.progression.levels.iter().any(|lc| lc.level == l) {
                continue;
            }
            // +2 to the highest base score, deterministic.
            let best = branch
                .scores
                .iter()
                .max_by_key(|(_, v)| **v)
                .map(|(k, _)| k.clone())
                .unwrap_or_else(|| "str".to_string());
            branch
                .progression
                .levels
                .push(blackletter_types::build::LevelChoice {
                    level: l,
                    asi: [(best, 2)].into_iter().collect(),
                    ..Default::default()
                });
        }
        branch.progression.levels.sort_by_key(|lc| lc.level);
        // Subclass: if the branch now crosses the archetype level and
        // the spec carries no pick, take the class's first corpus
        // option (deterministic scaffold; the rail shows it and the
        // user re-picks by editing the spec in Phase 2).
        if branch.classes[0].subclass.is_none() {
            let archetype_level = corpus_archetype_level(&self.corpus, class_name.as_str());
            let pick = archetype_level
                .filter(|al| branch.classes[0].levels >= *al)
                .and_then(|_| {
                    self.corpus
                        .class(class_name.as_str())
                        .and_then(|c| c.subclasses.first())
                        .map(|s| s.index.clone())
                });
            if pick.is_some() {
                branch.classes[0].subclass = pick;
            }
        }
        // Spellbook growth: top up known/cantrips to what the Levels
        // rows expect, alphabetically from the class list.
        let expect = |spell_level: i64| -> usize {
            corpus_spell_count(&self.corpus, &class_name, class_levels, spell_level)
        };
        for (picks, level) in [
            (&mut branch.spells.cantrips, 0i64),
            (&mut branch.spells.known, 1i64),
        ] {
            let want = expect(level);
            if picks.len() >= want {
                continue;
            }
            let list = self.corpus.class_spell_list(&class_name, level);
            for sp in list {
                if picks.len() >= want {
                    break;
                }
                if !picks.contains(&sp.index) {
                    picks.push(sp.index.clone());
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
}

/// True when the class's Levels row grants an ASI at class level `l`.
/// The SRD's `ability_score_bonuses` is a CUMULATIVE count (wizard: 1
/// at levels 4..=7), so the ASI lands where the count increments.
fn corpus_asi_at(corpus: &Corpus, class_index: &str, level: i64) -> bool {
    let asb = |l: i64| {
        corpus
            .level_row(class_index, l as i32)
            .map_or(0, |r| r.ability_score_bonuses)
    };
    asb(level) > asb(level - 1)
}

/// The class level where the subclass choice lands (first level the
/// subclass rows exist for, across the class's options).
fn corpus_archetype_level(corpus: &Corpus, class_index: &str) -> Option<i64> {
    let class = corpus.class(class_index)?;
    let first = class.subclasses.first().and_then(|s| {
        let rows = corpus.levels_for(class_index, Some(&s.index));
        rows.first().map(|l| i64::from(l.level))
    })?;
    (first > 1).then_some(first)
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

        // The 1–20 rail from the base spec.
        let mut rail = Vec::new();
        if let Some(spec) = &self.spec {
            for (i, row) in rail_rows(&self.corpus, spec).into_iter().enumerate() {
                rail.push(
                    div()
                        .id(("rail", i))
                        .flex()
                        .gap_3()
                        .px_2()
                        .child(
                            div()
                                .w(gpui::px(28.))
                                .text_color(theme::faint())
                                .child(format!("{}", i + 1)),
                        )
                        .child(div().child(row)),
                );
            }
        }

        // Branch panel: spec summary + deltas (or the busy state).
        let branch_panel = match (&self.branch, self.busy) {
            (None, _) => div()
                .text_sm()
                .text_color(theme::faint())
                .child("no branch — f forks one; +/- set its level; r re-executes"),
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

        div()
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
            .child(
                div()
                    .flex()
                    .gap_4()
                    .px_2()
                    .child(div().text_lg().child("Planner"))
                    .child(div().text_sm().text_color(theme::faint()).child(base_line)),
            )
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
            )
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
/// and ASI/feat markers from the spec.
fn rail_rows(corpus: &Corpus, spec: &BuildSpec) -> Vec<String> {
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
        rows.push(parts.join("  ·  "));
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
                ("str", 8),
                ("dex", 14),
                ("con", 15),
                ("int", 16),
                ("wis", 12),
                ("cha", 10),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            choices: blackletter_types::build::Choices {
                skills: ["arcana", "history"].map(String::from).to_vec(),
                equipment: ["quarterstaff", "component-pouch", "scholars-pack"]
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
        cx.update(|cx| cx.bind_keys(planner_keys()));
        let c = test_corpus();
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
        view.update(cx, |p, _w, cx| p.load(&base, cx)).unwrap();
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
    fn a_discarded_branch_and_its_in_flight_build_leave_nothing_behind(cx: &mut TestAppContext) {
        let view = planner(cx);
        let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
        view.update(cx, |p, _w, cx| p.load(&base, cx)).unwrap();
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
