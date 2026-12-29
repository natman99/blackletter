//! The detail pane's `Render` impl (split from `detail.rs`): the
//! entry body, stat strip, lineage tree, and compare matrix.

use super::*;

impl Render for DetailPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Compare mode swaps the whole pane into the matrix.
        if self.compare && self.compare_details.len() >= 2 {
            return div()
                .id("wiki-detail")
                .size_full()
                .child(self.matrix())
                .into_any();
        }
        div()
            .id("wiki-detail")
            .size_full()
            .flex()
            .child(
                // ---- main reading column ----
                {
                    let mut col = div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .id("wiki-detail-col")
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2();
                    if let Some(d) = self.detail.as_ref() {
                        let back_n = !d.back.is_empty();
                        let back_chips: Vec<_> = d
                            .back
                            .iter()
                            .enumerate()
                            .map(|(slot, (k, idx, name))| {
                                Self::link_chip(*k, idx.clone(), name.clone(), 1_000 + slot)
                            })
                            .collect();
                        col = col
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_baseline()
                                    .child(
                                        div()
                                            .text_size(px(18.))
                                            .font_weight(gpui::FontWeight(600.0))
                                            .child(d.name.clone()),
                                    )
                                    .child(Self::badge(
                                        match d.layer {
                                            "SRD" => "SRD 2014",
                                            other => other,
                                        },
                                        match d.layer {
                                            "SRD" => theme::arcane(),
                                            "pack" => theme::good(),
                                            _ => theme::warn(),
                                        },
                                    ))
                                    .when_some(d.on_sheet, |dd, owned| {
                                        dd.child(Self::badge(
                                            if owned { "owned" } else { "not owned" },
                                            if owned { theme::good() } else { theme::muted() },
                                        ))
                                    })
                                    .when_some(d.save.clone(), |dd, s| {
                                        dd.child(Self::badge(format!("{s} save"), theme::arcane()))
                                    })
                                    .when(d.conc, |dd| dd.child(Self::badge("conc", theme::warn())))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::faint())
                                            .child(d.kind_label.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::muted())
                                    .child(d.summary.clone()),
                            );
                        // Tabular stat ledger: 4-column key/value strip with
                        // hairline dividers, mono values (never a run-on
                        // metadata sentence).
                        if !d.stats.is_empty() {
                            // Pad every row to 4 cells so the columns line
                            // up across rows (a short last row keeps the
                            // same column grid, empty cells included).
                            let cells: Vec<_> = d
                                .stats
                                .chunks(4)
                                .map(|chunk| {
                                    let mut row = div()
                                        .flex()
                                        .gap_2()
                                        .py_0p5()
                                        .border_b_1()
                                        .border_color(theme::border());
                                    for i in 0..4 {
                                        let cell = chunk.get(i).cloned();
                                        row = row.child(
                                            div().flex_1().min_w_0().flex().gap_1().when_some(
                                                cell,
                                                |dd, (k, v)| {
                                                    dd.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme::dim())
                                                            .child(k),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(crate::design::MONO)
                                                            .text_color(theme::text())
                                                            .truncate()
                                                            .child(v),
                                                    )
                                                },
                                            ),
                                        );
                                    }
                                    row
                                })
                                .collect();
                            col = col.child(div().flex().flex_col().children(cells));
                        }
                        // House-rule inset box: 2px left bar, citation stays
                        // clickable through OpenLink (campaign note rows).
                        if !d.house_rules.is_empty() {
                            col = col.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .pl_2()
                                    .py_1()
                                    .border_l_2()
                                    .border_color(theme::warn())
                                    .bg(theme::tint(theme::warn(), 0.06))
                                    .child(Self::badge("HOUSE RULE", theme::warn()))
                                    .children(d.house_rules.iter().map(
                                        |(field, value, source)| {
                                            div()
                                                .text_xs()
                                                .text_color(theme::subtext())
                                                .child(format!("{field} = {value}  —  {source}"))
                                        },
                                    )),
                            );
                        }
                        // Prose & rulings: campaign notes render their span
                        // lines (clickable wikilinks); SRD/pack prose flows
                        // through the markdown block tree.
                        if d.blocks.is_empty() && !d.campaign_body.is_empty() {
                            col = col.children(d.campaign_body.iter().enumerate().map(
                                |(li, spans)| {
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .text_size(px(13.))
                                        .line_height(px(13. * 1.45))
                                        .children(spans.iter().enumerate().map(|(si, s)| {
                                            match &s.link {
                                                Some(target) => {
                                                    let target = target.clone();
                                                    div()
                                                        .id(("wiki-body-link", li * 1_000 + si))
                                                        .cursor_pointer()
                                                        .text_color(theme::arcane())
                                                        .child(s.text.clone())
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
                                                None => div()
                                                    .text_color(theme::text())
                                                    .child(s.text.clone())
                                                    .into_any_element(),
                                            }
                                        }))
                                },
                            ));
                        } else {
                            col = col.children(Self::md_blocks(&d.blocks));
                        }
                        // Class/subclass 1-20 progression ledger: fixed
                        // columns (LV 28px right-mono, PB 36px, FEATURES
                        // flex, then one 28px mono slot column per spell
                        // level the class actually uses). Hairline above
                        // the tier breaks (5/11/17), alternating row
                        // tints, gold bar on the open sheet's level, and
                        // feature names as links.
                        if !d.progression.is_empty() {
                            // Which slot columns does this class use?
                            let used: Vec<usize> = (0..9)
                                .filter(|i| d.progression.iter().any(|r| r.slots[*i] > 0))
                                .collect();
                            let ordinal = |i: usize| -> String {
                                match i + 1 {
                                    1 => "1st".into(),
                                    2 => "2nd".into(),
                                    3 => "3rd".into(),
                                    n => format!("{n}th"),
                                }
                            };
                            // Subclass overlay picker (class pages with
                            // subclasses): clicking one re-renders the
                            // ledger with that subclass's real features at
                            // 3/7/15/20.
                            if !d.subclasses.is_empty() {
                                let mut picker = div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .items_center()
                                    .pt_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::dim())
                                            .child("subclass overlay"),
                                    );
                                for (si, (idx, name)) in d.subclasses.iter().enumerate() {
                                    let idx = idx.clone();
                                    let on = self.overlay.as_deref() == Some(idx.as_str());
                                    picker = picker.child(
                                        div()
                                            .id(("wiki-overlay", si))
                                            .cursor_pointer()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .text_xs()
                                            .when(!on, |dd| dd.hover(|d| d.bg(theme::surface())))
                                            .when(on, |dd| dd.bg(theme::active()))
                                            .text_color(if on {
                                                theme::text()
                                            } else {
                                                theme::arcane()
                                            })
                                            .child(name.clone())
                                            .on_click(move |_, window, cx| {
                                                window.dispatch_action(
                                                    Box::new(OverlayPick(Some(idx.clone()))),
                                                    cx,
                                                );
                                            }),
                                    );
                                }
                                col = col.child(picker);
                            }
                            // Header row.
                            let mut head = div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .border_b_1()
                                .border_color(theme::border_strong())
                                .text_xs()
                                .text_color(theme::dim())
                                .child(div().w(px(28.)).justify_end().flex().child("LV"))
                                .child(div().w(px(40.)).child("PB"))
                                .child(div().flex_1().min_w_0().child("FEATURES"));
                            for i in &used {
                                head = head.child(div().w(px(32.)).flex().justify_end().child(
                                    if d.pact {
                                        "Slots".to_string()
                                    } else {
                                        ordinal(*i)
                                    },
                                ));
                            }
                            col = col.child(head);
                            for (pi, p) in d.progression.iter().enumerate() {
                                let tier_break = matches!(p.level, 5 | 11 | 17);
                                let sheet_here = d.sheet_level == p.level;
                                let mut row = div()
                                    // text_sm at the row: the numbers
                                    // inherited the 16px default while
                                    // features were 12px text_xs — meet
                                    // in the middle at 14px for every
                                    // cell.
                                    .text_sm()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .when(pi % 2 == 1, |dd| {
                                        dd.bg(theme::tint(theme::border(), 0.15))
                                    })
                                    .when(tier_break, |dd| {
                                        dd.border_t_1().border_color(theme::border())
                                    })
                                    .when(sheet_here, |dd| {
                                        dd.border_l_2()
                                            .border_b_2()
                                            .border_color(theme::accent())
                                            .bg(theme::tint(theme::accent(), 0.06))
                                    })
                                    .child(
                                        div()
                                            .w(px(28.))
                                            .flex()
                                            .justify_end()
                                            .font_family(crate::design::MONO)
                                            .text_color(theme::subtext())
                                            .child(p.level.to_string()),
                                    )
                                    .child(
                                        div()
                                            .w(px(40.))
                                            .font_family(crate::design::MONO)
                                            .text_color(theme::subtext())
                                            .child(format!("+{}", p.prof)),
                                    );
                                // Features: each name a link when it
                                // resolves; overlay-sourced features tint
                                // arcane so the subclass kit reads apart.
                                let mut feats =
                                    div().flex_1().min_w_0().flex().flex_wrap().gap_x_1();
                                for (fi, (name, target, from_sub)) in p.features.iter().enumerate()
                                {
                                    if let Some((k, idx)) = target {
                                        let (k, idx) = (*k, idx.clone());
                                        feats = feats.child(
                                            div()
                                                .id(("wiki-prog-feat", pi * 10 + fi))
                                                .cursor_pointer()
                                                .text_xs()
                                                .hover(|d| d.text_color(theme::accent_hover()))
                                                .text_color(if *from_sub {
                                                    theme::arcane()
                                                } else {
                                                    theme::text()
                                                })
                                                .child(name.clone())
                                                .on_click(move |_, window, cx| {
                                                    window.dispatch_action(
                                                        Box::new(OpenLink {
                                                            kind: k,
                                                            index: idx.clone().into(),
                                                        }),
                                                        cx,
                                                    );
                                                }),
                                        );
                                    } else {
                                        feats = feats.child(
                                            div()
                                                .text_xs()
                                                .text_color(if *from_sub {
                                                    theme::arcane()
                                                } else {
                                                    theme::subtext()
                                                })
                                                .child(name.clone()),
                                        );
                                    }
                                    if fi + 1 < p.features.len() {
                                        feats = feats.child(
                                            div().text_xs().text_color(theme::faint()).child(","),
                                        );
                                    }
                                }
                                row = row.child(feats);
                                for i in &used {
                                    let n = p.slots[*i];
                                    // Pact magic: only the active column
                                    // carries a number; label it with the
                                    // slot level for clarity.
                                    let show = if n > 0 {
                                        n.to_string()
                                    } else {
                                        "—".to_string()
                                    };
                                    row = row.child(
                                        div()
                                            .w(px(32.))
                                            .flex()
                                            .justify_end()
                                            .font_family(crate::design::MONO)
                                            .text_color(if n > 0 {
                                                theme::text()
                                            } else {
                                                theme::faint()
                                            })
                                            .child(show),
                                    );
                                }
                                col = col.child(row);
                            }
                        }
                        // Forward links live in the rail's numbered LINKS
                        // list only (no duplicate chip wall here); the main
                        // column keeps backlinks, which the rail omits —
                        // except on class pages, where 60+ backlink chips
                        // are noise: two pivot buttons jump to the class's
                        // spell list and feature set instead.
                        if !d.pivots.is_empty() {
                            let mut piv =
                                div().flex().flex_wrap().gap_1().pt_2().child(
                                    div().text_xs().text_color(theme::dim()).child("backlinks"),
                                );
                            for (pi, (label, query, _n)) in d.pivots.iter().enumerate() {
                                let q = SharedString::from(query.clone());
                                piv = piv.child(
                                    div()
                                        .id(("wiki-pivot", pi))
                                        .cursor_pointer()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .text_xs()
                                        .text_color(theme::text())
                                        .hover(|dd| dd.bg(theme::active()))
                                        .child(label.clone())
                                        .on_click(move |_, window, cx| {
                                            window.dispatch_action(
                                                Box::new(PivotQuery(q.clone())),
                                                cx,
                                            );
                                        }),
                                );
                            }
                            col = col.child(piv);
                        } else {
                            col = col.when(back_n, |dd| {
                                dd.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::dim())
                                        .child("linked from"),
                                )
                                .child(div().flex().flex_wrap().gap_1().children(back_chips))
                            });
                        }
                    } else {
                        col = col.child(
                            div()
                                .text_sm()
                                .text_color(theme::muted())
                                .child("Pick a row to see the entry"),
                        );
                    }
                    col
                },
            )
            .child(div().w(px(1.)).bg(theme::border()))
            // ---- context sub-rail (240px): lineage tree, sheet delta +
            // primary/secondary buttons, numbered links. ----
            .child({
                let mut rail = div()
                    .w(px(design::WIKI_CTX_RAIL))
                    .min_h_0()
                    .id("wiki-ctx-rail")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .bg(theme::surface());
                if let Some(d) = self.detail.as_ref() {
                    // Lineage & siblings tree: the innermost tier's
                    // siblings as an indented outline, current entry
                    // gold-barred. One click bounces across a kit.
                    if !d.tree.is_empty() {
                        let tier_label = d
                            .lineage
                            .iter()
                            .rev()
                            .find(|s| !s.siblings.is_empty())
                            .map(|s| s.label.clone())
                            .unwrap_or_default();
                        // Dense tiers (a Lv 2 Evocation school lists
                        // ~15 siblings) must not push SHEET and LINKS
                        // off-screen: the tree caps at ~8 rows and
                        // scrolls, armed to the current entry.
                        let mut tree = div()
                            .id("wiki-tree-scroll")
                            .track_scroll(&self.tree_scroll)
                            .max_h(px(8. * 22.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(theme::dim())
                                    .child(tier_label),
                            );
                        for (slot, (kind, index, name)) in d.tree.iter().enumerate() {
                            let (kind, index) = (*kind, index.clone());
                            let current = d.self_ref == (kind, index.clone());
                            if current && self.tree_armed != Some(slot) {
                                self.tree_armed = Some(slot);
                                self.tree_scroll.scroll_to_item(slot + 1); // +1: tier label leads
                            }
                            tree = tree.child(
                                div()
                                    .id(("wiki-tree", slot))
                                    // flex_none: inside the capped
                                    // scroll column, flex children
                                    // would shrink to fit and crush
                                    // every row to ~1px; keep natural
                                    // height and let the column scroll.
                                    .flex_none()
                                    .cursor_pointer()
                                    .pl_2()
                                    .py_0p5()
                                    .text_xs()
                                    .when(current, |dd| {
                                        dd.border_l_2().border_color(theme::accent())
                                    })
                                    .text_color(if current {
                                        theme::text()
                                    } else {
                                        theme::subtext()
                                    })
                                    .truncate()
                                    .on_click(move |_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(OpenLink {
                                                kind,
                                                index: index.clone().into(),
                                            }),
                                            cx,
                                        );
                                    })
                                    .child(name.clone()),
                            );
                        }
                        rail = rail
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight(600.0))
                                    .text_color(theme::dim())
                                    .child("LINEAGE"),
                            )
                            .child(tree);
                    }
                    // Sheet delta preview + the pane's two buttons.
                    rail = rail
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight(600.0))
                                .text_color(theme::dim())
                                .child("SHEET"),
                        )
                        .when(!d.delta.is_empty(), |dd| {
                            dd.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::dim())
                                    .child("if added (preview, nothing changes)"),
                            )
                            .children(d.delta.iter().map(|l| {
                                div()
                                    .text_xs()
                                    .font_family(crate::design::MONO)
                                    .text_color(if l.starts_with('+') {
                                        theme::good()
                                    } else if l.starts_with('-') {
                                        theme::danger()
                                    } else {
                                        theme::subtext()
                                    })
                                    .child(l.clone())
                            }))
                        })
                        .when(d.addable, |dd| {
                            dd.child(
                                div()
                                    .id("wiki-add")
                                    .cursor_pointer()
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(theme::accent())
                                    .text_xs()
                                    .text_color(theme::accent_text())
                                    .child("Add to Sheet [F2]")
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(WikiAdd), cx)
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("wiki-pin-add")
                                .cursor_pointer()
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(theme::border_strong())
                                .text_xs()
                                .text_color(theme::subtext())
                                .child(if d.pinned { "Unpin [p]" } else { "Pin [p]" })
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(WikiPin), cx)
                                }),
                        );
                    // Links & backlinks, numbered 1-9 (shift-1..9 follows
                    // them; the tray says so).
                    let numbered: Vec<_> = d
                        .links
                        .iter()
                        .take(9)
                        .enumerate()
                        .map(|(slot, (k, idx, name))| {
                            let (kind, index) = (*k, idx.clone());
                            div()
                                .id(("wiki-rail-link", slot))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(theme::arcane())
                                .truncate()
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(OpenLink {
                                            kind,
                                            index: index.clone().into(),
                                        }),
                                        cx,
                                    );
                                })
                                .child(format!("{} · {}", slot + 1, name))
                        })
                        .collect();
                    let cites: Vec<_> = d
                        .citations
                        .iter()
                        .enumerate()
                        .map(|(slot, (k, path))| {
                            let (kind, path) = (*k, path.clone());
                            let label = format!("mentioned in: {path}");
                            div()
                                .id(("wiki-rail-cite", slot))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(theme::arcane())
                                .truncate()
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(OpenLink {
                                            kind,
                                            index: path.clone().into(),
                                        }),
                                        cx,
                                    );
                                })
                                .child(label)
                        })
                        .collect();
                    rail = rail
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight(600.0))
                                .text_color(theme::dim())
                                .child("LINKS"),
                        )
                        .children(numbered)
                        .children(cites);
                }
                rail
            })
            .into_any()
    }
}
