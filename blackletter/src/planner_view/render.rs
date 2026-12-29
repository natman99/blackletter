//! Focusable + `Render` for the planner.

use super::*;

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
