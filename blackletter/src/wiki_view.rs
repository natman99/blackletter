//! Wiki tab shell (plan wiki Phase C): the mode plumbing plus a kind
//! rail over the headless index. Filter chips, the full list, and the
//! cross-linked detail pane land in Phase D/E; this view proves the
//! corpus→view data path and stays honest about counts meanwhile.

use gpui::{
    App, Context, Div, Entity, FocusHandle, IntoElement, Render, Stateful, Window, div, prelude::*,
    px, rgb,
};
use std::sync::Arc;

use blackletter_types::database::corpus::Corpus;
use blackletter_types::library::Library;
use blackletter_types::wiki::{WikiIndex, WikiKind};

/// Kinds get a rail slot in this order (the plan's rail; `[`/`]` cycle
/// it in Phase D — Tab is not rebindable on this gpui stack).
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

pub struct WikiView {
    focus_handle: FocusHandle,
    corpus: Arc<Corpus>,
    library: Entity<Library>,
    counts: Vec<(WikiKind, usize)>,
    selected: Option<WikiKind>,
    /// Owned snapshot of the selected kind's first rows (name — id);
    /// Phase D replaces this with the full owned-index list + detail.
    sample: Vec<String>,
}

impl WikiView {
    pub fn new(corpus: Arc<Corpus>, library: Entity<Library>, cx: &mut App) -> Self {
        let counts = {
            let lib = library.read(cx);
            WikiIndex::build(&corpus, lib).kind_counts()
        };
        let counts = RAIL
            .iter()
            .map(|k| (*k, counts.get(k).copied().unwrap_or(0)))
            .collect();
        Self {
            focus_handle: cx.focus_handle(),
            corpus,
            library,
            counts,
            selected: None,
            sample: Vec::new(),
        }
    }

    /// Focus handle for the root view's mode switching.
    pub fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn select(&mut self, kind: WikiKind, cx: &mut Context<Self>) {
        self.selected = Some(kind);
        let lib = self.library.read(cx);
        let ix = WikiIndex::build(&self.corpus, lib);
        self.sample = ix
            .rows()
            .iter()
            .filter(|r| r.id.kind == kind)
            .take(25)
            .map(|r| format!("{} — {}", r.entry.name(), r.id.index))
            .collect();
        cx.notify();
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
            .on_click(cx.listener(move |this, _, _window, cx| this.select(kind, cx)))
            .child(format!("{} ({count})", kind.label()))
    }
}

impl Render for WikiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Built in a loop, not an iterator closure: the rail buttons'
        // opaque element type borrows `cx` (edition-2024 RPIT capture),
        // and a `FnMut` closure body cannot let it escape.
        let mut rail: Vec<_> = Vec::new();
        for (i, (k, c)) in self.counts.iter().enumerate() {
            rail.push(Self::rail_button(*k, *c, i, self.selected == Some(*k), cx));
        }
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .gap_2()
            .p_2()
            .child(div().flex().flex_col().gap_1().w(px(180.)).children(rail))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(self.selected.is_none(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x9c_af_c9))
                                .child("Pick a kind to browse (filters and detail view coming)"),
                        )
                    })
                    .children(self.sample.iter().cloned().map(|s| div().child(s)))
                    .when_some(self.selected, |d, k| {
                        d.child(div().text_xs().text_color(rgb(0x6c_70_86)).child(format!(
                            "first {} of {k:?} — full list in Phase D",
                            self.sample.len()
                        )))
                    }),
            )
    }
}
