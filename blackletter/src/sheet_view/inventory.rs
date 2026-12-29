//! The inventory slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    /// Inventory rows: the character's items, sorted by name.
    pub(super) fn item_rows(&self) -> Vec<(String, i32, bool)> {
        self.doc
            .character
            .inventory
            .0
            .iter()
            .map(|(name, it)| (name.clone(), it.quantity, it.equipped))
            .collect()
    }

    // ---- Purse (currency design 2026-12-13) ----

    /// Five coin rows, then a GEMS & ART OBJECTS group (rows + an add
    /// action row). Group headers paint as scroll children, counted in
    /// `scroll_child`.
    pub(super) const COIN_ROWS: usize = 5;

    pub(super) fn purse_rows(&self) -> usize {
        Self::COIN_ROWS + self.doc.character.purse.treasures.len() + 1
    }

    /// The coin under a row index (None on gem rows).
    pub(super) fn purse_coin_at(
        &self,
        sel: usize,
    ) -> Option<blackletter_types::sheet::purse::Coin> {
        use blackletter_types::sheet::purse::Coin;
        Coin::DESC.get(sel).copied()
    }

    pub(super) fn purse_section(&self, cx: &mut Context<Self>) -> AnyElement {
        use blackletter_types::sheet::purse::Coin;
        let c = &self.doc.character;
        let purse = &c.purse;
        let gp_each = |cp: i64| format!("{:.2} gp", cp as f64 / 100.0);
        let mut rows: Vec<_> = Vec::new();
        for (i, coin) in Coin::DESC.iter().enumerate() {
            let n = purse.count(*coin);
            let dim = n == 0;
            let value = if dim {
                "—".to_string()
            } else {
                gp_each(n * coin.cp_value())
            };
            let mut trailing = vec![
                div()
                    .font_family(design::MONO)
                    .text_sm()
                    .text_color(if dim { theme::dim() } else { theme::text() })
                    .w(gpui::px(72.))
                    .text_right()
                    .child(n.to_string())
                    .into_any_element(),
            ];
            trailing.push(
                div()
                    .font_family(design::MONO)
                    .text_xs()
                    .text_color(theme::muted())
                    .w(gpui::px(84.))
                    .text_right()
                    .child(value)
                    .into_any_element(),
            );
            let mut r = self
                .row_gutter(
                    i,
                    Some((
                        coin.label(),
                        if *coin == Coin::Gp {
                            theme::accent()
                        } else if dim {
                            theme::dim()
                        } else {
                            theme::muted()
                        },
                    )),
                    coin.name().to_string(),
                    trailing,
                    cx,
                )
                .into_any_element();
            if dim {
                r = div().child(r).text_color(theme::dim()).into_any_element();
            }
            rows.push(r);
        }
        // GEMS & ART OBJECTS group.
        rows.push(Self::group_header("GEMS & ART OBJECTS"));
        for (j, t) in purse.treasures.iter().enumerate() {
            let i = Self::COIN_ROWS + j;
            let armed = self.armed_delete == Some(i);
            let label = format!(
                "{}{}",
                t.name,
                if armed { "  (D again to delete)" } else { "" }
            );
            let trailing = vec![
                div()
                    .font_family(design::MONO)
                    .text_sm()
                    .text_color(theme::text())
                    .w(gpui::px(72.))
                    .text_right()
                    .child(format!("{}x", t.qty))
                    .into_any_element(),
                div()
                    .font_family(design::MONO)
                    .text_xs()
                    .text_color(theme::muted())
                    .w(gpui::px(84.))
                    .text_right()
                    .child(gp_each(t.value_cp))
                    .into_any_element(),
            ];
            rows.push(self.row_gutter(i, None, label, trailing, cx));
        }
        rows.push(self.action_row(self.purse_rows() - 1, "add gem / art object (n)".into(), cx));
        // Subheader (mirrors the Spells casting bar): live totals left,
        // the SRD exchange table right.
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_1()
            .child(div().font_family(design::MONO).text_sm().child(format!(
                "total: {}   coins: {} ({:.1} lb)",
                gp_each(purse.total_cp()),
                purse.coin_count(),
                purse.weight_lb()
            )))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child("1 pp = 10 gp = 2 ep = 10 sp = 100 cp"),
            );
        // LEDGER footer: the last transactions (dice-tray log style).
        let ledger: Vec<_> = purse
            .ledger
            .iter()
            .rev()
            .take(5)
            .map(|e| {
                let (mark, color) = match e.delta_cp.cmp(&0) {
                    std::cmp::Ordering::Greater => {
                        (format!("+{}", gp_each(e.delta_cp)), theme::good())
                    }
                    std::cmp::Ordering::Less => {
                        (format!("-{}", gp_each(-e.delta_cp)), theme::danger())
                    }
                    std::cmp::Ordering::Equal => ("⇄".to_string(), theme::muted()),
                };
                div()
                    .flex()
                    .gap_2()
                    .font_family(design::MONO)
                    .text_xs()
                    .child(div().w(gpui::px(96.)).text_color(color).child(mark))
                    .child(
                        div()
                            .text_color(theme::subtext())
                            .truncate()
                            .child(e.note.clone()),
                    )
            })
            .collect();
        let footers = if ledger.is_empty() {
            vec![]
        } else {
            vec![
                div()
                    .border_t_1()
                    .border_color(theme::border())
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_col()
                    .gap_0()
                    .child(div().text_xs().text_color(theme::dim()).child("LEDGER"))
                    .children(ledger)
                    .into_any_element(),
            ]
        };
        self.section_frame(Some(header.into_any_element()), rows, footers)
    }

    /// +/- on a coin row nudges that denomination (GM handout); on a
    /// gem row nudges its quantity; on the add row, no-op.
    pub(super) fn purse_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        if let Some(coin) = self.purse_coin_at(self.sel) {
            self.doc.edit(|c| c.purse.add(coin, delta, "Nudge"));
            self.report(
                format!("{} {}", coin.label(), self.doc.character.purse.display()),
                cx,
            );
            return;
        }
        let gem_idx = self.sel - Self::COIN_ROWS;
        if gem_idx < self.doc.character.purse.treasures.len() {
            let name = self.doc.character.purse.treasures[gem_idx].name.clone();
            self.doc.edit(|c| c.purse.add_treasure(&name, delta, 0));
            self.report(format!("{name} x{}", delta.max(0) + 1), cx);
        }
    }

    /// space on a coin row breaks one coin down a step (the coinage
    /// ritual); on a gem add row, opens the gem prompt.
    pub(super) fn purse_activate(&mut self, cx: &mut Context<Self>) {
        if let Some(coin) = self.purse_coin_at(self.sel) {
            let res = self.doc.try_edit(|c| c.purse.break_down(coin));
            match res {
                Ok(()) => self.report(
                    format!("{} -> {}", coin.label(), self.doc.character.purse.display()),
                    cx,
                ),
                Err(e) => self.report(e.to_string(), cx),
            }
            return;
        }
        if self.sel == self.purse_rows() - 1 {
            self.field = Some((FieldTarget::NewGem, Field::new("")));
            self.report(
                "gem / art object — 'name 50gp' (qty xN, value in gp/sp/cp)",
                cx,
            );
        }
    }

    pub(super) fn consolidate_purse(&mut self, cx: &mut Context<Self>) {
        let moved = self.doc.edit_return(|c| c.purse.consolidate_all());
        if moved > 0 {
            self.report(
                format!("consolidated — {}", self.doc.character.purse.display()),
                cx,
            );
        } else {
            self.report("nothing to consolidate", cx);
        }
    }

    pub(super) fn sell_gem(&mut self, cx: &mut Context<Self>) {
        let gem_idx = self.sel.saturating_sub(Self::COIN_ROWS);
        if gem_idx >= self.doc.character.purse.treasures.len() {
            self.report("s sells a gem / art object row", cx);
            return;
        }
        let sold = self.doc.edit_return(|c| c.purse.sell_treasure(gem_idx));
        match sold {
            Some(cp) => self.report(
                format!(
                    "sold for {} — {}",
                    cp as f64 / 100.0,
                    self.doc.character.purse.display()
                ),
                cx,
            ),
            None => self.report("nothing to sell", cx),
        }
        if self.sel >= self.purse_rows() {
            self.sel = self.purse_rows().saturating_sub(1);
        }
    }

    pub(super) fn delete_gem(&mut self, cx: &mut Context<Self>) {
        let gem_idx = self.sel.saturating_sub(Self::COIN_ROWS);
        if gem_idx >= self.doc.character.purse.treasures.len() {
            self.report("D deletes gem / art object rows (twice)", cx);
            return;
        }
        if self.armed_delete != Some(self.sel) {
            self.armed_delete = Some(self.sel);
            self.report("D again to delete the gem", cx);
            return;
        }
        self.armed_delete = None;
        let name = self.doc.character.purse.treasures[gem_idx].name.clone();
        self.doc.edit(|c| {
            c.purse.treasures.remove(gem_idx);
            c.purse.push_ledger(0, &format!("Removed {name}"));
        });
        self.report(format!("{name} removed (ctrl-z to undo)"), cx);
        if self.sel >= self.purse_rows() {
            self.sel = self.purse_rows().saturating_sub(1);
        }
    }

    /// Parse purse shorthand: bare number = the selected coin (or gp
    /// off the add row); '15g 5s', '2p 4g', '30cp' = explicit coins;
    /// a ';note' tail rides the ledger.
    pub(super) fn parse_purse_amount(
        text: &str,
        default: blackletter_types::sheet::purse::Coin,
    ) -> Option<i64> {
        use blackletter_types::sheet::purse::Coin;
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if let Ok(n) = text.parse::<i64>() {
            return (n >= 0).then_some(n * default.cp_value());
        }
        let mut total = 0i64;
        let mut seen = false;
        for tok in text.split_whitespace() {
            let (num, coin) = match tok.chars().last() {
                Some('p') => (&tok[..tok.len() - 1], Coin::Pp),
                Some('g') => (&tok[..tok.len() - 1], Coin::Gp),
                Some('e') => (&tok[..tok.len() - 1], Coin::Ep),
                Some('s') => (&tok[..tok.len() - 1], Coin::Sp),
                Some('c') => (&tok[..tok.len() - 1], Coin::Cp),
                _ => return None,
            };
            let n: i64 = num.parse().ok()?;
            total += n * coin.cp_value();
            seen = true;
        }
        seen.then_some(total)
    }

    pub(super) fn purse_note(text: &str) -> (&str, &str) {
        match text.split_once(';') {
            Some((amount, note)) => (amount.trim(), note.trim()),
            None => (text, ""),
        }
    }

    pub(super) fn inventory_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<_> = Vec::new();
        for (i, (name, qty, equipped)) in self.item_rows().into_iter().enumerate() {
            let qty = if qty == 1 {
                String::new()
            } else {
                format!(" x{qty}")
            };
            rows.push(self.row_gutter(
                i,
                equipped.then(|| ("e", theme::good())),
                format!("{name}{qty}"),
                Vec::new(),
                cx,
            ));
            if self.expanded == Some((Section::Inventory, i)) {
                let desc = self
                    .doc
                    .character
                    .inventory
                    .0
                    .get(&name)
                    .map_or_else(String::new, |it| it.description.clone());
                rows.push(Self::drawer(("item-desc", i), desc));
            }
        }
        rows.push(self.action_row(self.item_rows().len(), "add item (space)".into(), cx));
        self.section_frame(
            Some(
                div()
                    .text_sm()
                    .child(format!(
                        "purse {}   items {}",
                        self.doc.character.purse.display(),
                        self.item_rows().len()
                    ))
                    .into_any_element(),
            ),
            rows,
            vec![],
        )
    }

    pub(super) fn toggle_item_row(&mut self, cx: &mut Context<Self>) {
        if self.sel == self.doc.character.inventory.0.len() {
            self.field = Some((FieldTarget::NewItem, Field::new("")));
            self.report("new item name — enter adds it", cx);
            return;
        }
        let Some((name, _, equipped)) = self.item_rows().get(self.sel).cloned() else {
            return;
        };
        let ok = self.doc.try_edit(|c| {
            if equipped {
                Ok::<_, ()>(c.unequip(&name))
            } else {
                Ok(c.equip(&name))
            }
        });
        match ok {
            Ok(true) => self.report(
                format!(
                    "{name} {}",
                    if equipped { "unequipped" } else { "equipped" }
                ),
                cx,
            ),
            _ => self.report("nothing changed", cx),
        }
    }
}
