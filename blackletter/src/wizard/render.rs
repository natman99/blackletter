//! The render slice of `WizardView` (root: `wizard.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

/// The name field has no derived state to refresh on text change.
fn after_wiz_name_change(_this: &mut WizardView, _cx: &mut gpui::Context<WizardView>) {}

impl Render for WizardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.step();
        let picker_open = self.picker.is_some();
        let name_active = step == Step::Name && !picker_open;

        // Left rail: the step list with done/current markers.
        let rail: Vec<_> = self
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mark = if i < self.idx {
                    "✓"
                } else if i == self.idx {
                    "▸"
                } else {
                    " "
                };
                div()
                    .text_sm()
                    .text_color(if i == self.idx {
                        theme::text()
                    } else {
                        theme::dim()
                    })
                    .child(format!("{mark} {}", s.label()))
            })
            .collect();

        // Center: the current step's body.
        let body = match step {
            Step::Name => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_lg().child("What is the character's name?"))
                .child(
                    div()
                        .w(gpui::px(360.))
                        .child(FieldElement::new(cx.entity())),
                ),
            Step::Spells => {
                if picker_open {
                    div().child("")
                } else {
                    // Slot overview: one row per spell slot, grouped by
                    // prompt. Scrolls (the wizard class lists nine).
                    let names: std::collections::BTreeMap<&str, &str> = self
                        .class_prompts()
                        .iter()
                        .flat_map(|(p, _)| {
                            self.corpus
                                .class_spell_list(
                                    self.draft.class.as_deref().unwrap_or(""),
                                    p.spell_level(),
                                )
                                .into_iter()
                                .map(|sp| (sp.index.as_str(), sp.name.as_str()))
                        })
                        .collect();
                    let mut rows = Vec::new();
                    let mut gslot = 0usize;
                    for (gi, (p, need)) in self.class_prompts().iter().enumerate() {
                        let have = self.spell_len(*p);
                        rows.push(
                            div()
                                .id(("sphdr", gi))
                                .text_sm()
                                .text_color(theme::faint())
                                .pt_1()
                                .child(format!(
                                    "{} — {} of {need}",
                                    p.label().to_uppercase(),
                                    have
                                )),
                        );
                        let list: &[String] = match p {
                            SpellPrompt::Cantrips => &self.draft.cantrips,
                            SpellPrompt::Known => &self.draft.known,
                        };
                        for i in 0..*need {
                            let cursor = gslot == self.sel;
                            let filled = list.get(i);
                            let label = match filled {
                                Some(idx) => names
                                    .get(idx.as_str())
                                    .map(|n| (*n).to_string())
                                    .unwrap_or_else(|| idx.clone()),
                                None => "— empty —".into(),
                            };
                            rows.push(
                                div()
                                    .id(("slot", gslot))
                                    .px_2()
                                    .rounded_sm()
                                    .flex()
                                    .gap_3()
                                    .when(cursor, |d| d.bg(theme::raised()))
                                    .on_click(cx.listener(move |this, _, _window, _cx| {
                                        this.sel = gslot;
                                    }))
                                    .child(
                                        div()
                                            .w(gpui::px(24.))
                                            .text_color(theme::faint())
                                            .child(format!("{}", i + 1)),
                                    )
                                    .child(
                                        div()
                                            .when(filled.is_none(), |d| {
                                                d.text_color(theme::faint())
                                            })
                                            .child(label),
                                    )
                                    .when(cursor, |d| {
                                        d.child(
                                            div()
                                                .ml_auto()
                                                .text_xs()
                                                .text_color(theme::faint())
                                                .child(if filled.is_some() {
                                                    "space re-picks"
                                                } else {
                                                    "enter picks"
                                                }),
                                        )
                                    }),
                            );
                            gslot += 1;
                        }
                    }
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_lg().child("Spells"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::faint())
                                .child(self.spell_counts_status()),
                        )
                        .child(self.scrollable(div().gap_1()).children(rows))
                }
            }
            Step::Race | Step::Subrace | Step::Class | Step::Background => {
                if picker_open {
                    div().child("")
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(format!("Pick a {}.", step.label()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::faint())
                                .child("enter reopens the picker"),
                        )
                }
            }
            Step::Scores => {
                let pool = self.score_pool();
                let pool_s = pool
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join("  ");
                let rows: Vec<_> = Score::ALL_STR
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let selected = i == self.sel;
                        let v = self.draft.scores[i]
                            .map(|v| v.to_string())
                            .unwrap_or("—".into());
                        div()
                            .id(("score", i))
                            .px_2()
                            .py_0()
                            .rounded_sm()
                            .flex()
                            .gap_3()
                            .when(selected, |d| d.bg(theme::raised()))
                            .on_click(cx.listener(move |this, _, _window, _cx| {
                                this.sel = i;
                            }))
                            .child(
                                div()
                                    .w(gpui::px(70.))
                                    .text_color(theme::faint())
                                    .child(name.to_uppercase()),
                            )
                            .child(div().w(gpui::px(50.)).child(v))
                    })
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child("Assign the standard array"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::faint())
                            .child(format!("pool: {pool_s}")),
                    )
                    .child(self.scrollable(div()).children(rows))
            }
            Step::AbilityBonuses => {
                if self.custom_origin {
                    let rows: Vec<_> = Score::ALL_STR
                        .iter()
                        .enumerate()
                        .map(|(j, name)| {
                            let score = Score::ALL[j];
                            let cur = self
                                .draft
                                .custom_origin_bonuses
                                .iter()
                                .find(|b| b.score == score)
                                .map(|b| b.bonus);
                            let cursor = j == self.sel;
                            div()
                                .id(("cust", j))
                                .px_2()
                                .py_0()
                                .rounded_sm()
                                .flex()
                                .gap_3()
                                .when(cursor, |d| d.bg(theme::raised()))
                                .on_click(cx.listener(move |this, _, _window, _cx| {
                                    this.sel = j;
                                }))
                                .child(
                                    div()
                                        .w(gpui::px(110.))
                                        .text_color(theme::faint())
                                        .child(name.to_uppercase()),
                                )
                                .child(div().w(gpui::px(50.)).child(
                                    cur.map(|b| format!("+{b}")).unwrap_or_else(|| "—".into()),
                                ))
                        })
                        .collect();
                    div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child(format!(
                        "Custom origin (TCE) — reassign {:?} onto different scores",
                        self.increase_pool()
                    )))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::faint())
                            .child("j/k move · space cycles the row (+1/+2/off) · c back to normal · enter checks"),
                    )
                    .child(self.scrollable(div()).children(rows))
                } else {
                    let opts = self.ability_bonus_options().unwrap_or_default();
                    let rows: Vec<_> = if opts.from.options.is_empty() {
                        // Fixed-bonus race: informational rows only.
                        let mut names: Vec<(String, i64)> = Vec::new();
                        if let Some(r) = self
                            .draft
                            .race
                            .as_deref()
                            .and_then(|ri| self.corpus.race(ri))
                        {
                            for b in &r.ability_bonuses {
                                names.push((b.ability_score.name.clone(), b.bonus));
                            }
                        }
                        if let Some(si) = self.draft.subrace.as_deref()
                            && let Some(sub) = self.corpus.subrace(si)
                        {
                            for b in &sub.ability_bonuses {
                                names.push((b.ability_score.name.clone(), b.bonus));
                            }
                        }
                        names
                            .into_iter()
                            .enumerate()
                            .map(|(j, (name, bonus))| {
                                div()
                                    .id(("fixedbonus", j))
                                    .px_2()
                                    .py_0()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        div()
                                            .w(gpui::px(110.))
                                            .text_color(theme::faint())
                                            .child(name),
                                    )
                                    .child(div().w(gpui::px(50.)).child(format!("+{bonus}")))
                            })
                            .collect()
                    } else {
                        opts.from
                            .options
                            .iter()
                            .enumerate()
                            .map(|(j, o)| {
                                let picked =
                                    self.draft.ability_bonuses.contains(&o.ability_score.index);
                                let cursor = j == self.sel;
                                div()
                                    .id(("bonus", j))
                                    .px_2()
                                    .py_0()
                                    .rounded_sm()
                                    .flex()
                                    .gap_3()
                                    .when(cursor, |d| d.bg(theme::raised()))
                                    .on_click(cx.listener(move |this, _, _window, _cx| {
                                        this.sel = j;
                                    }))
                                    .child(div().w(gpui::px(24.)).child(if picked {
                                        "x"
                                    } else {
                                        ""
                                    }))
                                    .child(
                                        div()
                                            .w(gpui::px(110.))
                                            .text_color(theme::faint())
                                            .child(o.ability_score.name.clone()),
                                    )
                                    .child(div().w(gpui::px(50.)).child(format!("+{}", o.bonus)))
                            })
                            .collect()
                    };
                    div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div().text_lg().child(if opts.choose > 0 {
                        format!("Racial ability bonuses — choose {}", opts.choose)
                    } else {
                        "Racial ability bonuses (fixed)".into()
                    }),
                )
                .child(
                    div().text_sm().text_color(theme::faint()).child(if opts.choose > 0 {
                        "j/k move · space toggles · enter confirms · c for TCE custom origin"
                    } else {
                        "enter continues · c for TCE custom origin"
                    }),
                )
                .child(self.scrollable(div()).children(rows))
                }
            }
            Step::Choice(i) => {
                let opts = self.pending_options();
                let opt = opts.get(i).cloned().unwrap_or_default();
                let cands = opt.candidates();
                let selected = self.draft.choices.get(i).cloned().unwrap_or_default();
                let granted = granted_indexes(self.corpus.as_ref(), &self.draft);
                let rows: Vec<_> = cands
                    .iter()
                    .enumerate()
                    .map(|(j, cand)| {
                        let is_sel = selected.contains(&j);
                        let cursor = j == self.sel;
                        let have = granted.contains(&cand.index);
                        div()
                            .id(("cand", j))
                            .px_2()
                            .rounded_sm()
                            .when(cursor, |d| d.bg(theme::raised()))
                            .when(have, |d| d.text_color(theme::disabled()))
                            .on_click(cx.listener(move |this, _, _window, _cx| {
                                this.sel = j;
                            }))
                            .child(format!(
                                "{} {}{}",
                                if have {
                                    "[✕]"
                                } else if is_sel {
                                    "[x]"
                                } else {
                                    "[ ]"
                                },
                                if cand.quantity > 1 {
                                    format!("{} ×{}", cand.name, cand.quantity)
                                } else {
                                    cand.name.clone()
                                },
                                if have { " — already gained" } else { "" }
                            ))
                    })
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child(opt.desc.clone()))
                    .child(div().text_sm().text_color(theme::faint()).child(format!(
                        "choose {} — j/k move · space toggles · enter confirms",
                        opt.choose
                    )))
                    .child(self.scrollable(div()).children(rows))
            }
            Step::Confirm => {
                let lines = summary(&self.corpus, &self.draft);
                let missing = self.missing();
                let gate = if missing.is_empty() {
                    div()
                } else {
                    div()
                        .text_sm()
                        .text_color(theme::accent())
                        .child(format!("still needed: {}", missing.join(" · ")))
                };
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().child(if missing.is_empty() {
                        "Ready"
                    } else {
                        "Not ready yet"
                    }))
                    .child(gate)
                    .child(
                        self.scrollable(div())
                            .children(lines.into_iter().map(|l| div().text_sm().child(l))),
                    )
            }
        };

        let base = div()
        .track_focus(&self.focus_handle)
        .key_context(if picker_open {
            crate::picker::PICKER_CTX
        } else if name_active {
            crate::dungeon_view::FIELD_CTX
        } else {
            WIZARD_CTX
        })
        .size_full()
        .flex()
        .gap_3()
        .p_2()
        .bg(theme::surface())
        .text_color(theme::text())
        .on_action(
            cx.listener(|this, _: &WizardNext, window, cx| match this.step() {
                Step::Name => {
                    let name = this.field.text().to_string();
                    if name.trim().is_empty() {
                        this.say("a name is required", cx);
                        return;
                    }
                    this.draft.name = name;
                    this.advance(window, cx);
                }
                Step::Scores => {
                    if this.draft.scores.iter().all(Option::is_some) {
                        this.advance(window, cx);
                    } else {
                        this.say("assign all six scores first", cx);
                    }
                }
                Step::AbilityBonuses => {
                    if this.custom_origin {
                        if this.custom_allocation_valid() {
                            this.advance(window, cx);
                        } else {
                            let pool = this.increase_pool();
                            this.say(
                                format!(
                                    "custom origin: assign {pool:?} to different scores — space cycles rows, enter checks"
                                ),
                                cx,
                            );
                        }
                    } else {
                        let need =
                            this.ability_bonus_options().map(|o| o.choose).unwrap_or(0);
                        let got = this.draft.ability_bonuses.len() as i64;
                        if got == need {
                            this.advance(window, cx);
                        } else if got > need {
                            this.say(
                                format!(
                                    "too many: {got} selected, only {need} needed — space unselects"
                                ),
                                cx,
                            );
                        } else {
                            this.say(
                                format!(
                                    "not enough yet: {got} of {need} selected — j/k move, space toggles a row, then enter"
                                ),
                                cx,
                            );
                        }
                    }
                }
                Step::Choice(i) => {
                    let opts = this.pending_options();
                    let need = opts.get(i).map(|o| o.choose).unwrap_or(0);
                    let got = this
                        .draft
                        .choices
                        .get(i)
                        .map(|s| s.len() as i64)
                        .unwrap_or(0);
                    if got == need {
                        this.advance(window, cx);
                    } else if got > need {
                        this.say(
                            format!(
                                "too many: {got} selected, only {need} needed — space unselects"
                            ),
                            cx,
                        );
                    } else {
                        this.say(
                            format!(
                                "not enough yet: {got} of {need} selected — j/k move, space toggles a row, then enter"
                            ),
                            cx,
                        );
                    }
                }
                Step::Confirm => this.finish(window, cx),
                Step::Spells => {
                    // All slots filled: enter continues the wizard.
                    // Otherwise enter acts on the highlighted slot.
                    if this.first_empty_slot().is_none() {
                        this.advance(window, cx);
                    } else if let Some((p, idx)) = this.slot_at(this.sel) {
                        this.open_slot_picker(p, idx, window, cx);
                    }
                }
                Step::Race | Step::Subrace | Step::Class | Step::Background => {
                    if this.picker.is_none() {
                        let kind = match this.step() {
                            Step::Race => PickKind::Race,
                            Step::Subrace => PickKind::Subrace,
                            Step::Class => PickKind::Class,
                            _ => PickKind::Background,
                        };
                        this.open_picker(kind, window, cx);
                    }
                }
            }),
        )
        .on_action(cx.listener(|this, _: &WizardBack, window, cx| this.back(window, cx)))
        .on_action(cx.listener(|this, _: &WizardUp, _window, cx| {
            this.move_sel(-1, cx);
        }))
        .on_action(cx.listener(|this, _: &WizardDown, _window, cx| {
            this.move_sel(1, cx);
        }))
        .on_action(cx.listener(|this, _: &WizardToggle, window, cx| {
            if matches!(this.step(), Step::Spells) {
                // space = edit the highlighted slot even when every
                // slot is filled (enter would advance instead).
                if this.picker.is_none()
                    && let Some((p, idx)) = this.slot_at(this.sel)
                {
                    this.open_slot_picker(p, idx, window, cx);
                }
                return;
            }
            if matches!(this.step(), Step::Choice(_)) {
                this.toggle_choice(cx);
            } else if matches!(this.step(), Step::AbilityBonuses) {
                if this.custom_origin {
                    this.cycle_custom_bonus(cx);
                } else {
                    this.toggle_ability_bonus(cx);
                }
            }
        }))
        .on_action(cx.listener(|this, _: &WizardCustom, window, cx| {
            if this.step() != Step::AbilityBonuses {
                return;
            }
            this.custom_origin = !this.custom_origin;
            if this.custom_origin {
                // Custom origin replaces the whole trait: the choice
                // picks go away, and the allocation starts from the
                // race's own default mapping.
                this.draft.ability_bonuses.clear();
                if this.draft.custom_origin_bonuses.is_empty() {
                    this.draft.custom_origin_bonuses = this.default_allocation();
                }
            } else {
                this.draft.custom_origin_bonuses.clear();
            }
            this.sel = 0;
            this.enter_step(window, cx);
        }))
        .on_action(cx.listener(|this, _: &WizardCycleDown, _window, cx| {
            this.cycle_score(-1, cx);
        }))
        .on_action(cx.listener(|this, _: &WizardCycleUp, _window, cx| {
            this.cycle_score(1, cx);
        }))
        .on_action(cx.listener(|this, _: &WizardClearScore, _window, cx| {
            if this.step() == Step::Scores {
                this.draft.scores[this.sel] = None;
                this.say(
                    format!(
                        "{} cleared · pool: {}",
                        Score::ALL_STR[this.sel].to_uppercase(),
                        this.score_pool()
                            .iter()
                            .map(|v| v.to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    cx,
                );
            }
        }))
        .on_action(cx.listener(|this, _: &WizardCancel, window, cx| {
            this.cancel(window, cx);
        }))
        .on_action(cx.listener(|this, _: &FieldSubmit, window, cx| {
            // The name field's enter is the same advance as WizardNext.
            this.on_action_submit(window, cx);
        }))
        .on_action(cx.listener(|this, _: &crate::field::FieldBackspace, _, cx| {
            this.field_mut().backspace();
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::field::FieldDelete, _, cx| {
            this.field_mut().delete_forward();
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _, cx| {
            this.field_mut().delete_word_back();
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::field::FieldLeft, _, cx| {
            this.field_mut().step_caret(-1);
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::field::FieldRight, _, cx| {
            this.field_mut().step_caret(1);
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &FieldCancel, window, cx| {
            // The name step's field IS the step: escape there must
            // leave the wizard, not just "cancel" an edit that has
            // no other meaning (live complaint: esc did nothing).
            if this.step() == Step::Name {
                this.cancel(window, cx);
            } else {
                this.say("field edit cancelled", cx);
            }
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w(gpui::px(150.))
                .children(rail),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(body),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .px_2()
                .py_1()
                .bg(theme::surface_alt())
                .text_xs()
                .text_color(theme::faint())
                .child(
                    self.status
                        .clone()
                        .unwrap_or_else(|| "new character wizard".into()),
                ),
        )
        // Pickers paint last, over a dim scrim (Task 4.2 ruling).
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
        });

        // Selection/clipboard chords for the name field (FIELD_CTX);
        // Backspace/Delete/Left/Right are wired explicitly above.
        crate::field_key_actions!(base, cx, after_wiz_name_change)
    }
}

impl WizardView {
    /// Shared enter path for the name step (FieldSubmit == WizardNext).
    pub(super) fn on_action_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step() == Step::Name {
            let name = self.field.text().to_string();
            if name.trim().is_empty() {
                self.say("a name is required", cx);
                return;
            }
            self.draft.name = name;
        }
        self.advance(window, cx);
    }
}
