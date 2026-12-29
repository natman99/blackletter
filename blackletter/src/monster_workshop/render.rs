//! The workshop's `Render` impl and its field hook.

use super::*;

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
