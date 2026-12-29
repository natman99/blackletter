//! The companions slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn companion_rows(&self) -> Vec<(String, String)> {
        self.doc
            .character
            .companions
            .companions
            .iter()
            .map(|k| (k.index.clone(), k.name.clone()))
            .collect()
    }

    /// One action row per summoning SPELL this caster could bring
    /// something with right now. The forms that share a spell are one
    /// choice — a familiar is one creature, not the whole list — so the
    /// row is per spell, and `g` reshapes what lands into any other form
    /// the caster is allowed to take.
    pub(super) fn companion_cast_rows(&self) -> Vec<(String, String)> {
        let Some(corpus) = self.corpus.as_ref() else {
            return Vec::new();
        };
        let c = &self.doc.character;
        let held: Vec<&str> = c
            .companions
            .companions
            .iter()
            .filter_map(|k| k.spell.as_deref())
            .collect();
        let mut seen: Vec<&str> = Vec::new();
        let mut out: Vec<(String, String)> = Vec::new();
        for def in corpus.companions.iter() {
            let Some(spell) = def.spell.as_deref() else {
                continue;
            };
            if held.contains(&spell) || seen.contains(&spell) {
                continue;
            }
            if !blackletter_types::build::companion_available(corpus, c, def) {
                continue;
            }
            seen.push(spell);
            let name = corpus
                .spell(spell)
                .map_or_else(|| spell.to_string(), |s| s.name.clone());
            out.push((spell.to_string(), format!("cast {name} — bring a form")));
        }
        out
    }

    pub(super) fn companion_def(
        &self,
        index: &str,
    ) -> Option<&blackletter_types::database::companion::DatabaseCompanion> {
        self.corpus.as_ref()?.companion(index)
    }

    pub(super) fn companion_stats(&self, index: &str) -> Option<CompanionStats> {
        let def = self.companion_def(index)?;
        let k = self.doc.character.companions.get(index)?;
        Some(CompanionStats::compute(
            self.corpus.as_ref()?,
            def,
            k,
            &self.doc.character,
        ))
    }

    pub(super) fn companions_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.companion_rows();
        let mut out: Vec<AnyElement> = Vec::new();
        for (i, (index, name)) in rows.iter().enumerate() {
            let entry = self.doc.character.companions.get(index);
            let count = entry.map_or(1, |k| k.count);
            let summoned = entry.is_some_and(|k| k.summoned);
            let suffix = if count > 1 {
                format!(" x{count}")
            } else {
                String::new()
            };
            // Charges ride the row: the Features tab shows its pips
            // without a fold-out, and a summon limit the owner can't
            // see is a summon limit the owner will forget.
            let charges = match entry {
                Some(k) if !k.meters.meters.is_empty() => {
                    let mut names: Vec<&String> = k.meters.meters.keys().collect();
                    names.sort();
                    names
                        .iter()
                        .map(|n| {
                            let m = &k.meters.meters[*n];
                            format!(
                                " · {n} {}/{}",
                                m.slot_number.saturating_sub(m.spent),
                                m.slot_number
                            )
                        })
                        .collect::<String>()
                }
                _ => String::new(),
            };
            let (label, pills) = match self.companion_stats(index) {
                Some(st) => {
                    let down = st.hp_current <= 0;
                    let hurt = st.hp_current < st.hp_max;
                    let hp_color = if down {
                        theme::danger()
                    } else if hurt {
                        theme::warn()
                    } else {
                        theme::good()
                    };
                    (
                        format!("{name}{suffix}{charges} — AC {}", st.ac),
                        vec![
                            Self::pill(format!("{} hp", st.hp_current), hp_color),
                            Self::pill(format!("{} {}", st.size, st.creature_type), theme::muted()),
                            Self::pill(
                                if summoned { "on the field" } else { "away" }.to_string(),
                                if summoned {
                                    theme::accent()
                                } else {
                                    theme::dim()
                                },
                            ),
                        ],
                    )
                }
                None => (name.clone(), Vec::new()),
            };
            out.push(self.row_gutter(
                i,
                summoned.then_some(("s", theme::accent())),
                label,
                pills,
                cx,
            ));
            if self.expanded == Some((Section::Companions, i)) {
                out.push(Self::drawer(
                    ("companion-block", i),
                    self.companion_drawer(index),
                ));
            }
        }
        for (j, (_, label)) in self.companion_cast_rows().into_iter().enumerate() {
            out.push(self.action_row(rows.len() + j, label, cx));
        }
        let on_field = self
            .doc
            .character
            .companions
            .companions
            .iter()
            .filter(|k| k.summoned)
            .count();
        self.section_frame(
            Some(
                div()
                    .text_sm()
                    .child(format!(
                        "companions {}   on the field {}",
                        rows.len(),
                        on_field
                    ))
                    .into_any_element(),
            ),
            out,
            vec![],
        )
    }

    /// The full block: the SRD numbers the engine derives, the command
    /// rule in words, the meters, and the actions this companion has at
    /// the owner's current level.
    pub(super) fn companion_drawer(&self, index: &str) -> String {
        use std::fmt::Write as _;
        let Some(corpus) = self.corpus.as_ref() else {
            return "corpus unavailable — no numbers to show".to_string();
        };
        let Some(def) = self.companion_def(index) else {
            return format!("no corpus definition row for {index:?}");
        };
        let Some(k) = self.doc.character.companions.get(index) else {
            return String::new();
        };
        let c = &self.doc.character;
        let st = CompanionStats::compute(corpus, def, k, c);
        let signed = |n: i64| {
            if n < 0 {
                format!("{n}")
            } else {
                format!("+{n}")
            }
        };
        let mut s = String::new();
        let mut speeds = vec![format!("walk {} ft.", st.speed)];
        for (word, v) in [("fly", st.fly), ("swim", st.swim), ("climb", st.climb)] {
            if let Some(v) = v {
                speeds.push(format!("{word} {v} ft."));
            }
        }
        let _ = writeln!(
            s,
            "{} {} · AC {} · {} of {} hp · {}",
            st.size,
            st.creature_type,
            st.ac,
            st.hp_current,
            st.hp_max,
            speeds.join(", ")
        );
        let _ = writeln!(
            s,
            "abilities {}   passive Perception {}",
            st.ability_scores
                .iter()
                .map(|(sc, v)| format!("{sc} {v}"))
                .collect::<Vec<_>>()
                .join(" "),
            st.passive_perception
        );
        if !st.saves.is_empty() {
            let _ = writeln!(
                s,
                "saves {}",
                st.saves
                    .iter()
                    .map(|(sc, v)| format!("{sc} {}", signed(*v)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        if !st.skills.is_empty() {
            let _ = writeln!(
                s,
                "skills {}",
                st.skills
                    .iter()
                    .map(|(sk, v)| format!("{sk} {}", signed(*v)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        if st.darkvision_ft > 0 {
            let _ = writeln!(s, "darkvision {} ft.", st.darkvision_ft);
        }
        if !st.damage_immunities.is_empty() {
            let _ = writeln!(
                s,
                "immune to {} damage",
                st.damage_immunities
                    .iter()
                    .map(|d| format!("{d:?}").to_lowercase())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !st.condition_immunities.is_empty() {
            let _ = writeln!(
                s,
                "can't be {} ",
                st.condition_immunities
                    .iter()
                    .map(|k| k.to_string().to_lowercase())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if def.primal_bond {
            let _ = writeln!(
                s,
                "primal bond: add your proficiency bonus to any check or save it makes"
            );
        }
        if def.cannot_attack {
            let _ = writeln!(
                s,
                "it can't attack, but it can take other actions as normal"
            );
        }
        let _ = writeln!(s, "command: {}", Self::command_words(&def.command));
        if let Some(sum) = &def.summon {
            let cost = match sum.action {
                blackletter_types::database::companion::ActionKind::Action => "an action",
                blackletter_types::database::companion::ActionKind::Bonus => "a bonus action",
                blackletter_types::database::companion::ActionKind::Reaction => "a reaction",
                blackletter_types::database::companion::ActionKind::Special => "no action cost",
            };
            let _ = writeln!(
                s,
                "summoning: {cost} within {} ft.{}",
                sum.range_ft,
                sum.meter
                    .as_ref()
                    .map_or_else(String::new, |m| format!(" (spends {m})"))
            );
        }
        let mut meters: Vec<&String> = k.meters.meters.keys().collect();
        meters.sort();
        for name in meters {
            let m = &k.meters.meters[name];
            let gate = blackletter_types::sheet::companion::meter_gate(def, name)
                .map_or_else(String::new, |at| format!(", {} {}+", def.class.index, at));
            let _ = writeln!(
                s,
                "{name}: {}/{} charges ({}{})",
                m.slot_number.saturating_sub(m.spent),
                m.slot_number,
                if m.restore.long_rest {
                    "long rest"
                } else if m.restore.short_rest {
                    "short rest"
                } else {
                    "no rest reset"
                },
                gate
            );
        }
        for a in blackletter_types::sheet::companion::actions_available(corpus, def, k, c) {
            let cost = match a.kind {
                blackletter_types::database::companion::ActionKind::Action => "",
                blackletter_types::database::companion::ActionKind::Bonus => " (bonus)",
                blackletter_types::database::companion::ActionKind::Reaction => " (reaction)",
                blackletter_types::database::companion::ActionKind::Special => "",
            };
            let mut parts: Vec<String> = Vec::new();
            if let Some(f) = &a.to_hit {
                parts.push(format!("{} to hit", signed(CompanionStats::eval(f, k, c))));
            }
            let dmg = a
                .damage
                .iter()
                .map(|d| {
                    let bonus = CompanionStats::eval(&d.bonus, k, c);
                    let dice = if d.dice.is_empty() {
                        String::new()
                    } else {
                        d.dice.clone()
                    };
                    let extra = if bonus == 0 || d.dice.is_empty() {
                        String::new()
                    } else {
                        signed(bonus)
                    };
                    let kind = d.damage_type.map_or_else(String::new, |t| {
                        format!(" {}", format!("{t:?}").to_lowercase())
                    });
                    let forced = if d.save.is_some() {
                        "target saves, otherwise "
                    } else {
                        ""
                    };
                    format!("{forced}{dice}{extra}{kind}")
                })
                .collect::<Vec<_>>()
                .join(" or ");
            if !dmg.is_empty() {
                parts.push(dmg);
            }
            let spent = a
                .meter
                .as_ref()
                .map_or_else(String::new, |m| format!(" [spends {m}]"));
            let _ = writeln!(
                s,
                "{}:{} {}",
                a.name,
                cost.trim(),
                [parts.join(", "), spent.trim().to_string()]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        for t in &def.traits {
            let _ = writeln!(s, "{} — {}", t.name, t.desc);
        }
        s.trim_end().to_string()
    }

    /// The command rule in a player's words, straight from the SRD
    /// phrasing the rule variant encodes.
    pub(super) fn command_words(
        rule: &blackletter_types::database::companion::CommandRule,
    ) -> String {
        use blackletter_types::database::companion::CommandRule as C;
        match rule {
            C::LeashAfterOwner => "shares your initiative and acts right after you; it Dodges unless you spend a bonus action on your turn to command it, and acts freely while you are incapacitated".to_string(),
            C::OwnInitiative => "rolls its own initiative and acts on its own turn".to_string(),
            C::BonusActionCommand { range_ft } => format!(
                "rolls its own initiative; a bonus action on your turn commands any or all of them within {range_ft} ft., the same command to each. Uncommanded, it defends itself"
            ),
        }
    }

    /// space: bring the creature out or send it away; on an action row,
    /// cast the summoning spell. A concentration summoning follows the
    /// sheet's concentration — the engine decides, and the row reports
    /// what it decided.
    pub(super) fn toggle_companion_row(&mut self, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — companions are inert without it", cx);
            return;
        };
        let rows = self.companion_rows();
        if self.sel >= rows.len() {
            let Some((spell, _)) = self
                .companion_cast_rows()
                .get(self.sel - rows.len())
                .cloned()
            else {
                return;
            };
            self.cast_companion_spell(&spell, &corpus, cx);
            return;
        }
        let Some((index, name)) = rows.get(self.sel).cloned() else {
            return;
        };
        let bring = !self
            .doc
            .character
            .companions
            .get(&index)
            .is_some_and(|k| k.summoned);
        let (index_in, corpus_in) = (index.clone(), corpus.clone());
        let res = self.doc.try_edit(move |c| {
            let k = c
                .companions
                .get_mut(&index_in)
                .ok_or_else(|| anyhow::anyhow!("no companion {index_in:?} on this sheet"))?;
            k.summoned = bring;
            blackletter_types::build::refresh_companions(&corpus_in, c);
            Ok::<_, anyhow::Error>(())
        });
        match res {
            Ok(()) => {
                let on = self
                    .doc
                    .character
                    .companions
                    .get(&index)
                    .is_some_and(|k| k.summoned);
                if self.doc.character.companions.get(&index).is_none() {
                    self.report(
                        format!("{name} is gone — the feature that granted it is gone"),
                        cx,
                    );
                } else {
                    self.report(
                        format!(
                            "{name} {}",
                            if on {
                                "is on the field"
                            } else {
                                "is dismissed (its hit points stay as they are)"
                            }
                        ),
                        cx,
                    );
                }
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    /// Cast the summoning spell for one form of it. The form that lands
    /// is the first this caster may take; `g` reshapes it into another.
    pub(super) fn cast_companion_spell(
        &mut self,
        spell: &str,
        corpus: &Arc<Corpus>,
        cx: &mut Context<Self>,
    ) {
        let Some(def) = corpus
            .companions
            .iter()
            .filter(|d| d.spell.as_deref() == Some(spell))
            .filter(|d| {
                blackletter_types::build::companion_available(corpus, &self.doc.character, d)
            })
            .map(|d| (d.index.clone(), d.name.clone()))
            .next()
        else {
            self.report("no form of that spell is open to this character", cx);
            return;
        };
        let index = def.0.clone();
        let form_name = def.1.clone();
        let res = self
            .doc
            .try_edit(move |c| blackletter_types::build::cast_minion_spell(corpus, c, &index, 1));
        match res {
            Ok(count) => {
                let forms = corpus
                    .companions
                    .iter()
                    .filter(|d| d.spell.as_deref() == Some(spell))
                    .count();
                self.report(
                    format!(
                        "{} answers ({form_name}); {count} under your control{}",
                        corpus
                            .spell(spell)
                            .map_or_else(|| spell.to_string(), |s| s.name.clone()),
                        if forms > 1 {
                            " — g changes the form"
                        } else {
                            ""
                        }
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    /// +/- moves the creature's CURRENT hit points: `-` wounds it, `+`
    /// heals it. Wounds are stored as damage taken, so a level-up that
    /// grows the pool never erases them.
    pub(super) fn companion_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(max) = self.companion_stats(&index).map(|st| st.hp_max) else {
            self.report(format!("{name} has no numbers without the corpus"), cx);
            return;
        };
        let index_in = index.clone();
        let healed = self.doc.try_edit(move |c| {
            let k = c
                .companions
                .get_mut(&index_in)
                .ok_or_else(|| anyhow::anyhow!("no companion {index_in:?}"))?;
            k.damage_taken = (k.damage_taken - delta).clamp(0, max);
            Ok::<_, anyhow::Error>(())
        });
        if let Err(e) = healed {
            self.report(e.to_string(), cx);
            return;
        }
        if let Some(st) = self.companion_stats(&index) {
            self.report(format!("{name}: {} of {} hp", st.hp_current, st.hp_max), cx);
        }
        cx.notify();
    }

    /// m/M: a horde grows or thins. Growing a spell-granted minion is
    /// another casting — the slot is spent and the cap is the spell's
    /// rule, not a UI limit.
    pub(super) fn companion_count(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — companions are inert without it", cx);
            return;
        };
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let res = self.doc.try_edit(move |c| {
            if delta > 0 {
                blackletter_types::build::cast_minion_spell(&corpus, c, &index, 1)
            } else {
                blackletter_types::build::release_minion(&corpus, c, &index, 1)
            }
        });
        match res {
            Ok(count) => {
                if count == 0 {
                    self.report(
                        format!("{name} released — none left under your control"),
                        cx,
                    );
                    self.sel = self.sel.min(self.companion_rows().len().saturating_sub(1));
                } else {
                    self.report(format!("{name}: {count} under your control"), cx);
                }
            }
            Err(e) => self.report(e.to_string(), cx),
        }
        cx.notify();
    }

    /// t / T: the caster's choice, remade each casting. A familiar's
    /// spirit type (celestial, fey, fiend) or the drake's essence.
    pub(super) fn companion_cycle_choice(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(def) = corpus.companion(&index) else {
            return;
        };
        if def.spirit_choice {
            const KINDS: [Option<&str>; 4] = [None, Some("Celestial"), Some("Fey"), Some("Fiend")];
            let current = self
                .doc
                .character
                .companions
                .get(&index)
                .and_then(|k| k.spirit_type.clone());
            let i = KINDS
                .iter()
                .position(|k| k.map(|s| s.to_string()) == current)
                .unwrap_or(0);
            let step = if back { KINDS.len() - 1 } else { 1 };
            let next = KINDS[(i + step) % KINDS.len()];
            let (corpus_in, index_in) = (corpus.clone(), index.clone());
            let res = self.doc.try_edit(move |c| {
                blackletter_types::build::choose_familiar_type(&corpus_in, c, &index_in, next)
            });
            match res {
                Ok(()) => {
                    let default_type = corpus
                        .companion(&index)
                        .map_or_else(|| "beast".to_string(), |d| d.creature_type.clone());
                    self.report(
                        format!("{name} is now a {}", next.unwrap_or(&default_type)),
                        cx,
                    );
                }
                Err(e) => self.report(e.to_string(), cx),
            }
            cx.notify();
            return;
        }
        let essence_driven = def.essence_determines_immunity
            || def
                .actions
                .iter()
                .any(|a| a.damage.iter().any(|d| d.essence));
        if !essence_driven {
            self.report(format!("{name} has no type for you to choose"), cx);
            return;
        }
        let all = DamageType::ALL;
        let current = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.essence);
        let i = all.iter().position(|d| Some(*d) == current).unwrap_or(0);
        let step = if back { all.len() - 1 } else { 1 };
        let next = all[(i + step) % all.len()];
        self.doc.edit(move |c| {
            if let Some(k) = c.companions.get_mut(&index) {
                k.essence = Some(next);
            }
        });
        self.report(format!("{name}'s essence: {next:?}"), cx);
        cx.notify();
    }

    /// g / G: recasting the summoning spell lets the creature "adopt a
    /// new form". Only forms this caster may take are offered — a
    /// wizard's familiar never becomes an imp. The new form brings its
    /// own hit point pool, so the old body's wounds go with it.
    pub(super) fn on_swap_companion_form(
        &mut self,
        _: &SwapCompanionForm,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.swap_companion_form(false, cx);
    }

    pub(super) fn on_swap_companion_form_back(
        &mut self,
        _: &SwapCompanionFormBack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.swap_companion_form(true, cx);
    }

    pub(super) fn on_cycle_choice_back(
        &mut self,
        _: &CycleChoiceBack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Companions {
            return;
        }
        self.companion_cycle_choice(true, cx);
    }

    pub(super) fn swap_companion_form(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section != Section::Companions {
            return;
        }
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(spell) = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.spell.clone())
        else {
            self.report(
                format!("{name}'s form is fixed by the feature that grants it"),
                cx,
            );
            cx.notify();
            return;
        };
        let forms: Vec<(String, String)> = corpus
            .companions
            .iter()
            .filter(|d| d.spell.as_deref() == Some(spell.as_str()))
            .filter(|d| {
                blackletter_types::build::companion_available(
                    corpus.as_ref(),
                    &self.doc.character,
                    d,
                )
            })
            .map(|d| (d.index.clone(), d.name.clone()))
            .collect();
        if forms.len() < 2 {
            self.report(
                format!("{name} has no other form open to this character"),
                cx,
            );
            cx.notify();
            return;
        }
        let i = forms.iter().position(|(ix, _)| *ix == index).unwrap_or(0);
        let step = if back { forms.len() - 1 } else { 1 };
        let next = &forms[(i + step) % forms.len()];
        let res = self
            .doc
            .try_edit(move |c| blackletter_types::build::change_familiar_form(&corpus, c, &next.0));
        match res {
            Ok(()) => {
                self.report(
                    format!(
                        "{name} adopts the {label} form — new form, new hit points",
                        label = next.1
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
        cx.notify();
    }

    /// u / z: spend or restore one charge of the companion's own pool
    /// (the drake's Repair, the free Summon charge).
    pub(super) fn companion_spend_meter(&mut self, cx: &mut Context<Self>) {
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(mname) = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.meters.meters.keys().min())
            .cloned()
        else {
            self.report(format!("{name} has no charges to use"), cx);
            return;
        };
        let (index_in, mname_in) = (index.clone(), mname.clone());
        let spent = self.doc.try_edit(move |c| {
            let m = c
                .companions
                .get_mut(&index_in)
                .ok_or(())?
                .meters
                .meters
                .get_mut(&mname_in)
                .ok_or(())?;
            if !m.check() {
                return Err(());
            }
            m.spend();
            Ok::<(), ()>(())
        });
        match spent {
            Ok(()) => {
                let m = &self
                    .doc
                    .character
                    .companions
                    .get(&index)
                    .map(|k| &k.meters.meters[&mname]);
                if let Some(m) = m {
                    self.report(
                        format!(
                            "{name}: {mname} {}/{} left",
                            m.slot_number - m.spent,
                            m.slot_number
                        ),
                        cx,
                    );
                }
            }
            Err(()) => self.report(format!("{name} has no {mname} charges left"), cx),
        }
    }

    pub(super) fn companion_restore_meter(&mut self, cx: &mut Context<Self>) {
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(mname) = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.meters.meters.keys().min())
            .cloned()
        else {
            self.report(format!("{name} has no charges to restore"), cx);
            return;
        };
        let (index_in, mname_in) = (index.clone(), mname.clone());
        let res = self.doc.try_edit(move |c| {
            let m = c
                .companions
                .get_mut(&index_in)
                .ok_or_else(|| anyhow::anyhow!("no companion {index_in:?}"))?
                .meters
                .meters
                .get_mut(&mname_in)
                .ok_or_else(|| anyhow::anyhow!("no {mname_in} meter"))?;
            if m.spent == 0 {
                anyhow::bail!("no spent {mname_in} charge to restore");
            }
            m.restore();
            Ok(())
        });
        match res {
            Ok(()) => {
                let m = &self
                    .doc
                    .character
                    .companions
                    .get(&index)
                    .map(|k| &k.meters.meters[&mname]);
                if let Some(m) = m {
                    self.report(
                        format!(
                            "{name}: {mname} restored ({}/{} left)",
                            m.slot_number - m.spent,
                            m.slot_number
                        ),
                        cx,
                    );
                }
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
}
