//! The edit slice of `MonsterWorkshopView` (root: the file of
//! the same name). `use super::*` keeps the root's imports and
//! types in scope; methods ride `pub(super)`.

use super::*;

impl MonsterWorkshopView {
    /// A fresh template block with a name that doesn't collide with
    /// the open block or a pending draft.
    pub(super) fn new_template(&self, name: &'static str) -> MonsterSpec {
        template(name, |candidate| {
            self.spec.name == candidate
                || self.spec.index == candidate
                || self
                    .drafts
                    .iter()
                    .any(|d| d.name == candidate || d.index == candidate)
        })
    }

    pub(super) fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let n = self.rows().len().max(1);
        self.sel = (self.sel as isize + delta).rem_euclid(n as isize) as usize;
        self.cell_sel = 0;
        // Keep the cursor in view (the wiki's reveal pattern).
        self.list_scroll
            .scroll_to_item(self.sel, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    pub(super) fn start_edit(&mut self) {
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        if !row.ability_cells.is_empty() {
            // Only the score number goes into the field; the name and
            // modifier are ghost text around it.
            let cell = self.cell_sel.min(row.ability_cells.len() - 1);
            self.editing = Some(self.sel);
            self.field = Field::new(&row.ability_cells[cell].1.to_string());
            // Pre-select like every other field in the app: the
            // first keystroke replaces the old score.
            self.field.select_all();
            return;
        }
        if row.target != EditTarget::Readonly {
            self.editing = Some(self.sel);
            self.field = Field::new(&row.value);
            self.field.select_all();
        }
    }

    /// h/l: move the cell cursor across a multi-cell row. If a cell
    /// field is open, its value is committed and the NEXT cell opens
    /// in the same keystroke — walk the row without leaving it.
    pub(super) fn move_cell(&mut self, delta: isize, cx: &mut Context<Self>) {
        let was_editing = self.editing == Some(self.sel);
        self.commit_edit(cx);
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        if row.ability_cells.is_empty() {
            return;
        }
        self.cell_sel =
            (self.cell_sel as isize + delta).rem_euclid(row.ability_cells.len() as isize) as usize;
        if was_editing {
            let cell = self.cell_sel.min(row.ability_cells.len() - 1);
            self.editing = Some(self.sel);
            self.field = Field::new(&row.ability_cells[cell].1.to_string());
            self.field.select_all();
        }
        cx.notify();
    }

    /// Write the field back into the spec through the row's target.
    /// A parse failure says so in the status line and leaves the spec
    /// untouched — the editor never eats a block on a typo.
    pub(super) fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.editing.take() else {
            return;
        };
        let rows = self.rows();
        let Some(row) = rows.get(idx) else {
            return;
        };
        let target = if row.ability_cells.is_empty() {
            row.target.clone()
        } else {
            EditTarget::Ability(self.cell_sel.min(row.ability_cells.len() - 1))
        };
        let text = self.field.text().trim().to_string();
        if !self.apply_edit(&target, &text, cx) {
            self.say(format!("not understood: {text}"), cx);
        }
    }

    pub(super) fn apply_edit(
        &mut self,
        target: &EditTarget,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let s = &mut self.spec;
        let changed = match target {
            EditTarget::Readonly => return true,
            EditTarget::Name => {
                if text.is_empty() {
                    return false;
                }
                s.name = text.to_string();
                true
            }
            EditTarget::Size => {
                s.size = text.to_string();
                true
            }
            EditTarget::Type => {
                s.creature_type = text.to_string();
                true
            }
            EditTarget::TargetCr => match text.parse::<f32>() {
                Ok(v) if (0.0..=30.0).contains(&v) => {
                    s.target_cr = v;
                    true
                }
                _ => false,
            },
            EditTarget::Ac => match text.parse::<u8>() {
                Ok(v) if (1..=40).contains(&v) => {
                    s.ac = v;
                    true
                }
                _ => false,
            },
            EditTarget::AcSource => {
                s.ac_source = text.to_string();
                true
            }
            EditTarget::HpDice => match text.parse::<Roll>() {
                Ok(r) => {
                    s.hp_dice = r;
                    true
                }
                Err(_) => false,
            },
            EditTarget::SpeedsRow => {
                // "walk 30 climb 20 fly 60" (unlisted modes clear).
                let mut got = false;
                let mut speeds = blackletter_types::workshop::monster::Speeds {
                    walk: None,
                    climb: None,
                    swim: None,
                    fly: None,
                    burrow: None,
                    hover: s.speeds.hover,
                };
                let mut words = text.split_whitespace().peekable();
                while let Some(mode) = words.next() {
                    let ft = match words.peek() {
                        Some(w) => w.parse::<i64>().ok(),
                        None => None,
                    };
                    let Some(ft) = ft.filter(|v| *v >= 0) else {
                        return false;
                    };
                    words.next();
                    match mode.to_lowercase().as_str() {
                        "walk" => speeds.walk = Some(ft),
                        "climb" => speeds.climb = Some(ft),
                        "swim" => speeds.swim = Some(ft),
                        "fly" => speeds.fly = Some(ft),
                        "burrow" => speeds.burrow = Some(ft),
                        _ => return false,
                    }
                    got = true;
                }
                if got {
                    s.speeds = speeds;
                }
                got
            }
            EditTarget::Ability(i) => match text.trim().parse::<i64>() {
                Ok(v @ 1..=30) => {
                    let sc = match i {
                        0 => &mut s.abilities.str,
                        1 => &mut s.abilities.dex,
                        2 => &mut s.abilities.con,
                        3 => &mut s.abilities.int,
                        4 => &mut s.abilities.wis,
                        _ => &mut s.abilities.cha,
                    };
                    sc.base = v;
                    true
                }
                _ => false,
            },
            EditTarget::Defense(li, idx) => {
                let Some(d) = DamageDefense::parse_srd(text) else {
                    return false;
                };
                let list = match li {
                    0 => &mut s.defenses.resistances,
                    1 => &mut s.defenses.immunities,
                    _ => &mut s.defenses.vulnerabilities,
                };
                match idx {
                    Some(i) if *i < list.len() => list[*i] = d,
                    _ => list.push(d),
                }
                true
            }
            EditTarget::ConditionImmunity(idx) => {
                let c = condition_from_word(text);
                match idx {
                    Some(i) if *i < s.defenses.condition_immunities.len() => {
                        s.defenses.condition_immunities[*i] = c
                    }
                    _ => s.defenses.condition_immunities.push(c),
                }
                true
            }
            EditTarget::SaveProf(idx) => {
                let Some(sc) = score_from_word(text) else {
                    return false;
                };
                match idx {
                    Some(i) if *i < s.defenses.save_proficiencies.len() => {
                        s.defenses.save_proficiencies[*i] = sc
                    }
                    _ => s.defenses.save_proficiencies.push(sc),
                }
                true
            }
            EditTarget::SkillProf(idx) => {
                let name = skill_title(text);
                if name.is_empty() {
                    return false;
                }
                match idx {
                    Some(i) if *i < s.defenses.skill_proficiencies.len() => {
                        s.defenses.skill_proficiencies[*i] = name
                    }
                    _ => s.defenses.skill_proficiencies.push(name),
                }
                true
            }
            EditTarget::Action(i, field) => {
                let Some(a) = s.actions.get_mut(*i) else {
                    return false;
                };
                match field {
                    ActionField::Kind => {
                        let Some(k) = kind_from_word(text) else {
                            return false;
                        };
                        a.kind = k;
                    }
                    ActionField::ToHit => {
                        if text == "-" || text.is_empty() {
                            a.to_hit = None;
                        } else {
                            match text.parse::<i8>() {
                                Ok(v) => a.to_hit = Some(v),
                                Err(_) => return false,
                            }
                        }
                    }
                    ActionField::Damage => {
                        if text == "-" || text.is_empty() {
                            a.damage = None;
                        } else {
                            match text.parse::<Roll>() {
                                Ok(r) => a.damage = Some(r),
                                Err(_) => return false,
                            }
                        }
                    }
                    ActionField::SaveDc => {
                        if text == "-" || text.is_empty() {
                            a.save = None;
                        } else {
                            let mut parts = text.split_whitespace();
                            let ab = score_from_word(parts.next().unwrap_or(""));
                            let dc = parts.next().and_then(|d| d.parse::<u8>().ok());
                            match (ab, dc) {
                                (Some(ab), Some(dc)) => a.save = Some((ab, dc)),
                                _ => return false,
                            }
                        }
                    }
                    ActionField::Recharge => {
                        if text == "-" || text.is_empty() {
                            a.recharge = None;
                        } else {
                            match text.parse::<u8>() {
                                Ok(v @ 2..=6) => a.recharge = Some(v),
                                _ => return false,
                            }
                        }
                    }
                    ActionField::Targets => match text.parse::<f32>() {
                        Ok(v) if (1.0..=8.0).contains(&v) => a.targets_assumed = v,
                        _ => return false,
                    },
                }
                true
            }
            EditTarget::LegendaryActions => match text.parse::<u8>() {
                Ok(v @ 0..=5) => {
                    s.legendary_actions = v;
                    true
                }
                _ => false,
            },
        };
        if changed {
            self.dirty = true;
            self.reevaluate(cx);
        }
        changed
    }

    /// `+/-` on a numeric row: bump the value without opening the
    /// field (the mockup's stepper behavior).
    pub(super) fn bump(&mut self, delta: i64, cx: &mut Context<Self>) {
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        let target = row.target.clone();
        let text = row.value.clone();
        if !row.ability_cells.is_empty() {
            // +/- bumps the cell under the cursor.
            let i = self.cell_sel.min(row.ability_cells.len() - 1);
            let cur = row.ability_cells[i].1;
            let new = (cur + delta).clamp(1, 30).to_string();
            self.apply_edit(&EditTarget::Ability(i), &new, cx);
            return;
        }
        let bumped = match &target {
            EditTarget::TargetCr => text
                .parse::<f32>()
                .ok()
                .map(|v| fmt_cr((v + delta as f32 * 0.5).clamp(0.0, 30.0))),
            EditTarget::Ac => text
                .parse::<u8>()
                .ok()
                .map(|v| (i64::from(v) + delta).clamp(1, 40).to_string()),
            EditTarget::SpeedsRow => {
                // +/- bumps the walk speed (the others stay).
                let mut out: Vec<String> = Vec::new();
                let mut words = text.split_whitespace().peekable();
                while let Some(mode) = words.next() {
                    if let Some(Ok(ft)) = words.peek().map(|w| w.parse::<i64>()) {
                        words.next();
                        let ft = if mode == "walk" {
                            (ft + delta * 5).max(0)
                        } else {
                            ft
                        };
                        out.push(format!("{mode} {ft}"));
                    }
                }
                (!out.is_empty()).then(|| out.join(" "))
            }
            EditTarget::Action(i, ActionField::ToHit) => self
                .spec
                .actions
                .get(*i)
                .and_then(|a| a.to_hit)
                .map(|v| (i64::from(v) + delta).clamp(-10, 30).to_string()),
            EditTarget::Action(i, ActionField::Recharge) => self
                .spec
                .actions
                .get(*i)
                .and_then(|a| a.recharge)
                .map(|v| (i64::from(v) + delta).clamp(2, 6).to_string()),
            EditTarget::LegendaryActions => text
                .parse::<u8>()
                .ok()
                .map(|v| (i64::from(v) + delta).clamp(0, 5).to_string()),
            _ => None,
        };
        if let Some(new_text) = bumped {
            self.apply_edit(&target, &new_text, cx);
        }
    }

    pub(super) fn delete_row(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows();
        let Some(row) = rows.get(self.sel) else {
            return;
        };
        let removed = match row.target.clone() {
            EditTarget::Defense(li, Some(i)) => match li {
                0 if i < self.spec.defenses.resistances.len() => {
                    self.spec.defenses.resistances.remove(i);
                    true
                }
                1 if i < self.spec.defenses.immunities.len() => {
                    self.spec.defenses.immunities.remove(i);
                    true
                }
                2 if i < self.spec.defenses.vulnerabilities.len() => {
                    self.spec.defenses.vulnerabilities.remove(i);
                    true
                }
                _ => false,
            },
            EditTarget::ConditionImmunity(Some(i))
                if i < self.spec.defenses.condition_immunities.len() =>
            {
                self.spec.defenses.condition_immunities.remove(i);
                true
            }
            EditTarget::SaveProf(Some(i)) if i < self.spec.defenses.save_proficiencies.len() => {
                self.spec.defenses.save_proficiencies.remove(i);
                true
            }
            EditTarget::SkillProf(Some(i)) if i < self.spec.defenses.skill_proficiencies.len() => {
                self.spec.defenses.skill_proficiencies.remove(i);
                true
            }
            EditTarget::Action(i, _) if i < self.spec.actions.len() => {
                self.spec.actions.remove(i);
                true
            }
            _ => false,
        };
        if removed && self.sel > 0 {
            self.sel -= 1;
        }
        if removed {
            self.dirty = true;
            self.reevaluate(cx);
        }
    }

    // ---- pickers (the planner's weak-handle pattern: the callback
    // holds a downgrade, never the view itself) ----
}
