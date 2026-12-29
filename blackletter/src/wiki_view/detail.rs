//! The detail pane: the wiki's heaviest subtree, a cached entity
//! pushed into by `WikiView::sync_detail`.

use super::*;

/// The detail pane, its own cached entity. It is the wiki's heaviest
/// subtree (long text, progression tables, link chips) and it changes
/// only when the selection, hit list, pins, or sheet state move — so
/// `WikiView::sync_detail` pushes content in and the subtree stays
/// frozen through search keystrokes and list scrolling.
pub(super) struct DetailPanel {
    pub(super) detail: Option<Detail>,
    /// Compare mode (`v`): the pane swaps to a schema-aligned diff
    /// matrix across the pinned entries.
    pub(super) compare: bool,
    pub(super) diff_only: bool,
    pub(super) compare_details: Vec<Detail>,
    /// Mirror of the view's subclass overlay (picker highlight).
    pub(super) overlay: Option<String>,
    /// The lineage tree's viewport (dense tiers cap and scroll).
    pub(super) tree_scroll: gpui::ScrollHandle,
    /// The tree slot the handle was last armed to; re-arming on every
    /// render would fight the user's own wheeling.
    pub(super) tree_armed: Option<usize>,
}

impl DetailPanel {
    pub(super) fn badge(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
        pill(text, color)
    }

    pub(super) fn new() -> Self {
        Self {
            detail: None,
            compare: false,
            diff_only: false,
            compare_details: Vec::new(),
            overlay: None,
            tree_scroll: gpui::ScrollHandle::new(),
            tree_armed: None,
        }
    }

    pub(super) fn link_chip(
        kind: WikiKind,
        index: String,
        name: String,
        slot: usize,
    ) -> Stateful<Div> {
        let idx = index;
        div()
            .id(("wiki-link", slot))
            .cursor_pointer()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(theme::surface())
            .hover(|d| d.bg(theme::active()))
            .text_color(theme::arcane())
            .on_click(move |_, window, cx| {
                window.dispatch_action(
                    Box::new(OpenLink {
                        kind,
                        index: idx.clone().into(),
                    }),
                    cx,
                );
            })
            .child(format!("{} · {}", kind.label(), name))
    }

    /// One inline run rendered with theme tokens (markdown tree).
    pub(super) fn inline_span(
        run: &blackletter_types::wiki::markdown::Inline,
        slot: usize,
    ) -> AnyElement {
        // min_w_0: a flex item's default min-width is its content
        // width, so a long run would overflow the column (clipping
        // under the context rail) instead of wrapping its words.
        let mut d = div()
            .min_w_0()
            .text_color(theme::text())
            .child(run.text.clone());
        if run.bold {
            d = d.font_weight(gpui::FontWeight(600.0));
        }
        if run.italic {
            d = d.italic();
        }
        if run.code {
            d = d
                .font_family(crate::design::MONO)
                .text_xs()
                .bg(theme::tint(theme::border(), 0.35))
                .px_1()
                .rounded(gpui::px(4.));
        }
        match &run.wikilink {
            Some(target) => {
                let target = target.clone();
                d.id(("wiki-md-link", slot))
                    .cursor_pointer()
                    .text_color(theme::arcane())
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(CampaignLink {
                                target: target.clone().into(),
                            }),
                            cx,
                        );
                    })
                    .into_any_element()
            }
            None => d.into_any_element(),
        }
    }

    /// The markdown block tree for the prose column.
    pub(super) fn md_blocks(
        blocks: &[blackletter_types::wiki::markdown::Block],
    ) -> Vec<AnyElement> {
        use blackletter_types::wiki::markdown::Block;
        let mut out: Vec<AnyElement> = Vec::new();
        for (bi, b) in blocks.iter().enumerate() {
            let el = match b {
                Block::Heading { level, runs } => {
                    let size = match level {
                        1 => px(16.),
                        2 => px(14.),
                        _ => px(13.),
                    };
                    div()
                        .flex()
                        .flex_wrap()
                        .pt_1()
                        .text_size(size)
                        .font_weight(gpui::FontWeight(600.0))
                        .text_color(theme::text())
                        .children(
                            runs.iter()
                                .enumerate()
                                .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                        )
                        .into_any_element()
                }
                Block::Paragraph { runs } => div()
                    .flex()
                    .flex_wrap()
                    .text_size(px(13.))
                    .line_height(px(13. * 1.45))
                    .children(
                        runs.iter()
                            .enumerate()
                            .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                    )
                    .into_any_element(),
                Block::ListItem { ordered, runs } => div()
                    .flex()
                    .flex_wrap()
                    .pl_3()
                    .text_size(px(13.))
                    .child(div().text_color(theme::muted()).child(match ordered {
                        Some(n) => format!("{n}."),
                        None => "•".to_string(),
                    }))
                    .children(
                        runs.iter()
                            .enumerate()
                            .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                    )
                    .into_any_element(),
                Block::Quote { runs } => div()
                    .flex()
                    .flex_wrap()
                    .pl_2()
                    .border_l_2()
                    .border_color(theme::border_strong())
                    .text_size(px(13.))
                    .text_color(theme::subtext())
                    .children(
                        runs.iter()
                            .enumerate()
                            .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                    )
                    .into_any_element(),
                Block::Code { lines } => div()
                    .font_family(crate::design::MONO)
                    .text_xs()
                    .text_color(theme::subtext())
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_md()
                    .p_2()
                    .children(lines.iter().map(|l| div().child(l.clone())))
                    .into_any_element(),
                Block::Table {
                    headers,
                    aligns,
                    rows,
                } => {
                    // Hairline-docked ledger table: header row in
                    // 600-weight subtext, body rows striped against
                    // surface_alt, hairline under every row. Cells
                    // flex_1 (min_w_0 so long cells wrap, never
                    // clip); alignment from the separator row.
                    let cell = |runs: &[blackletter_types::wiki::markdown::Inline],
                                align: blackletter_types::wiki::markdown::Align,
                                strong: bool,
                                slot: usize| {
                        let d = div().flex_1().min_w_0().flex().flex_wrap().text_xs();
                        let d = match align {
                            blackletter_types::wiki::markdown::Align::Right => d.justify_end(),
                            blackletter_types::wiki::markdown::Align::Center => d.justify_center(),
                            blackletter_types::wiki::markdown::Align::Left => d,
                        };
                        d.when(strong, |d| d.font_weight(gpui::FontWeight(600.0)))
                            .text_color(if strong {
                                theme::muted()
                            } else {
                                theme::text()
                            })
                            .children(
                                runs.iter()
                                    .enumerate()
                                    .map(|(ri, r)| Self::inline_span(r, slot * 100 + ri)),
                            )
                    };
                    let mut tbl = div()
                        .id(("wiki-md-table", bi))
                        .flex()
                        .flex_col()
                        .my_1()
                        .border_1()
                        .border_color(theme::border())
                        .rounded_md()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .bg(theme::surface())
                                .border_b_1()
                                .border_color(theme::border_strong())
                                .children(headers.iter().enumerate().map(|(ci, h)| {
                                    cell(h, aligns.get(ci).copied().unwrap_or_default(), true, ci)
                                })),
                        );
                    for (r, row) in rows.iter().enumerate() {
                        tbl = tbl.child(
                            div()
                                .flex()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .when(r % 2 == 1, |d| d.bg(theme::tint(theme::border(), 0.15)))
                                .when(r + 1 < rows.len(), |d| {
                                    d.border_b_1().border_color(theme::border())
                                })
                                .children(row.iter().enumerate().map(|(ci, c)| {
                                    cell(
                                        c,
                                        aligns.get(ci).copied().unwrap_or_default(),
                                        false,
                                        r * 10 + ci,
                                    )
                                })),
                        );
                    }
                    tbl.into_any_element()
                }
            };
            out.push(el);
        }
        out
    }

    /// The schema-aligned diff matrix (compare mode): one row per
    /// field, one column per pinned entry. Rows where every column
    /// agrees dim under `d`; divergent rows carry a 2px gold marker.
    pub(super) fn matrix(&self) -> AnyElement {
        let ds = &self.compare_details;
        // Field order: identity first, then the schema-aligned stats
        // (union across columns, first-seen order), then sheet delta.
        let mut stat_keys: Vec<String> = Vec::new();
        for d in ds {
            for (k, _) in &d.stats {
                if !stat_keys.contains(k) {
                    stat_keys.push(k.clone());
                }
            }
        }
        let cols = ds.len();
        // Entry columns share the pane equally (flex_1 + min_w_0):
        // fixed 220px columns clipped long values with ellipses while
        // the right third of the pane sat empty.
        let header = div()
            .flex()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .w(px(110.))
                    .text_xs()
                    .text_color(theme::dim())
                    .child("attribute"),
            )
            .children(ds.iter().map(|d| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(gpui::FontWeight(600.0))
                    .child(d.name.clone())
            }));
        let mut rows: Vec<AnyElement> = Vec::new();
        let row = |label: &str, vals: Vec<String>, slot: usize, rows: &mut Vec<AnyElement>| {
            let all_same = vals.iter().all(|v| *v == vals[0]) && !vals.iter().any(|v| v.is_empty());
            let diverged = !all_same;
            let dim = self.diff_only && !diverged;
            let any_val = vals.iter().any(|v| !v.is_empty());
            if self.diff_only && !any_val {
                return;
            }
            rows.push(
                div()
                    .id(("wiki-mx", slot))
                    .flex()
                    .gap_2()
                    .px_2()
                    .py_0p5()
                    .border_b_1()
                    .border_color(theme::border())
                    .when(diverged, |d| d.border_l_2().border_color(theme::accent()))
                    .when(dim, |d| d.opacity(0.45))
                    .child(
                        div()
                            .w(px(110.))
                            .text_xs()
                            .text_color(theme::dim())
                            .child(label.to_string()),
                    )
                    .children(vals.into_iter().map(|v| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_family(crate::design::MONO)
                            .text_color(theme::text())
                            .child(v)
                    }))
                    .into_any_element(),
            );
        };
        row(
            "kind",
            ds.iter().map(|d| d.kind_label.to_string()).collect(),
            0,
            &mut rows,
        );
        row(
            "layer",
            ds.iter().map(|d| d.layer.to_string()).collect(),
            1,
            &mut rows,
        );
        for (ki, key) in stat_keys.iter().enumerate() {
            let vals: Vec<String> = ds
                .iter()
                .map(|d| {
                    d.stats
                        .iter()
                        .find(|(k, _)| k == key)
                        .map_or_else(|| "-".to_string(), |(_, v)| v.clone())
                })
                .collect();
            row(key, vals, 10 + ki, &mut rows);
        }
        // Description / effect: the prose body (wrapped), not the
        // clipped one-liner summary that repeats the rows above.
        // Rendered through the inline markdown parser so **bold**
        // subsection leads show as weight, not asterisks.
        {
            let bodies: Vec<String> = ds
                .iter()
                .map(|d| {
                    if d.paragraphs.is_empty() {
                        d.summary.clone()
                    } else {
                        d.paragraphs.join(" ")
                    }
                })
                .collect();
            let any_val = bodies.iter().any(|v| !v.is_empty());
            if !(self.diff_only && !any_val) {
                let all_same =
                    bodies.iter().all(|v| *v == bodies[0]) && !bodies.iter().any(|v| v.is_empty());
                let diverged = !all_same;
                let dim = self.diff_only && !diverged;
                rows.push(
                    div()
                        .id(("wiki-mx", 900usize))
                        .flex()
                        .gap_2()
                        .px_2()
                        .py_0p5()
                        .border_b_1()
                        .border_color(theme::border())
                        .when(diverged, |d| d.border_l_2().border_color(theme::accent()))
                        .when(dim, |d| d.opacity(0.45))
                        .child(
                            div()
                                .w(px(110.))
                                .text_xs()
                                .text_color(theme::dim())
                                .child("description"),
                        )
                        .children(bodies.into_iter().map(|v| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::text())
                                .children(
                                    blackletter_types::wiki::markdown::inline(&v)
                                        .into_iter()
                                        .map(|run| {
                                            div()
                                                .when(run.bold, |d| {
                                                    d.font_weight(gpui::FontWeight(600.0))
                                                })
                                                .when(run.italic, |d| d.italic())
                                                .child(run.text)
                                        }),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
        // Sheet delta: what adding each entry would do to the open
        // character (only when a sheet is loaded).
        if ds.iter().any(|d| d.on_sheet.is_some()) {
            row(
                "sheet delta",
                ds.iter()
                    .map(|d| {
                        if d.delta.is_empty() {
                            String::new()
                        } else {
                            d.delta.join("; ")
                        }
                    })
                    .collect(),
                901,
                &mut rows,
            );
        }
        div()
            .size_full()
            .id("wiki-matrix")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight(600.0))
                            .child(format!("compare · {cols} entries")),
                    )
                    .child(
                        div()
                            .id("wiki-diff-only")
                            .cursor_pointer()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .when(self.diff_only, |d| d.bg(theme::active()))
                            .border_1()
                            .border_color(theme::border_strong())
                            .text_xs()
                            .text_color(theme::subtext())
                            .child("Diff only [d]")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(WikiDiffOnly), cx)
                            }),
                    ),
            )
            .child(header)
            .children(rows)
            .into_any_element()
    }
}
