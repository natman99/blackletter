//! Wiki tab (plan wiki Phase D): search field, kind rail, hit list, and
//! a detail pane with cross-links and backlinks. Filter chips (Phase E)
//! sit on the same `WikiFilter` AST; the DSL bar mirrors it. The view
//! keeps an [`OwnedIndex`] (the GPUI entity can't hold a struct borrowing
//! the `Arc<Corpus>` it owns); detail text is re-fetched typed via
//! `find_entry` when a row is selected.

use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, KeyBinding, Render, SharedString, Stateful,
    Window, actions, div, prelude::*, px, rgb,
};
use std::sync::Arc;

use blackletter_types::database::corpus::Corpus;
use blackletter_types::library::Library;
use blackletter_types::wiki::{
    OwnedIndex, SourceLayer, WikiFilter, WikiIndex, WikiKind, WikiRef, apply_owned, find_entry,
};

use crate::field::{Field, FieldElement, FieldOwner, field_keys};

pub const WIKI_CTX: &str = "Wiki";

actions!(wiki_view, [WikiUp, WikiDown]);

/// Keys the wiki answers: the shared field table plus list navigation.
/// Printable characters reach the field through the input handler, so
/// `j`/`k` stay typeable in the search box.
#[must_use]
pub fn wiki_keys() -> Vec<KeyBinding> {
    let mut kb = field_keys(WIKI_CTX);
    let ctx = Some(WIKI_CTX);
    kb.push(KeyBinding::new("up", WikiUp, ctx));
    kb.push(KeyBinding::new("down", WikiDown, ctx));
    kb
}

/// Kinds get a rail slot in this order (the plan's rail; `[`/`]` cycle
/// it in Phase E — Tab is not rebindable on this gpui stack).
const RAIL: &[WikiKind] = &[
    WikiKind::Spell,
    WikiKind::Feat,
    WikiKind::Feature,
    WikiKind::Item,
    WikiKind::MagicItem,
    WikiKind::Race,
    WikiKind::Subrace,
    WikiKind::Class,
    WikiKind::Subclass,
    WikiKind::Background,
    WikiKind::Trait,
    WikiKind::Condition,
    WikiKind::Skill,
    WikiKind::RuleSection,
];

/// Render cap per frame; the status line says when it bites (the corpus
/// is ~1.5k rows, so a single-kind view is usually under it).
const LIST_CAP: usize = 100;

pub struct WikiView {
    focus_handle: FocusHandle,
    corpus: Arc<Corpus>,
    library: Entity<Library>,
    index: OwnedIndex,
    filter: WikiFilter,
    /// Indexes into `index.rows()`, best-rank first.
    hits: Vec<usize>,
    /// Cursor into `hits`.
    sel: usize,
    field: Field,
    counts: Vec<(WikiKind, usize)>,
}

/// Everything the detail pane renders, owned (so no borrow of the
/// corpus or `self` has to outlive the element tree).
struct Detail {
    kind_label: &'static str,
    layer: &'static str,
    name: String,
    summary: String,
    paragraphs: Vec<String>,
    links: Vec<(WikiKind, String, String)>,
    back: Vec<(WikiKind, String, String)>,
}

impl WikiView {
    pub fn new(corpus: Arc<Corpus>, library: Entity<Library>, cx: &mut App) -> Self {
        let index = {
            let lib = library.read(cx);
            WikiIndex::build(&corpus, lib).into_owned()
        };
        let mut counts = Vec::new();
        for k in RAIL {
            let n = index.rows().iter().filter(|r| r.id.kind == *k).count();
            counts.push((*k, n));
        }
        let mut me = Self {
            focus_handle: cx.focus_handle(),
            corpus,
            library,
            index,
            filter: WikiFilter::default(),
            hits: Vec::new(),
            sel: 0,
            field: Field::new(""),
            counts,
        };
        // Land on spells: an unfiltered 1.5k-row list is noise.
        me.filter.kinds = vec![WikiKind::Spell];
        me.hits = apply_owned(&me.index, &me.filter);
        me
    }

    fn refilter(&mut self) {
        self.hits = apply_owned(&self.index, &self.filter);
        self.sel = self.sel.min(self.hits.len().saturating_sub(1));
    }

    fn select_kind(&mut self, kind: WikiKind, cx: &mut Context<Self>) {
        // Clicking the active kind clears the gate (back to all kinds).
        if self.filter.kinds.as_slice() == [kind] {
            self.filter.kinds.clear();
        } else {
            self.filter.kinds = vec![kind];
        }
        self.sel = 0;
        self.refilter();
        cx.notify();
    }

    fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let len = self.hits.len() as isize;
        let cur = self.sel as isize;
        self.sel = (cur + delta).rem_euclid(len) as usize;
        cx.notify();
    }

    /// Jump to a linked/backlinked entry: relax filters until the target
    /// is in the hit list, then park the cursor on it.
    fn jump(&mut self, target: &WikiRef, cx: &mut Context<Self>) {
        let Some(row) = self.index.find(target.0, &target.1) else {
            return;
        };
        if !self.hits.contains(&row) {
            self.filter.text.clear();
            if !self.filter.kinds.contains(&target.0) {
                self.filter.kinds.clear();
            }
            self.refilter();
        }
        if let Some(pos) = self.hits.iter().position(|&i| i == row) {
            self.sel = pos;
        }
        cx.notify();
    }

    fn selected_detail(&self, cx: &App) -> Option<Detail> {
        let &row_i = self.hits.get(self.sel)?;
        let row = self.index.row(row_i);
        let lib = self.library.read(cx);
        let entry = find_entry(&self.corpus, lib, row.id.kind, &row.id.index);
        let summary = entry
            .as_ref()
            .map_or_else(|| row.summary.clone(), |e| e.summary());
        let paragraphs = entry.map_or_else(Vec::new, |e| e.detail());
        let resolve = |refs: &[WikiRef]| -> Vec<(WikiKind, String, String)> {
            refs.iter()
                .filter_map(|t| {
                    self.index
                        .find(t.0, &t.1)
                        .map(|j| (t.0, t.1.clone(), self.index.row(j).name.clone()))
                })
                .collect()
        };
        let links = resolve(&row.links_out);
        let back = self
            .index
            .backlinks(&(row.id.kind, row.id.index.clone()))
            .iter()
            .map(|&j| {
                let r = self.index.row(j as usize);
                (r.id.kind, r.id.index.clone(), r.name.clone())
            })
            .collect();
        Some(Detail {
            kind_label: row.id.kind.label(),
            layer: match row.id.layer {
                SourceLayer::Srd => "SRD",
                SourceLayer::Custom => "custom",
            },
            name: row.name.clone(),
            summary,
            paragraphs,
            links,
            back,
        })
    }

    fn rail_button(
        kind: WikiKind,
        count: usize,
        slot: usize,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("wiki-kind", slot))
            .cursor_pointer()
            .px_2()
            .py_1()
            .rounded_md()
            .when(active, |d| d.bg(rgb(0x45_47_66)))
            .text_color(rgb(if active { 0xcd_d6_f4 } else { 0x9c_af_c9 }))
            .on_click(cx.listener(move |this, _, _window, cx| this.select_kind(kind, cx)))
            .child(format!("{} ({count})", kind.label()))
    }

    fn row_button(
        name: String,
        summary: String,
        slot: usize,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("wiki-row", slot))
            .cursor_pointer()
            .px_2()
            .py_1()
            .rounded_md()
            .when(active, |d| d.bg(rgb(0x31_32_44)))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(name))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x6c_70_86))
                            .max_w(px(320.))
                            .truncate()
                            .child(summary),
                    ),
            )
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.sel = slot;
                cx.notify();
            }))
    }

    fn link_chip(
        kind: WikiKind,
        index: String,
        name: String,
        slot: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("wiki-link", slot))
            .cursor_pointer()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(rgb(0x31_32_44))
            .text_color(rgb(0x9c_af_c9))
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.jump(&(kind, index.clone()), cx);
            }))
            .child(format!("{} · {}", kind.label(), name))
    }
}

/// `$after` hook for `field_key_actions!`: every text change re-filters.
pub fn after_wiki_change(v: &mut WikiView, _cx: &mut Context<WikiView>) {
    let q = v.field.text().trim().to_lowercase();
    v.filter.text = q.split_whitespace().map(str::to_string).collect();
    v.sel = 0;
    v.refilter();
}

impl FieldOwner for WikiView {
    fn field(&self) -> &Field {
        &self.field
    }

    fn field_mut(&mut self) -> &mut Field {
        &mut self.field
    }

    fn family(&self) -> SharedString {
        "monospace".into()
    }

    fn size(&self) -> f32 {
        12.0
    }

    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for WikiView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, used) = self.field.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.caret_selection())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.replace_utf16(range_utf16, new_text);
        after_wiki_change(self, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }
}

impl Focusable for WikiView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WikiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Elements that need `cx.listener` are built in loops, not
        // iterator closures: their concrete `Stateful<Div>` type is fine
        // but a closure would still fight the `&mut Context` borrow.
        let mut rail: Vec<_> = Vec::new();
        for (i, (k, c)) in self.counts.iter().enumerate() {
            rail.push(Self::rail_button(
                *k,
                *c,
                i,
                self.filter.kinds.as_slice() == [*k],
                cx,
            ));
        }
        let mut rows: Vec<_> = Vec::new();
        for (slot, &hit) in self.hits.iter().take(LIST_CAP).enumerate() {
            let r = self.index.row(hit);
            rows.push(Self::row_button(
                r.name.clone(),
                r.summary.clone(),
                slot,
                slot == self.sel,
                cx,
            ));
        }
        let detail = self.selected_detail(cx);
        let mut chips: Vec<_> = Vec::new();
        let mut back_chips: Vec<_> = Vec::new();
        if let Some(d) = &detail {
            for (slot, (k, idx, name)) in d.links.iter().enumerate() {
                chips.push(Self::link_chip(*k, idx.clone(), name.clone(), slot, cx));
            }
            for (slot, (k, idx, name)) in d.back.iter().enumerate() {
                back_chips.push(Self::link_chip(
                    *k,
                    idx.clone(),
                    name.clone(),
                    1_000 + slot,
                    cx,
                ));
            }
        }
        let shown = self.hits.len().min(LIST_CAP);
        let total = self.hits.len();
        let links_n = detail.as_ref().is_some_and(|d| !d.links.is_empty());
        let back_n = detail.as_ref().is_some_and(|d| !d.back.is_empty());

        let base = div()
            .key_context(WIKI_CTX)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .on_action(cx.listener(|this, _: &WikiUp, _window, cx| {
                this.move_sel(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiDown, _window, cx| {
                this.move_sel(1, cx);
            }))
            // Top: search field + match count.
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(360.)).child(FieldElement::new(cx.entity())))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x8a_90_b0))
                            .child(format!("{total} matches · type to filter · ↑/↓ move")),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_2()
                    // Rail.
                    .child(div().flex().flex_col().gap_1().w(px(170.)).children(rail))
                    // Hit list.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_px()
                            .w(px(430.))
                            .min_h_0()
                            .id("wiki-list")
                            .overflow_y_scroll()
                            .children(rows)
                            .when(total > shown, |d| {
                                d.child(
                                    div().text_xs().text_color(rgb(0x6c_70_86)).child(format!(
                                        "first {shown} of {total} — refine to narrow"
                                    )),
                                )
                            }),
                    )
                    // Detail pane.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .id("wiki-detail")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .map(|d| match detail {
                                Some(d2) => d
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .items_baseline()
                                            .child(div().text_lg().child(d2.name))
                                            .child(
                                                div().text_xs().text_color(rgb(0x8a_90_b0)).child(
                                                    format!("{} · {}", d2.kind_label, d2.layer),
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x9c_af_c9))
                                            .child(d2.summary),
                                    )
                                    .children(
                                        d2.paragraphs.into_iter().map(|p| div().text_sm().child(p)),
                                    )
                                    .when(links_n, |dd| {
                                        dd.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x6c_70_86))
                                                .child("links to"),
                                        )
                                        .child(div().flex().flex_wrap().gap_1().children(chips))
                                    })
                                    .when(back_n, |dd| {
                                        dd.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x6c_70_86))
                                                .child("linked from"),
                                        )
                                        .child(
                                            div().flex().flex_wrap().gap_1().children(back_chips),
                                        )
                                    })
                                    .into_any_element(),
                                None => d
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x9c_af_c9))
                                            .child("Pick a row to see the entry"),
                                    )
                                    .into_any_element(),
                            }),
                    ),
            );
        crate::field_key_actions!(base, cx, after_wiki_change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_types::database::reference::Edition;
    use gpui::TestAppContext;

    fn corpus() -> Arc<Corpus> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
    }

    #[gpui::test]
    fn search_ranks_and_links_jump(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, cx)
        });
        view.update(cx, |v, _window, cx| {
            // Default gate: spells only.
            assert!(v.hits.len() > 300);
            assert!(
                v.hits
                    .iter()
                    .all(|&i| v.index.row(i).id.kind == WikiKind::Spell)
            );
            // Text filter finds fireball and ranks it early.
            v.field.insert("fire ball");
            after_wiki_change(v, cx);
            let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
            let pos = v.hits.iter().position(|&i| i == fb).expect("fireball hits");
            assert!(pos < 5, "fireball ranked {pos}");
            // Detail carries the wizard link; clicking it lands on the class.
            v.sel = pos;
            let d = v.selected_detail(cx).unwrap();
            let wiz = d
                .links
                .iter()
                .find(|(k, _, n)| *k == WikiKind::Class && n == "Wizard")
                .expect("fireball links to wizard");
            v.jump(&(wiz.0, wiz.1.clone()), cx);
            assert_eq!(v.index.row(v.hits[v.sel]).id.kind, WikiKind::Class);
        });
    }

    #[gpui::test]
    fn kind_rail_gates_the_list(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, cx)
        });
        view.update(cx, |v, _window, cx| {
            v.select_kind(WikiKind::Condition, cx);
            assert_eq!(v.hits.len(), 15);
            // Clicking the active kind opens the gate back to all kinds.
            v.select_kind(WikiKind::Condition, cx);
            assert!(v.hits.len() > 1_000);
        });
    }
}
