//! The diff slice of `PlannerView` (root: `planner_view.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl PlannerView {
    pub(super) fn recompute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn rebuild_diff(&mut self) {
        self.deltas.clear();
        if let (Some(a), Some(b)) = (&self.base, &self.branch_char) {
            self.deltas = diff_characters(a, b);
        }
    }

    pub(super) fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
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
    pub(super) fn rail_spec(&self) -> Option<BuildSpec> {
        self.branch.clone().or_else(|| self.spec.clone())
    }

    /// One entry per character level: label, class-entry position, and
    /// that class's running level at this row.
    pub(super) fn rail_entries(&self, spec: &BuildSpec) -> Vec<(String, usize, i64)> {
        rail_entries(&self.corpus, spec)
    }

    /// (class position, class level) at the cursor, from the branch.
    pub(super) fn cursor_class(&self) -> Option<(usize, i64)> {
        let branch = self.branch.as_ref()?;
        self.rail_entries(branch)
            .get(self.sel)
            .map(|&(_, pos, lvl)| (pos, lvl))
    }

    pub(super) fn touch_branch(&mut self, cx: &mut Context<Self>) {
        self.branch_gen += 1;
        self.branch_char = None;
        self.deltas.clear();
        self.say("branch edited — r re-executes", cx);
    }

    /// Focus the planner *before* the closing picker entity is
    /// released: gpui clears window focus when the focused entity is
    /// dropped, and that drop lands after the update frame (the
    /// wizard's picker-close finding — reclaiming afterwards loses).
    pub(super) fn on_picker_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.picker = None;
        cx.notify();
    }

    pub(super) fn show_picker(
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
}
