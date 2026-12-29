//! The kind rail and the chip bar: cached sub-entities that repaint
//! only when their own slice of state moves.

use super::*;

/// The kind rail, its own cached entity: 13 buttons that repaint only
/// when the kind gate moves — search keystrokes and cursor moves leave
/// it frozen. Counts are static per corpus; the gate is pushed in by
/// `sync_rail`; clicks dispatch `RailPick` back to the wiki.
pub(super) struct RailPanel {
    pub(super) counts: Vec<(WikiKind, usize)>,
    /// Vault (campaign-layer) kinds with at least one note, in RAIL
    /// order — the VAULT section, so campaign notes never blur into
    /// the rules corpus.
    pub(super) vault: Vec<(WikiKind, usize)>,
    pub(super) selected: Vec<WikiKind>,
    /// Scroll viewport: 22 kinds no longer fit the pane. The handle
    /// lives here (the entity is cached) so the offset survives syncs.
    pub(super) scroll: gpui::ScrollHandle,
    /// The gate as of the last render; a change is what triggers the
    /// scroll-to-active — a plain re-render must not fight the user's
    /// own wheeling.
    pub(super) last_selected: Vec<WikiKind>,
    /// SAVED section: smart queries from queries.json.
    pub(super) saved: Vec<SavedQuery>,
    pub(super) saved_open: bool,
    /// Campaign name for the `VAULT: <CAMPAIGN>` header.
    pub(super) vault_label: SharedString,
}

impl RailPanel {
    #[must_use]
    pub(super) fn scroll_offset_y(&self) -> f32 {
        f32::from(self.scroll.offset().y)
    }
}

/// 11px/600 uppercase section header (design-language §3 type scale).
fn rail_header(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight(600.0))
        .text_color(theme::dim())
        .pt_1()
        .child(label.into())
}

impl Render for RailPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The gate moved: put the active kind on screen.
        if self.selected != self.last_selected {
            self.last_selected = self.selected.clone();
            if let [kind] = self.selected.as_slice() {
                // The flat child list is: SAVED header, saved rows (when
                // open), CORPUS header, corpus buttons, [VAULT header,
                // vault buttons]. Walk that layout to find the active
                // kind's slot.
                let saved_n = usize::from(self.saved_open) * self.saved.len();
                if let Some(pos) = self.counts.iter().position(|(k, _)| *k == *kind) {
                    self.scroll.scroll_to_item(2 + saved_n + pos);
                } else if let Some(pos) = self.vault.iter().position(|(k, _)| *k == *kind) {
                    self.scroll
                        .scroll_to_item(3 + saved_n + self.counts.len() + pos);
                }
            }
        }
        // SAVED: smart queries (collapsible).
        let mut saved_rows: Vec<_> = Vec::new();
        if self.saved_open {
            for (slot, q) in self.saved.iter().enumerate() {
                let name = q.name.clone();
                saved_rows.push(
                    div()
                        .id(("wiki-saved", slot))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .text_color(theme::subtext())
                        .truncate()
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(SavedPick { slot }), cx);
                        })
                        .child(name)
                        .into_any_element(),
                );
            }
        }
        // The section stacks vertically: the header is its own row
        // and the queries lay out beneath it like every other rail
        // row (the header div used to be a horizontal flex, which
        // drew the queries straight across beside it).
        let saved_header = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("wiki-saved-header")
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.saved_open = !this.saved_open;
                        cx.notify();
                    }))
                    .child(rail_header(format!(
                        "SAVED {} {}",
                        if self.saved_open { "▾" } else { "▸" },
                        self.saved.len()
                    ))),
            )
            .when(!self.saved.is_empty(), |d| d.children(saved_rows));
        // CORPUS: rules kinds (SRD + packs).
        let buttons: Vec<_> = self
            .counts
            .iter()
            .enumerate()
            .map(|(slot, (k, n))| {
                let kind = *k;
                let active = self.selected.as_slice() == [kind];
                div()
                    .id(("wiki-kind", slot))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(active, |d| d.bg(theme::active()))
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::muted()
                    })
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(RailPick { kind }), cx);
                    })
                    .child(format!("{} ({n})", k.label()))
            })
            .collect();
        // VAULT: campaign-note kinds, only when the campaign has any.
        let vault_rows: Vec<_> = self
            .vault
            .iter()
            .enumerate()
            .map(|(slot, (k, n))| {
                let kind = *k;
                let active = self.selected.as_slice() == [kind];
                div()
                    .id(("wiki-vault-kind", slot))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(!active, |d| d.hover(|dd| dd.bg(theme::surface_alt())))
                    .when(active, |d| d.bg(theme::active()))
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::muted()
                    })
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(RailPick { kind }), cx);
                    })
                    .child(format!("{} ({n})", k.label()))
            })
            .collect();
        div()
            .id("wiki-rail")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .child(saved_header)
            .child(rail_header("CORPUS"))
            .children(buttons)
            .when(!vault_rows.is_empty(), |d| {
                d.child(rail_header(format!(
                    "VAULT: {}",
                    self.vault_label.to_uppercase()
                )))
                .children(vault_rows)
            })
            .into_any()
    }
}

/// The facet chip panel, its own entity. Rebuilding ~50 chips costs
/// ~14ms per frame in debug; as a separate entity it only repaints
/// when `WikiView::refilter` sees the filter's chip-relevant half
/// actually change — search keystrokes and cursor moves skip it.
pub(super) struct ChipPanel {
    /// Pushed in by `WikiView::sync_chips`: the visible groups, their
    /// values, and which are active. The panel reads no other entity at
    /// render time — gpui's reactive graph would otherwise dirty it on
    /// every keystroke and the whole split would be pointless.
    pub(super) rows: Vec<(Group, Vec<SharedString>)>,
    pub(super) active: Vec<(Group, SharedString)>,
}

impl ChipPanel {
    pub(super) fn new() -> Self {
        Self {
            rows: Vec::new(),
            active: Vec::new(),
        }
    }
}

impl Render for ChipPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows: Vec<Div> = Vec::new();
        for (gi, (g, values)) in self.rows.iter().enumerate() {
            let mut chips: Vec<_> = Vec::new();
            for (ci, val) in values.iter().enumerate() {
                chips.push(WikiView::chip(
                    *g,
                    val.clone(),
                    self.active.contains(&(*g, val.clone())),
                    gi * 1_000 + ci,
                ));
            }
            if !chips.is_empty() {
                rows.push(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::muted())
                                .w(px(design::LABEL_COL))
                                .flex()
                                .justify_end()
                                .child(g.label()),
                        )
                        .child(div().flex().flex_wrap().gap_1().children(chips)),
                );
            }
        }
        div()
            .id("wiki-facets")
            .size_full()
            .flex()
            .flex_col()
            .gap_px()
            .bg(theme::surface())
            .p_2()
            .overflow_y_scroll()
            .children(rows)
            .into_any()
    }
}
