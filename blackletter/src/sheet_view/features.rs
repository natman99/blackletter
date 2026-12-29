//! The features slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    /// Feature/feat/trait rows: name + effect summary.
    pub(super) fn grant_rows(&self) -> Vec<(String, String)> {
        use std::fmt::Write as _;
        let c = &self.doc.character;
        let mut out = Vec::new();
        for f in c
            .features
            .inner
            .iter()
            .map(|f| (&f.name, &f.effects[..]))
            .chain(c.feats.iter().map(|f| {
                (
                    &f.name,
                    f.feature.as_ref().map_or(&[][..], |x| &x.effects[..]),
                )
            }))
            .chain(c.traits.iter().map(|t| {
                (
                    &t.name,
                    t.feature.as_ref().map_or(&[][..], |x| &x.effects[..]),
                )
            }))
        {
            // Prose (Custom) effects belong to the fold-out, not the row
            // header — the summary lists only mechanical effects.
            let mech: Vec<_> =
                f.1.iter()
                    .filter(|e| !matches!(e, Effect::Custom(_)))
                    .collect();
            let mut sum = String::new();
            for e in mech.iter().take(4) {
                if !sum.is_empty() {
                    sum.push_str("; ");
                }
                let _ = write!(sum, "{e}");
            }
            if mech.len() > 4 {
                let _ = write!(sum, " (+{})", mech.len() - 4);
            }
            out.push((f.0.clone(), sum));
        }
        out
    }

    // ---- Companions & minions --------------------------------------------------
    //
    // The rows are the sheet's `companions` entries and every number on
    // them is the engine's derived block (`CompanionStats::compute`) —
    // this view never re-derives a formula. Keys: space summons or
    // dismisses (and on an action row, casts the summoning spell), +/-
    // moves current hit points, m/M adds or releases a thrall (adding
    // one costs a casting), t cycles the caster's choice (a familiar's
    // spirit type, a drake's essence), g reshapes a spell-granted minion
    // into another form this caster may take, u/z spend and restore a
    // companion-scoped charge, enter reads the whole block.

    /// The companion rows on the sheet, in sheet order.

    pub(super) fn features_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let grants = self.grant_rows().len();
        let mut rows: Vec<_> = Vec::new();
        for (i, (name, effects)) in self.grant_rows().into_iter().enumerate() {
            let text = if effects.is_empty() {
                name.clone()
            } else {
                format!("{name} — {effects}")
            };
            // Charge meters render as pips, like the Spells tab slot rows
            // (user ask 2026-11-29); the raw "Meter <name>" summary entry
            // is redundant once the pips show.
            if let Some(mname) = self.charge_meter_name(&name)
                && let Some(m) = self.doc.character.meters.meters.get(&mname)
            {
                let pips: String = "\u{25cf}"
                    .repeat((m.slot_number - m.spent) as usize)
                    .chars()
                    .chain("\u{25cb}".repeat(m.spent as usize).chars())
                    .collect();
                let effects = effects
                    .split("; ")
                    .filter(|s| !s.starts_with("Meter "))
                    .collect::<Vec<_>>()
                    .join("; ");
                let label = if effects.is_empty() {
                    name.clone()
                } else {
                    format!("{name} — {effects}")
                };
                rows.push(self.row_pips(
                    i,
                    label,
                    pips,
                    format!("({} left)", m.slot_number - m.spent),
                    theme::accent(),
                    cx,
                ));
            } else {
                rows.push(self.row(i, text, cx));
            }
            if self.expanded == Some((Section::Features, i)) {
                rows.push(Self::drawer(("feat-desc", i), self.grant_desc(&name)));
            }
        }
        rows.push(self.action_row(grants, "add feat (SRD picker)".into(), cx));
        rows.push(self.action_row(grants + 1, "add feature (SRD picker)".into(), cx));
        rows.push(self.action_row(grants + 2, "add trait (SRD picker)".into(), cx));
        self.section_frame(None, rows, vec![])
    }

    pub(super) fn grant_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grants = self.grant_rows().len();
        match self.sel {
            s if s == grants => self.open_picker(PickKind::Feat, window, cx),
            s if s == grants + 1 => self.open_picker(PickKind::Feature, window, cx),
            s if s == grants + 2 => self.open_picker(PickKind::Trait, window, cx),
            _ => {
                // Space activates: spend a charge if the grant has one.
                if !self.use_selected_charge(cx) {
                    self.report(
                        "no charges here: enter reads, u spends a charge, D deletes (twice)",
                        cx,
                    );
                }
            }
        }
    }

    pub(super) fn remove_grant_row(&mut self, cx: &mut Context<Self>) {
        let Some((name, _)) = self.grant_rows().get(self.sel).cloned() else {
            return;
        };
        let removed = self.doc.try_edit(|c| Ok::<_, ()>(c.remove_grant(&name)));
        self.report(
            match removed {
                Ok(true) => format!("{name} removed (ctrl-z to undo)"),
                _ => "nothing to remove".to_string(),
            },
            cx,
        );
    }

    /// Two-keystroke `D` on a spell row: drop the spell from the
    /// spellbook (slot meters are derived, not spells, so they're
    /// refused). Undo restores it.

    /// enter: expand the selected entry's full description (features,
    /// spells, items), open the SRD picker on add rows, and open the
    /// class-detail popup on the Basic tab.
    pub(super) fn on_expand_row(
        &mut self,
        _: &ExpandRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section == Section::Purse
            && let Some(coin) = self.purse_coin_at(self.sel)
        {
            self.field = Some((FieldTarget::PurseSet, Field::new("")));
            self.report(format!("exact {} count — enter applies", coin.label()), cx);
            cx.notify();
            return;
        }
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        match self.section {
            Section::Basic => self.open_class_info(cx),
            Section::Features => {
                let grants = self.grant_rows().len();
                match self.sel {
                    s if s == grants => self.open_picker(PickKind::Feat, window, cx),
                    s if s == grants + 1 => self.open_picker(PickKind::Feature, window, cx),
                    s if s == grants + 2 => self.open_picker(PickKind::Trait, window, cx),
                    _ => self.toggle_expanded(cx),
                }
            }
            Section::Spells => self.toggle_expanded(cx),
            Section::Inventory if self.sel < self.item_rows().len() => self.toggle_expanded(cx),
            Section::Companions if self.sel < self.companion_rows().len() => {
                self.toggle_expanded(cx);
            }
            Section::Conditions => self.toggle_expanded(cx),
            _ => {}
        }
    }

    pub(super) fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = match self.expanded {
            Some((s, i)) if s == self.section && i == self.sel => None,
            _ => Some((self.section, self.sel)),
        };
        cx.notify();
    }

    pub(super) fn open_class_info(&mut self, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — no class details", cx);
            return;
        };
        let stack = self.doc.character.classes.classes.len();
        let Some(cl) = self
            .doc
            .character
            .classes
            .classes
            .get(self.class_sel)
            .cloned()
        else {
            return;
        };
        self.class_info = Some(cx.new(|_cx| ClassInfoView::new(cl, self.class_sel, stack, corpus)));
        cx.notify();
    }

    pub(super) fn on_class_next(&mut self, _: &ClassNext, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.class_info.as_ref() {
            v.update(cx, |v, cx| {
                v.move_sel(1);
                v.scroll_handle().scroll_to_item(v.sel());
                cx.notify();
            });
        }
    }

    pub(super) fn on_class_prev(&mut self, _: &ClassPrev, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.class_info.as_ref() {
            v.update(cx, |v, cx| {
                v.move_sel(-1);
                v.scroll_handle().scroll_to_item(v.sel());
                cx.notify();
            });
        }
    }

    pub(super) fn on_close_class_info(
        &mut self,
        _: &CloseClassInfo,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.class_info = None;
        cx.notify();
    }

    /// Full SRD-ish text for a grant: stored Custom/Desc effects first,
    /// then the corpus entry by name as a fallback.
    pub(super) fn grant_desc(&self, grant: &str) -> String {
        let c = &self.doc.character;
        let mut parts: Vec<String> = Vec::new();
        for f in &c.features.inner {
            if f.name == grant {
                for e in &f.effects {
                    if let Effect::Custom(d) = e {
                        parts.push(d.clone());
                    }
                }
            }
        }
        for f in c.feats.iter() {
            if f.name == grant && !f.desc.is_empty() {
                parts.push(f.desc.clone());
            }
        }
        for t in c.traits.iter() {
            if t.name == grant && !t.desc.is_empty() {
                parts.push(t.desc.clone());
            }
        }
        if parts.is_empty()
            && let Some(corpus) = &self.corpus
            && let Some(db) = corpus.features.iter().find(|db| db.name == grant)
        {
            parts.push(db.desc.join("\n"));
        }
        if parts.is_empty() {
            return "(no stored description — the SRD entry has none either)".to_string();
        }
        parts.join("\n\n")
    }

    /// The meter carrying a grant's charges, if it has any: the meter
    /// named after the grant itself, else one its effects reference.
    pub(super) fn charge_meter_name(&self, grant: &str) -> Option<String> {
        let c = &self.doc.character;
        if c.meters.meters.contains_key(grant) {
            return Some(grant.to_string());
        }
        let effects: &[Effect] = c
            .features
            .inner
            .iter()
            .find(|f| f.name == grant)
            .map(|f| &f.effects[..])
            .or_else(|| {
                c.feats
                    .iter()
                    .find(|f| f.name == grant)
                    .and_then(|f| f.feature.as_ref())
                    .map(|f| &f.effects[..])
            })
            .or_else(|| {
                c.traits
                    .iter()
                    .find(|t| t.name == grant)
                    .and_then(|t| t.feature.as_ref())
                    .map(|t| &t.effects[..])
            })
            .unwrap_or(&[][..]);
        effects.iter().find_map(|e| match e {
            Effect::Meter(m) if c.meters.meters.contains_key(&m.name) => Some(m.name.clone()),
            _ => None,
        })
    }

    /// `u`: spend one charge of the selected grant's meter.
    pub(super) fn on_use_charge(&mut self, _: &UseCharge, _: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section == Section::Companions {
            self.companion_spend_meter(cx);
            cx.notify();
            return;
        }
        if self.section != Section::Features {
            return;
        }
        self.use_selected_charge(cx);
        cx.notify();
    }

    /// Spend one charge of the selected grant's meter; false when the
    /// grant has no charges at all.
    pub(super) fn use_selected_charge(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((name, _)) = self.grant_rows().get(self.sel).cloned() else {
            return false;
        };
        let Some(mname) = self.charge_meter_name(&name) else {
            self.report(format!("{name} has no charges to use"), cx);
            return false;
        };
        let spent = self.doc.try_edit(|c| {
            let m = c.meters.meters.get_mut(&mname).ok_or(())?;
            if !m.check() {
                return Err(());
            }
            m.spend();
            Ok::<(), ()>(())
        });
        match spent {
            Ok(()) => {
                self.last_spent_charge = Some(mname.clone());
                let m = &self.doc.character.meters.meters[&mname];
                self.report(
                    format!(
                        "{name}: {}/{} charges left",
                        m.slot_number - m.spent,
                        m.slot_number
                    ),
                    cx,
                );
            }
            Err(()) => {
                self.report(
                    format!("{name}: no charges left — a rest restores them"),
                    cx,
                );
            }
        }
        true
    }

    /// `D`: delete a grant or a known spell, but only after the same key
    /// re-arms on the same row (user ruling 2026-11-24: removal must be
    /// hard to fat-finger; spell removal added 2026-11-29).
    pub(super) fn on_delete_grant(
        &mut self,
        _: &DeleteGrant,
        _: &mut Window,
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
        if self.section == Section::Spells {
            self.delete_spell_row(cx);
            cx.notify();
            return;
        }
        if self.section == Section::Purse {
            self.delete_gem(cx);
            cx.notify();
            return;
        }
        if self.section != Section::Features {
            self.report(
                "D removes entries on the Spells, Purse, and Features tabs",
                cx,
            );
            return;
        }
        let grants = self.grant_rows().len();
        if self.sel >= grants {
            return;
        }
        if self.armed_delete == Some(self.sel) {
            self.armed_delete = None;
            self.remove_grant_row(cx);
        } else {
            let Some((name, _)) = self.grant_rows().get(self.sel).cloned() else {
                return;
            };
            self.armed_delete = Some(self.sel);
            self.report(format!("D again to delete {name}"), cx);
        }
        cx.notify();
    }

    /// `M`: drop a class from a multiclass. The FIRST class is never
    /// removable (it's the original class everything keys off — D&D
    /// multiclassing has no "delete your starting class" rule), and
    /// only ever the SELECTED class, never a neighbor.
    pub(super) fn on_remove_class(
        &mut self,
        _: &RemoveClass,
        _: &mut Window,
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
        if self.section == Section::Companions {
            self.companion_count(-1, cx);
            cx.notify();
            return;
        }
        if self.section != Section::Basic {
            return;
        }
        let n = self.doc.character.classes.classes.len();
        if n < 2 {
            self.report("can't remove the only class", cx);
            return;
        }
        let i = self.class_sel.min(n - 1);
        if i == 0 {
            self.report(
                "can't remove the first class — select a later class to remove it",
                cx,
            );
            return;
        }
        let removed = self.doc.try_edit(|c| {
            let cl = c.classes.classes.remove(i);
            // Ledger integrity: entries for the removed class drop and
            // every higher slot shifts down.
            c.shift_class_pos_after_removal(i);
            Ok::<_, ()>(cl)
        });
        match removed {
            Ok(cl) => {
                self.doc.character.sync_spell_slots();
                self.class_sel = self
                    .class_sel
                    .min(self.doc.character.classes.classes.len() - 1);
                self.report(
                    format!(
                        "{} removed — hit points kept as-is (ctrl-z to undo)",
                        cl.class
                    ),
                    cx,
                );
            }
            Err(()) => self.report("could not remove that class", cx),
        }
        cx.notify();
    }
}
