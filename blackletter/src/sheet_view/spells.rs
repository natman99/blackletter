//! The spells slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    /// Slot meters (classic + pact), sorted by level then pact-last.
    pub(super) fn slot_rows(&self) -> Vec<(String, i64, bool)> {
        let mut out: Vec<(String, i64, bool)> = self
            .doc
            .character
            .meters
            .meters
            .keys()
            .filter_map(|name| {
                let (pact, rest) = match name.strip_prefix("pact_slot_") {
                    Some(l) => (true, l),
                    None => (false, name.strip_prefix("spell_slot_")?),
                };
                Some((name.clone(), rest.parse().unwrap_or(0), pact))
            })
            .collect();
        out.sort_by_key(|(_, l, pact)| (*l, *pact));
        out
    }

    /// Spell names sorted by (level, name) — the row order after the slots.
    pub(super) fn spell_rows(&self) -> Vec<(String, i64)> {
        let mut out: Vec<(String, i64)> = self
            .doc
            .character
            .spells
            .spells
            .iter()
            .map(|(name, s)| (name.clone(), s.level))
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
        out
    }

    pub(super) fn toggle_spell_row(&mut self, cx: &mut Context<Self>) {
        let Some((name, _)) = self.spell_rows().get(self.sel).cloned() else {
            return;
        };
        let prepared_caster = matches!(
            self.doc.character.casting_mechanic(),
            Some(CastingMechanic::Prepared) | Some(CastingMechanic::PreparedWithSpellbook)
        );
        if !prepared_caster {
            self.report("spontaneous caster: no prepared toggles", cx);
            return;
        }
        self.doc.edit(|c| {
            if let Some(s) = c.spells.spells.get_mut(&name) {
                s.prepared = !s.prepared;
            }
        });
        let prep = self.doc.character.spells.spells[&name].prepared;
        self.report(
            format!("{name} {}", if prep { "prepared" } else { "unprepared" }),
            cx,
        );
    }

    /// `t` in Spells: spend a slot, start concentration if the spell needs it.
    pub(super) fn cast_spell(&mut self, cx: &mut Context<Self>) {
        let spells = self.spell_rows();
        let Some((name, level)) = spells.get(self.sel).cloned() else {
            return;
        };
        let (conc, dc) = {
            let s = &self.doc.character.spells.spells[&name];
            (s.concentration, self.doc.character.save_dc())
        };
        // Which meter the cast WILL drain (spend_spell_slot prefers spell
        // before pact) — recorded on success so `z` restores the right one.
        let spell_name = format!("spell_slot_{level}");
        let drained = if level > 0
            && self
                .doc
                .character
                .meters
                .meters
                .get(&spell_name)
                .is_some_and(|m| m.check())
        {
            spell_name
        } else {
            format!("pact_slot_{level}")
        };
        let cast = self.doc.try_edit(|c| {
            if level > 0 && !c.spend_spell_slot(level) {
                return Err(());
            }
            if conc {
                c.start_concentration(&name, dc);
            }
            Ok(())
        });
        if cast.is_ok() && level > 0 {
            self.last_cast_slot = Some(drained);
        }
        if cast.is_ok() {
            self.report(
                format!(
                    "cast {name}{}",
                    if conc {
                        format!(" — concentrating (DC {dc})")
                    } else {
                        String::new()
                    }
                ),
                cx,
            );
        } else {
            self.report(format!("no L{level} slots left for {name}"), cx);
        }
    }

    /// CANTRIPS / LEVEL n group header (design-language.md §5): the
    /// level's slot meters merge into the header — right-aligned pip
    /// circles + `(left/total)` counter — instead of living as rows.
    pub(super) fn spell_header(&self, level: i64, slots: &[(String, i64, bool)]) -> AnyElement {
        let title = if level == 0 {
            "CANTRIPS".to_string()
        } else {
            format!("LEVEL {level}")
        };
        let meters: Vec<&(String, i64, bool)> =
            slots.iter().filter(|(_, l, _)| *l == level).collect();
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight(600.))
                    .text_color(theme::muted())
                    .child(title),
            )
            .when(!meters.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .children(meters.into_iter().map(|(name, _, pact)| {
                            let Some(m) = self.doc.character.meters.meters.get(name) else {
                                return div().into_any_element();
                            };
                            let left = m.slot_number - m.spent;
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .when(*pact, |d| {
                                    d.child(
                                        div().text_xs().text_color(theme::muted()).child("pact"),
                                    )
                                })
                                .children((0..m.slot_number).map(|k| {
                                    div()
                                        .size(gpui::px(8.))
                                        .rounded_full()
                                        .when(k < left, |d| d.bg(theme::arcane()))
                                        .when(k >= left, |d| {
                                            d.border_1().border_color(theme::border_strong())
                                        })
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::muted())
                                        .child(format!("({left}/{})", m.slot_number)),
                                )
                                .into_any_element()
                        })),
                )
            })
            .into_any_element()
    }

    pub(super) fn spells_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let prepared_caster = matches!(
            c.casting_mechanic(),
            Some(CastingMechanic::Prepared) | Some(CastingMechanic::PreparedWithSpellbook)
        );
        let slots = self.slot_rows();
        let spells = self.spell_rows();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut prev_level: Option<i64> = None;
        for (j, (name, level)) in spells.iter().enumerate() {
            if prev_level != Some(*level) {
                prev_level = Some(*level);
                rows.push(self.spell_header(*level, &slots));
            }
            let s = &c.spells.spells[name];
            let mark = if *level == 0 {
                "c"
            } else if prepared_caster {
                if s.prepared { "P" } else { "-" }
            } else {
                "k"
            };
            let mut trailing = Vec::new();
            // Saving-throw spells get their own pill (the corpus dc_type
            // lands in SpellType::Saving on the sheet spell).
            if let blackletter_types::sheet::spells::SpellType::Saving { dc_type, .. } =
                s.spell_type
            {
                trailing.push(Self::pill(format!("{dc_type} save"), theme::arcane()));
            }
            if s.concentration {
                trailing.push(Self::pill("conc".into(), theme::warn()));
            }
            if s.ritual {
                trailing.push(Self::pill("ritual".into(), theme::arcane()));
            }
            rows.push(self.row_gutter(
                j,
                Some((
                    mark,
                    match mark {
                        "P" => theme::good(),
                        "c" => theme::arcane(),
                        _ => theme::subtext(),
                    },
                )),
                name.clone(),
                trailing,
                cx,
            ));
            if self.expanded == Some((Section::Spells, j)) {
                rows.push(Self::drawer(("spell-desc", j), s.desc.clone()));
            }
        }
        let mech = match c.casting_mechanic() {
            Some(CastingMechanic::Prepared) => "prepared",
            Some(CastingMechanic::PreparedWithSpellbook) => "prepared (spellbook)",
            Some(CastingMechanic::Known) => "known",
            None => "no spellcasting",
        };
        // Casting subheader (design-language.md §5): mono stats left,
        // legend muted right.
        self.section_frame(
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(design::MONO)
                            .text_sm()
                            .child(format!("casting: {mech}  save DC {}", c.save_dc())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::muted())
                            .child("[P] prepared  [k] known  [c] cantrip"),
                    )
                    .into_any_element(),
            ),
            rows,
            vec![],
        )
    }

    /// The fifteen SRD conditions (PHB appendix A), in a fixed picker order.
    pub(super) const KIND_ROWS: [ConditionKind; 15] = [
        ConditionKind::Blinded,
        ConditionKind::Charmed,
        ConditionKind::Deafened,
        ConditionKind::Exhaustion,
        ConditionKind::Frightened,
        ConditionKind::Grappled,
        ConditionKind::Incapacitated,
        ConditionKind::Invisible,
        ConditionKind::Paralyzed,
        ConditionKind::Petrified,
        ConditionKind::Poisoned,
        ConditionKind::Prone,
        ConditionKind::Restrained,
        ConditionKind::Stunned,
        ConditionKind::Unconscious,
    ];

    pub(super) fn delete_spell_row(&mut self, cx: &mut Context<Self>) {
        let spells = self.spell_rows();
        let Some((name, _)) = spells.get(self.sel).cloned() else {
            self.report("select a spell row to remove", cx);
            return;
        };
        if self.armed_delete == Some(self.sel) {
            self.armed_delete = None;
            let removed = self
                .doc
                .try_edit(|c| Ok::<_, ()>(c.spells.spells.remove(&name).is_some()));
            self.report(
                match removed {
                    Ok(true) => format!("{name} removed from the spellbook (ctrl-z to undo)"),
                    _ => "nothing to remove".to_string(),
                },
                cx,
            );
            self.sel = self.sel.min(self.rows().saturating_sub(1));
        } else {
            self.armed_delete = Some(self.sel);
            self.report(format!("D again to remove {name}"), cx);
        }
    }

    /// `R` on a spell row: swap a subclass expanded-table spell for a
    /// legal replacement (Clockwork Magic's clause). Offered only when
    /// the spell sits in an expanded table AND `database::grants`
    /// models that subclass's replacement rule — the same refuse-
    /// rather-than-guess contract the build executor keeps.
    pub(super) fn on_swap_spell(
        &mut self,
        _: &SwapSpell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section != Section::Spells {
            self.report("R replaces a subclass table spell (Spells tab)", cx);
            return;
        }
        let Some((name, _)) = self.spell_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — pickers disabled", cx);
            return;
        };
        // Which subclass's expanded table granted this spell?
        let owner = self
            .doc
            .character
            .classes
            .classes
            .iter()
            .filter(|cl| !cl.subclass.is_empty())
            .find_map(|cl| {
                corpus.subclasses.iter().find(|s| {
                    s.index == cl.subclass
                        && s.spells.iter().any(|e| {
                            name_eq(&e.spell.index, &name) || name_eq(&e.spell.name, &name)
                        })
                })
            });
        let Some(sub) = owner else {
            self.report(
                format!("`{name}` is not a subclass expanded-table spell"),
                cx,
            );
            return;
        };
        let Some(grant) = grant_for(&sub.name) else {
            self.report(
                format!(
                    "{}'s expanded table has no modeled replacement rule",
                    sub.name
                ),
                cx,
            );
            return;
        };
        let from_level = self.doc.character.spells.spells[&name].level;
        let lib = self.library.read(cx).clone();
        let on_sheet: Vec<String> = self.doc.character.spells.spells.keys().cloned().collect();
        let learned = |n: &str| on_sheet.iter().any(|x| name_eq(x, n));
        let mut rows: Vec<(String, String, String)> = Vec::new();
        for sp in &corpus.spells {
            let classes: Vec<String> = sp.classes.iter().map(|c| c.index.clone()).collect();
            if sp.level != from_level
                || !grant.covers_spell(sp.level, &sp.school.index, &classes)
                || learned(&sp.name)
                || learned(&sp.index)
            {
                continue;
            }
            rows.push((
                sp.index.clone(),
                format!("{} — L{}", sp.name, sp.level),
                format!("{} · replaces {name}", sp.school.name),
            ));
        }
        for sp in lib.spells.values() {
            let classes: Vec<String> = sp
                .classes
                .iter()
                .map(|c| format!("{c:?}").to_lowercase())
                .collect();
            let school = format!("{:?}", sp.school);
            if sp.level != from_level
                || !grant.covers_spell(sp.level, &school, &classes)
                || learned(&sp.name)
            {
                continue;
            }
            rows.push((
                Library::custom_index(&sp.name),
                format!("{} — L{} [custom]", sp.name, sp.level),
                format!("{school} · replaces {name}"),
            ));
        }
        if rows.is_empty() {
            self.report(
                format!(
                    "no legal replacement for {name} (level {from_level}, lists {:?}, schools {:?})",
                    grant.lists,
                    grant.schools.unwrap_or(&[])
                ),
                cx,
            );
            return;
        }
        rows.sort_by(|a, b| a.1.cmp(&b.1));
        let from = name.clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Spell,
                rows,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.finish_spell_swap(&from, outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            format!("replace {name}: filter, enter picks, esc cancels"),
            cx,
        );
        cx.notify();
    }

    /// The swap picker's answer: trade the table spell for the chosen
    /// replacement and RECORD it on the sheet, so later retroactive
    /// table grants (level-up) do not resurrect the traded-away spell.
    pub(super) fn finish_spell_swap(
        &mut self,
        from: &str,
        outcome: PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        window.focus(&self.focus_handle, cx);
        let PickerOutcome::Chosen(index) = outcome else {
            self.report("swap cancelled", cx);
            cx.notify();
            return;
        };
        let Some(corpus) = self.corpus.clone() else {
            cx.notify();
            return;
        };
        let prepared_caster = matches!(
            self.doc.character.casting_mechanic(),
            Some(CastingMechanic::Prepared) | Some(CastingMechanic::PreparedWithSpellbook)
        );
        let replacement = if let Some(custom) = index.strip_prefix("custom:") {
            self.library.read(cx).spells.get(custom).cloned()
        } else {
            corpus
                .spells
                .iter()
                .find(|s| s.index == index)
                .cloned()
                .and_then(|db| {
                    blackletter_types::sheet::spells::Spell::try_from_database(
                        db,
                        &self.doc.character,
                    )
                    .ok()
                })
        };
        let Some(mut sp) = replacement else {
            self.report(format!("replacement `{index}` no longer resolves"), cx);
            cx.notify();
            return;
        };
        sp.prepared = prepared_caster || sp.level == 0;
        let to = if index.starts_with("custom:") {
            sp.name.clone()
        } else {
            index.clone()
        };
        let from_key = from.to_string();
        let label = sp.name.clone();
        self.doc.edit(move |c| {
            c.spells.spells.remove(&from_key.clone());
            c.spells.spells.insert(sp.name.clone(), sp);
            c.expanded_swaps
                .push(blackletter_types::sheet::ExpandedSwap { from: from_key, to });
        });
        self.report(format!("swapped {from} for {label} (ctrl-z to undo)"), cx);
        cx.notify();
    }
}
