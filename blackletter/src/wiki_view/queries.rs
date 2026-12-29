
//! The queries slice of `WikiView` (see `wiki_view.rs` for the
//! module root). `use super::*` keeps the root's imports, actions,
//! and constants in scope; methods ride `pub(super)`.

use super::*;

impl WikiView {
    /// `f`: toggle the facet drawer.
    pub(super) fn on_wiki_filters(
        &mut self,
        _: &WikiFilters,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drawer = !self.drawer;
        self.popover = None;
        cx.notify();
    }

    /// `v`: toggle comparison mode (needs at least two pins).
    pub(super) fn on_wiki_compare(
        &mut self,
        _: &WikiCompare,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.compare && self.pinned.len() < 2 {
            self.status = Some("compare needs two pins (p on two entries first)".into());
            cx.notify();
            return;
        }
        self.compare = !self.compare;
        self.popover = None;
        if self.compare
            && self
                .status
                .as_deref()
                .is_some_and(|st| st.starts_with("compare needs"))
        {
            self.status = None;
        }
        // The matrix lives in the cached detail panel: a notify alone
        // leaves the cached subtree painted until the next input
        // event. window.refresh() ignores caching (the theme path
        // uses the same hammer).
        window.refresh();
        cx.notify();
    }

    /// `shift-s`: on a class row, the Spell List pivot (the same
    /// query the pivot button sends); a no-op elsewhere.
    pub(super) fn on_spell_list(
        &mut self,
        _: &WikiSpellList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row_i) = self.sel_row() else {
            return;
        };
        let row = self.index.row(row_i);
        if row.id.kind != WikiKind::Class {
            return;
        }
        let q = SharedString::from(format!("kind:spell class:{}", row.id.index));
        self.on_pivot_query(&PivotQuery(q), window, cx);
    }

    /// Pivot button: rewrite the query strip and re-parse (the same
    /// path typing takes, so chips and the rail follow).
    pub(super) fn on_pivot_query(
        &mut self,
        ev: &PivotQuery,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.select_all();
        self.field.delete_selection();
        self.field.insert(&ev.0);
        after_wiki_change(self, cx);
        cx.notify();
    }

    /// Class ledger overlay pick: re-sync the detail so the ledger
    /// rebuilds with the subclass's real features. Picking the same
    /// subclass again clears the overlay.
    pub(super) fn on_overlay_pick(
        &mut self,
        ev: &OverlayPick,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = ev.0.is_some() && ev.0 == self.overlay;
        self.overlay = if same { None } else { ev.0.clone() };
        // The current mark remembers the overlay: ctrl-o back to this
        // class later restores the same subclass preview.
        if let Some(JumpMark::Entry { overlay, .. }) = self.history.get_mut(self.hist_pos) {
            *overlay = self.overlay.clone();
        }
        self.sync_detail(cx);
        cx.notify();
    }

    /// `d`: in compare mode, dim identical rows.
    pub(super) fn on_wiki_diff_only(
        &mut self,
        _: &WikiDiffOnly,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.compare {
            return;
        }
        self.diff_only = !self.diff_only;
        // Cached-panel repaint, as in on_wiki_compare.
        window.refresh();
        cx.notify();
    }

    /// `ctrl-o`/`ctrl-i`: walk the jump list, kept separate from
    /// structural lineage so a w-jump from the sheet still steps back.
    /// An Entry mark restores its overlay; a Sheet mark hops tabs.
    pub(super) fn history_step(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.history.is_empty() {
            return;
        }
        let next = self.hist_pos as isize + delta;
        if next < 0 || next as usize >= self.history.len() {
            return;
        }
        self.hist_pos = next as usize;
        match self.history[self.hist_pos].clone() {
            JumpMark::Entry { target, overlay } => {
                // Resume the exact view: the overlay that was showing.
                self.overlay = overlay;
                // jump() pushes history; suppress that for history steps.
                self.jump_inner(&target, true, cx);
            }
            JumpMark::Sheet => {
                // Hop to the sheet tab. Deferred: the wiki must not
                // update root mid-update (the w-jump path put root on
                // the stack once already). active_window() is focus-
                // based and None in headless tests, so scan the window
                // list for the RootView window — the sheet's w-jump
                // uses the same route.
                let _ = window;
                cx.defer(|cx| {
                    if let Some(win) = cx
                        .windows()
                        .into_iter()
                        .find_map(|w| w.downcast::<crate::root::RootView>())
                    {
                        let _ = win.update(cx, |root, window, cx| {
                            root.set_mode(crate::root::Mode::Sheet, window, cx);
                        });
                    }
                });
                cx.notify();
            }
        }
    }

    /// The sheet side of the w-jump: record the sheet tab as the
    /// origin mark before the entry push, so `ctrl-o` hops back.
    pub(crate) fn push_sheet_mark(&mut self) {
        self.history.truncate(self.hist_pos + 1);
        if self.history.last() != Some(&JumpMark::Sheet) {
            self.history.push(JumpMark::Sheet);
        }
        if self.history.len() > JUMP_CAP {
            let drop = self.history.len() - JUMP_CAP;
            self.history.drain(0..drop);
            self.hist_pos = self.hist_pos.saturating_sub(drop);
        }
        self.hist_pos = self.history.len().saturating_sub(1);
    }

    /// The jump list in session-file shape: (kind label, index);
    /// kind "" marks the sheet tab.
    #[must_use]
    pub(crate) fn jump_marks_for_session(&self) -> Vec<(String, String)> {
        self.history
            .iter()
            .map(|m| match m {
                JumpMark::Entry { target, .. } => (target.0.label().to_string(), target.1.clone()),
                JumpMark::Sheet => (String::new(), String::new()),
            })
            .collect()
    }

    /// Restore a persisted jump list (session load); unresolvable
    /// kinds are dropped rather than poisoning the list.
    pub(crate) fn load_jumps(&mut self, marks: &[(String, String)]) {
        self.history = marks
            .iter()
            .filter_map(|(k, idx)| {
                if k.is_empty() {
                    return Some(JumpMark::Sheet);
                }
                let kind = WikiKind::from_key(k)?;
                Some(JumpMark::Entry {
                    target: (kind, idx.clone()),
                    overlay: None,
                })
            })
            .collect();
        self.hist_pos = self.history.len().saturating_sub(1);
    }

    /// `s`: save the current filter as a named smart query. The name
    /// comes from the ruling-form pattern: a one-field Form.
    pub(super) fn on_save_query(
        &mut self,
        _: &WikiSaveQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ruling.is_some() {
            return;
        }
        let dsl = print_filter(&self.filter);
        let wiki = cx.entity().downgrade();
        let form = cx.new(|cx| {
            Form::new(
                "Save smart query".to_string(),
                &[("name", String::new())],
                move |outcome, window, cx| {
                    wiki.update(cx, |v, cx| v.on_save_form(outcome, &dsl, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.ruling = Some(form.clone());
        window.focus(&form.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn on_save_form(
        &mut self,
        outcome: FormOutcome,
        dsl: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ruling = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            FormOutcome::Cancelled => {
                self.status = Some("query not saved".into());
                cx.notify();
            }
            FormOutcome::Saved(pairs) => {
                let name = pairs
                    .iter()
                    .find(|(l, _)| l == "name")
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap_or_default();
                if name.is_empty() {
                    self.status = Some("query needs a name".into());
                    cx.notify();
                    return;
                }
                self.saved.retain(|q| q.name != name);
                self.saved.push(SavedQuery {
                    name: name.clone(),
                    dsl: dsl.to_string(),
                });
                match crate::session::wiki_queries_path() {
                    Some(p) => match SavedQuery::save_at(&self.saved, &p) {
                        Ok(()) => self.status = Some(format!("saved query: {name}").into()),
                        Err(e) => self.status = Some(format!("query not saved: {e}").into()),
                    },
                    None => self.status = Some("no config dir — query not saved".into()),
                }
                self.saved_open = true;
                self.sync_rail(cx);
                cx.notify();
            }
        }
    }

    /// Apply a saved query by index (rail SAVED section click).
    pub(super) fn apply_saved(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(q) = self.saved.get(i).cloned() else {
            return;
        };
        match parse_dsl(&q.dsl) {
            Ok(f) => {
                self.filter = f;
                self.sel = 0;
                self.refilter(cx);
                self.sync_bar(cx);
                self.status = Some(format!("query: {}", q.name).into());
                cx.notify();
            }
            Err(e) => {
                self.status =
                    Some(format!("saved query {name} won't parse: {e}", name = q.name).into());
                cx.notify();
            }
        }
    }

    /// esc in normal mode: close the popover, then the drawer, then
    /// (with both closed) nothing — esc never leaves the tab.
    pub(super) fn on_escape(
        &mut self,
        _: &WikiEscape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ruling.is_some() {
            return; // the form owns esc while open
        }
        if self.popover.take().is_some() || self.drawer {
            self.drawer = false;
            cx.notify();
            return;
        }
        if self.compare {
            self.compare = false;
            cx.notify();
            return;
        }
        let _ = window;
    }

    /// Breadcrumb segment click: jump to that tier's entry (bucket
    /// segments are not jumpable).
    pub(super) fn pick_breadcrumb(&mut self, tier: usize, cx: &mut Context<Self>) {
        let Some(row) = self.sel_row() else { return };
        let segs = &self.index.row(row).lineage;
        if let Some(Some(entry)) = segs.get(tier).map(|s| s.entry.clone()) {
            self.jump(&entry, cx);
        }
    }

    /// ▾ chevron click: open/close the sibling popover for that tier.
    pub(super) fn toggle_popover(&mut self, tier: usize, cx: &mut Context<Self>) {
        self.popover = if self.popover == Some(tier) {
            None
        } else if self
            .index
            .row(self.sel_row().unwrap_or(0))
            .lineage
            .get(tier)
            .is_some_and(|s| !s.siblings.is_empty())
        {
            Some(tier)
        } else {
            None
        };
        cx.notify();
    }

    /// Popover row click: jump to that sibling and close the menu.
    pub(super) fn pick_sibling(&mut self, tier: usize, sib: WikiRef, cx: &mut Context<Self>) {
        self.popover = None;
        let _ = tier;
        self.jump(&sib, cx);
    }

    /// Pin-strip tab click: focus a pinned entry without losing the
    /// list's own selection (the tab bar is the compare queue).
    pub(super) fn focus_pin(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(p) = self.pinned.get(i).cloned() else {
            return;
        };
        self.jump(&p, cx);
    }

    /// The filter AST rendered as removable chips for the query strip:
    /// every active facet/kind/lens becomes `value ×`. Clicking × runs
    /// the same `toggle` the drawer chips run, so the strip and the
    /// drawer mutate one AST.
    pub(super) fn strip_chips(&self) -> Vec<(Group, SharedString)> {
        let mut out: Vec<(Group, SharedString)> = Vec::new();
        for k in &self.filter.kinds {
            out.push((Group::Kinds, k.label().into()));
        }
        if let Some(lens) = self.filter.lens {
            let label = match lens {
                Lens::Owned => "owned",
                Lens::Eligible => "eligible",
            };
            out.push((Group::Sheet, label.into()));
        }
        let q = &self.filter.facets;
        for l in &q.levels {
            out.push((Group::Levels, l.to_string().into()));
        }
        for s in &q.schools {
            out.push((Group::Schools, s.clone().into()));
        }
        for c in &q.classes {
            out.push((Group::Classes, c.clone().into()));
        }
        for (g, tri) in [
            (Group::Concentration, q.concentration),
            (Group::Ritual, q.ritual),
            (Group::Attunement, q.attunement),
        ] {
            if tri != Tri::Any {
                out.push((g, if tri == Tri::Yes { "yes" } else { "no" }.into()));
            }
        }
        if q.casting != CastingBucket::Any {
            out.push((
                Group::Casting,
                format!("{:?}", q.casting).to_lowercase().into(),
            ));
        }
        for c in &q.components {
            out.push((Group::Components, c.clone().into()));
        }
        for d in &q.damage_types {
            out.push((Group::Damage, d.clone().into()));
        }
        for s in &q.saves {
            out.push((Group::Saves, s.clone().into()));
        }
        if q.attack != AttackFilter::Any {
            out.push((
                Group::Attack,
                format!("{:?}", q.attack).to_lowercase().into(),
            ));
        }
        if q.range != RangeBucket::Any {
            out.push((Group::Range, format!("{:?}", q.range).to_lowercase().into()));
        }
        if q.duration != DurationBucket::Any {
            out.push((
                Group::Duration,
                format!("{:?}", q.duration).to_lowercase().into(),
            ));
        }
        for (a, m) in &q.prereq_abilities {
            out.push((
                Group::Prereqs,
                if *m > 0 { format!("{a}{m}") } else { a.clone() }.into(),
            ));
        }
        for c in &q.categories {
            out.push((Group::Categories, c.clone().into()));
        }
        for c in &q.weapon_categories {
            out.push((Group::WeaponCategories, c.clone().into()));
        }
        for r in &q.weapon_ranges {
            out.push((Group::WeaponRanges, r.clone().into()));
        }
        for a in &q.armor_categories {
            out.push((Group::ArmorCategories, a.clone().into()));
        }
        for p in &q.properties {
            out.push((Group::Properties, p.clone().into()));
        }
        for r in &q.rarities {
            out.push((Group::Rarities, r.clone().into()));
        }
        for s in &q.sizes {
            out.push((Group::Sizes, s.clone().into()));
        }
        for t in &q.creature_types {
            out.push((Group::CreatureTypes, t.clone().into()));
        }
        out
    }

    /// Remove one inline chip (the strip's ×): runs the same toggle the
    /// drawer chip would, so both mutate the AST identically.
    pub(super) fn remove_chip(&mut self, group: Group, value: &str, cx: &mut Context<Self>) {
        self.toggle(group, value, cx);
    }

    /// Count of active filters, for the collapsed drawer's badge.
    pub(super) fn filter_count(&self) -> usize {
        self.strip_chips().len()
    }
}
