//! The picks slice of `PlannerView` (root: `planner_view.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl PlannerView {
    /// Index of the cursor level's `LevelChoice`, creating it if the
    /// spec hasn't recorded that level yet.
    pub(super) fn ensure_level(branch: &mut BuildSpec, level: i64) -> usize {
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
    pub(super) fn open_asi_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn apply_asi(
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
    pub(super) fn open_feat_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn apply_feat(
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
    pub(super) fn open_subclass_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn apply_subclass(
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

    pub(super) fn recheck_assertions(&mut self) {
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
    pub(super) fn pin_assertions(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn unpin_assertions(&mut self, cx: &mut Context<Self>) {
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
