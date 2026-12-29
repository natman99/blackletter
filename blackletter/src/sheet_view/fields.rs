//! The fields slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn on_edit_name(&mut self, _: &EditName, _: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section != Section::Basic {
            self.report("rename lives on the Basic tab ([ ] to switch)", cx);
            return;
        }
        let initial = self.doc.character.name.clone();
        let mut f = Field::new(&initial);
        f.select_all();
        self.field = Some((FieldTarget::Name, f));
        self.report("editing name — enter commits, esc cancels", cx);
        cx.notify();
    }

    pub(super) fn commit_field(&mut self, cx: &mut Context<Self>) {
        let Some((target, field)) = self.field.take() else {
            return;
        };
        match target {
            FieldTarget::Name => {
                let text = field.text().trim().to_string();
                if !text.is_empty() {
                    self.doc.edit(|c| c.name = text.clone());
                    self.report(format!("renamed to {text}"), cx);
                }
            }
            FieldTarget::Roll(kind) => self.commit_roll(kind, field.text().trim(), cx),
            FieldTarget::NewItem => {
                let text = field.text().trim().to_string();
                if text.is_empty() {
                    self.report("item name needed", cx);
                } else {
                    let name = text.clone();
                    let added = self.doc.try_edit(move |c| {
                        Ok::<_, ()>(
                            c.inventory
                                .0
                                .insert(name.clone(), Item::new(name))
                                .is_none(),
                        )
                    });
                    self.report(
                        match added {
                            Ok(true) => format!("added {text}"),
                            _ => format!("{text} already in inventory"),
                        },
                        cx,
                    );
                }
            }
            FieldTarget::Amount(damage) => {
                let text = field.text().trim().to_string();
                match text.parse::<i64>() {
                    Ok(n) if n > 0 => {
                        if damage {
                            self.apply_damage(n, cx);
                        } else {
                            self.apply_heal(n, cx);
                        }
                    }
                    _ => self.report("enter a positive whole number", cx),
                }
            }
            FieldTarget::PurseAdd | FieldTarget::PurseSpend => {
                let add = matches!(target, FieldTarget::PurseAdd);
                let (amount, note) = Self::purse_note(field.text().trim());
                let default = self
                    .purse_coin_at(self.sel)
                    .unwrap_or(blackletter_types::sheet::purse::Coin::Gp);
                let Some(cp) = Self::parse_purse_amount(amount, default) else {
                    self.report("e.g. 50, 15g 5s, or 2p 4g 30cp", cx);
                    cx.notify();
                    return;
                };
                if cp == 0 {
                    self.report("enter an amount", cx);
                    cx.notify();
                    return;
                }
                let note = if note.is_empty() {
                    if add { "Added" } else { "Spent" }
                } else {
                    note
                };
                if add {
                    // Credit lands in whole denominations, largest
                    // first (loot splits like the table hands it out).
                    self.doc.edit(|c| {
                        let mut rest = cp;
                        for coin in blackletter_types::sheet::purse::Coin::DESC {
                            let n = rest / coin.cp_value();
                            if n > 0 {
                                c.purse.set_count(coin, c.purse.count(coin) + n);
                                rest -= n * coin.cp_value();
                            }
                        }
                        c.purse.push_ledger(cp, note);
                    });
                    self.report(
                        format!("+{} — {}", cp, self.doc.character.purse.display()),
                        cx,
                    );
                } else {
                    let res = self.doc.try_edit(|c| c.purse.pay_cp(cp, note));
                    match res {
                        Ok(pay) => {
                            let given: Vec<_> = pay
                                .given
                                .iter()
                                .map(|(c, n)| format!("{n}{}", c.label()))
                                .collect();
                            let change: Vec<_> = pay
                                .change
                                .iter()
                                .map(|(c, n)| format!("{n}{}", c.label()))
                                .collect();
                            let mut msg = format!("paid {} ({})", cp, given.join("+"));
                            if !change.is_empty() {
                                msg.push_str(&format!(" — change {}", change.join("+")));
                            }
                            self.report(msg, cx);
                        }
                        Err(e) => self.report(e.to_string(), cx),
                    }
                }
            }
            FieldTarget::PurseSet => {
                let text = field.text().trim();
                let Some(coin) = self.purse_coin_at(self.sel) else {
                    self.report("select a coin row first", cx);
                    cx.notify();
                    return;
                };
                match text.parse::<i64>() {
                    Ok(n) if n >= 0 => {
                        let before = self.doc.character.purse.count(coin);
                        self.doc.edit(|c| {
                            c.purse.set_count(coin, n);
                            let d = n - before;
                            if d != 0 {
                                c.purse.push_ledger(d * coin.cp_value(), "Set exact");
                            }
                        });
                        self.report(
                            format!(
                                "{} {} — {}",
                                coin.label(),
                                n,
                                self.doc.character.purse.display()
                            ),
                            cx,
                        );
                    }
                    _ => self.report("enter a whole number", cx),
                }
            }
            FieldTarget::NewGem => {
                // 'name 50gp' / 'Bloodstone x2 50gp' — value in the
                // last token with a coin suffix.
                let text = field.text().trim().to_string();
                let mut parts: Vec<&str> = text.split_whitespace().collect();
                let value = match parts.last() {
                    Some(t) if matches!(t.chars().last(), Some('g' | 's' | 'c' | 'e' | 'p')) => {
                        match Self::parse_purse_amount(t, blackletter_types::sheet::purse::Coin::Gp)
                        {
                            Some(cp) => {
                                parts.pop();
                                cp
                            }
                            None => 0,
                        }
                    }
                    _ => 0,
                };
                let mut qty = 1i64;
                if let Some(t) = parts.last().and_then(|t| t.strip_prefix('x'))
                    && let Ok(q) = t.parse::<i64>()
                {
                    qty = q.max(1);
                    parts.pop();
                }
                let name = parts.join(" ");
                if name.is_empty() || value == 0 {
                    self.report("name and value needed — 'Bloodstone 50gp'", cx);
                    cx.notify();
                    return;
                }
                self.doc.edit(|c| {
                    c.purse.add_treasure(&name, qty, value);
                    c.purse
                        .push_ledger(value * qty, &format!("Acquired {qty}x {name}"));
                });
                self.report(format!("added {qty}x {name} ({value} cp each)"), cx);
            }
        }
        cx.notify();
    }

    pub(super) fn on_field_submit(
        &mut self,
        _: &crate::field::FieldSubmit,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_field(cx);
    }

    pub(super) fn on_field_cancel(
        &mut self,
        _: &crate::field::FieldCancel,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field.take().is_some() {
            self.report("edit cancelled", cx);
            cx.notify();
        }
    }
}
