//! Level-up overlay (plan Task 5.2): one level, step-wizard shaped.
//!
//! The engine (`blackletter_types::sheet::levelup`) computes the plan;
//! this view walks the player through the choices the plan cannot make
//! for them: HP gain (fixed or rolled), the subclass at the class's
//! archetype level, then a confirm. The ASI decision is NOT made here:
//! when the level grants one, the outcome flags `asi_granted` and the
//! owner chains the feat picker (which leads with an ASI row opening
//! the ASI menu) — the level only applies once that decision lands,
//! so a level-up can never strand an unspent ASI. Picker-shaped: its
//! own key context (`LevelUp`) so sheet chords never leak in, and the
//! owner paints it over a scrim. The owner applies the outcome through
//! one undo snapshot.

use crate::theme;
use gpui::{
    App, Context, FocusHandle, Focusable, KeyBinding, Render, Window, actions, div, prelude::*,
};

use blackletter_types::database::corpus::Corpus;
use blackletter_types::database::grants::{name_eq, race_gate_ok};
use blackletter_types::sheet::Character;
use blackletter_types::sheet::levelup::{LevelUpPlan, plan_level_up, roll_hp_gain};

pub const LEVELUP_CTX: &str = "LevelUp";

actions!(
    levelup,
    [
        LevelUpNext,
        LevelUpUp,
        LevelUpDown,
        LevelUpRoll,
        LevelUpFixed,
        LevelUpCancel
    ]
);

/// Keys the overlay answers.
#[must_use]
pub fn levelup_keys() -> Vec<KeyBinding> {
    let ctx = Some(LEVELUP_CTX);
    vec![
        KeyBinding::new("enter", LevelUpNext, ctx),
        KeyBinding::new("k", LevelUpUp, ctx),
        KeyBinding::new("up", LevelUpUp, ctx),
        KeyBinding::new("j", LevelUpDown, ctx),
        KeyBinding::new("down", LevelUpDown, ctx),
        KeyBinding::new("r", LevelUpRoll, ctx),
        KeyBinding::new("f", LevelUpFixed, ctx),
        KeyBinding::new("escape", LevelUpCancel, ctx),
    ]
}

/// The overlay's answer to the sheet that opened it.
pub enum LevelUpOutcome {
    Apply {
        hp_gain: i64,
        subclass: Option<(String, String)>,
        /// True when this level granted an ASI. The owner must then
        /// chain the feat picker (ASI row first) and only apply the
        /// level once a feat or ASI distribution is chosen — cancelling
        /// that chain cancels the whole level-up.
        asi_granted: bool,
    },
    Cancelled,
}

type OutcomeFn = Box<dyn FnMut(LevelUpOutcome, &mut Window, &mut App) + Send>;

/// The steps this plan needs; HP and Confirm are always present.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Hp,
    Subclass,
    Confirm,
}

pub struct LevelUpView {
    plan: LevelUpPlan,
    /// e.g. "fighter 1" — the class row this level-up belongs to.
    label: String,
    steps: Vec<Step>,
    step: usize,
    /// HP step: rolled value (die, total); `use_roll` picks it over fixed.
    rolled: Option<(i64, i64)>,
    use_roll: bool,
    /// Subclass step: selection into `plan.subclass_options`.
    sub_sel: usize,
    focus_handle: FocusHandle,
    on_outcome: Option<OutcomeFn>,
}

impl LevelUpView {
    /// The plan for `class_pos`'s next level, or `None` at level 20 or
    /// when the class has no corpus level rows.
    #[must_use]
    pub fn plan_for(
        corpus: &Corpus,
        c: &Character,
        class_pos: usize,
    ) -> Option<(LevelUpPlan, i64)> {
        let cl = c.classes.classes.get(class_pos)?;
        let con_mod = c.effective_scores().con.modifier();
        let mut plan = plan_level_up(
            corpus,
            &cl.class,
            cl.get_level(),
            Some(&cl.subclass),
            con_mod,
        )?;
        // The engine's option list is the class row's subclasses with no
        // race gate (live check 2026-12-12: a high elf's level-2 wizard
        // was offered Bladesinging, which is legal, but a human would be
        // offered it too). The sheet knows the race, so gate here with
        // the same matcher the validator and planner use.
        let names = race_gate_names(corpus, c.race.as_ref());
        plan.subclass_options.retain(|(idx, _)| {
            corpus
                .subclasses
                .iter()
                .find(|s| s.index == *idx)
                .is_none_or(|s| race_gate_ok(&s.prerequisite, &names))
        });
        Some((plan, con_mod))
    }

    pub fn new(
        plan: LevelUpPlan,
        label: String,
        on_outcome: impl FnMut(LevelUpOutcome, &mut Window, &mut App) + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut steps = vec![Step::Hp];
        if !plan.subclass_options.is_empty() {
            steps.push(Step::Subclass);
        }
        steps.push(Step::Confirm);
        Self {
            plan,
            label,
            steps,
            step: 0,
            rolled: None,
            use_roll: false,
            sub_sel: 0,
            focus_handle: cx.focus_handle(),
            on_outcome: Some(Box::new(on_outcome)),
        }
    }

    fn hp_gain(&self) -> i64 {
        match (self.use_roll, self.rolled) {
            (true, Some((_, total))) => total,
            _ => self.plan.hp_fixed,
        }
    }

    fn roll(&mut self) {
        self.rolled = Some(roll_hp_gain(&self.plan));
        self.use_roll = true;
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step + 1 < self.steps.len() {
            self.step += 1;
            cx.notify();
            return;
        }
        let Some(mut cb) = self.on_outcome.take() else {
            return;
        };
        let subclass = if self.steps.contains(&Step::Subclass) {
            self.plan.subclass_options.get(self.sub_sel).cloned()
        } else {
            None
        };
        cb(
            LevelUpOutcome::Apply {
                hp_gain: self.hp_gain(),
                subclass,
                asi_granted: self.plan.asi_points > 0,
            },
            window,
            cx,
        );
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut cb) = self.on_outcome.take() {
            cb(LevelUpOutcome::Cancelled, window, cx);
        }
    }

    fn move_sel(&mut self, delta: isize) {
        if self.steps[self.step] == Step::Subclass {
            let n = self.plan.subclass_options.len().max(1) as isize;
            self.sub_sel = (self.sub_sel as isize + delta).rem_euclid(n) as usize;
        }
    }

    fn step_name(step: Step) -> &'static str {
        match step {
            Step::Hp => "hit points",
            Step::Subclass => "subclass",
            Step::Confirm => "confirm",
        }
    }
}

impl Focusable for LevelUpView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for LevelUpView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let here = self.steps[self.step];
        let rail: Vec<_> = self
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                div()
                    .text_color(if i == self.step {
                        theme::text()
                    } else {
                        theme::border_strong()
                    })
                    .child(Self::step_name(*s).to_string())
            })
            .collect();

        let body = match here {
            Step::Hp => {
                let roll_line = match self.rolled {
                    Some((die, total)) => {
                        format!(
                            "rolled d{}: {die} -> +{total} (f reverts to fixed)",
                            self.plan.hit_die_max
                        )
                    }
                    None => format!("r rolls the d{} + CON", self.plan.hit_die_max),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(format!(
                        "HP gain: fixed +{} {}",
                        self.plan.hp_fixed,
                        if self.use_roll { "" } else { "(current)" }
                    ))
                    .child(format!(
                        "{} {}",
                        roll_line,
                        if self.use_roll { "(current)" } else { "" }
                    ))
                    .child("enter continues")
            }
            Step::Subclass => {
                let rows: Vec<_> = self
                    .plan
                    .subclass_options
                    .iter()
                    .enumerate()
                    .map(|(i, (_, name))| {
                        let text = if i == self.sub_sel {
                            format!("> {name}")
                        } else {
                            format!("  {name}")
                        };
                        div()
                            .id(("sub-row", i))
                            .px_2()
                            .rounded_sm()
                            .when(i == self.sub_sel, |d| d.bg(theme::raised()))
                            .when(i != self.sub_sel, |d| d.text_color(theme::faint()))
                            .child(text)
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child("choose the archetype (j/k move):")
                    .child(div().flex().flex_col().children(rows))
                    .child("enter continues")
            }
            Step::Confirm => {
                let mut lines = vec![
                    format!("{} -> level {}", self.label, self.plan.new_level),
                    format!("HP +{}", self.hp_gain()),
                ];
                if self.steps.contains(&Step::Subclass)
                    && let Some((_, name)) = self.plan.subclass_options.get(self.sub_sel)
                {
                    lines.push(format!("subclass: {name}"));
                }
                if self.plan.asi_points > 0 {
                    lines.push(format!(
                        "ASI: pick a feat or ability bumps after ({} point(s))",
                        self.plan.asi_points
                    ));
                }
                if !self.plan.feature_names.is_empty() {
                    lines.push(format!("grants: {}", self.plan.feature_names.join(", ")));
                }
                let known = self.plan.spells_known_gain + self.plan.cantrips_known_gain;
                if known > 0 {
                    lines.push(format!(
                        "spells/cantrips known +{known} — pick them in the Spells section"
                    ));
                }
                lines.push("enter applies · esc cancels".into());
                div().flex().flex_col().gap_1().children(lines)
            }
        };

        div()
            .track_focus(&self.focus_handle)
            .key_context(LEVELUP_CTX)
            .w(gpui::px(560.))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_lg()
            .bg(theme::surface_alt())
            .border_1()
            .border_color(theme::border_strong())
            .text_color(theme::text())
            .child(div().text_sm().text_color(theme::faint()).child(format!(
                "LEVEL UP {} — {}",
                self.label,
                Self::step_name(here)
            )))
            .child(div().flex().gap_2().text_xs().children(rail))
            .child(body)
            .on_action(cx.listener(|this, _: &LevelUpNext, window, cx| {
                this.advance(window, cx);
            }))
            .on_action(cx.listener(|this, _: &LevelUpUp, _window, cx| {
                this.move_sel(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &LevelUpDown, _window, cx| {
                this.move_sel(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &LevelUpRoll, _window, cx| {
                this.roll();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &LevelUpFixed, _window, cx| {
                // `f` reverts a rolled HP gain to the fixed value.
                this.use_roll = false;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &LevelUpCancel, window, cx| {
                this.cancel(window, cx);
            }))
    }
}

/// Every name the sheet's race can answer a subclass prerequisite with.
/// A sheet stores the COMBINED race ("High Elf", "Mountain Dwarf"), so a
/// gate written against the parent ("Elf or Half-Elf", "Dwarf") needs the
/// corpus subrace row and its parent race pulled in too.
#[must_use]
pub fn race_gate_names<'a>(
    corpus: &'a Corpus,
    race: Option<&'a blackletter_types::sheet::race::Race>,
) -> Vec<&'a str> {
    let mut names: Vec<&'a str> = Vec::new();
    let Some(r) = race else { return names };
    names.push(r.name.as_str());
    let eq = |s: &str| name_eq(s, &r.name);
    if let Some(sub) = corpus
        .subraces
        .iter()
        .find(|s| s.index == r.name || eq(&s.name))
    {
        names.push(sub.name.as_str());
        names.push(sub.index.as_str());
        if let Some(par) = corpus.races.iter().find(|x| x.index == sub.race.index) {
            names.push(par.name.as_str());
            names.push(par.index.as_str());
        }
    } else if let Some(par) = corpus
        .races
        .iter()
        .find(|x| eq(&x.name) || x.index == r.name)
    {
        names.push(par.name.as_str());
        names.push(par.index.as_str());
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_types::database::reference::Edition;
    use blackletter_types::sheet::race::Race;

    fn corpus() -> Corpus {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads")
    }

    #[test]
    fn a_sheets_subrace_name_answers_a_parent_race_gate() {
        // Sheets store the COMBINED race name, so a parent-race gate
        // (SCAG's battlerager: "Dwarf") must still resolve for a hill or
        // mountain dwarf — and must NOT resolve for a human.
        let c = corpus();
        let high = Race::new("High Elf");
        let names = race_gate_names(&c, Some(&high));
        assert!(names.contains(&"Elf"), "parent race reachable: {names:?}");
        assert!(
            race_gate_ok("Elf or Half-Elf", &names),
            "a parent-race gate resolves for a high elf: {names:?}"
        );
        let human = Race::new("Human");
        let names = race_gate_names(&c, Some(&human));
        assert!(
            !race_gate_ok("Elf or Half-Elf", &names),
            "a human must not pass: {names:?}"
        );
    }
}
