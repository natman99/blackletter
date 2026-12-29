//! The wiki view's `Render` impl (chrome: search bar, list, overlays).

use super::*;

impl Render for WikiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Elements that need `cx.listener` are built in loops, not
        // iterator closures: their concrete `Stateful<Div>` type is fine
        // but a closure would still fight the `&mut Context` borrow.
        // Pin-strip tabs build up front for the same reason.
        let mut pin_tabs: Vec<_> = Vec::new();
        for (i, (k, idx)) in self.pinned.iter().enumerate() {
            let (k, idx) = (*k, idx.clone());
            let name = self
                .index
                .find(k, &idx)
                .map_or_else(|| idx.clone(), |j| self.index.row(j).name.clone());
            let tab = div()
                .id(("wiki-pin", i))
                .cursor_pointer()
                .px_2()
                .h(px(20.))
                .rounded_md()
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .text_xs()
                .text_color(theme::text())
                .flex()
                .items_center()
                .gap_1()
                .child(name)
                .child(
                    div()
                        .id(("wiki-pin-x", i))
                        .cursor_pointer()
                        .text_color(theme::faint())
                        .child("×")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.unpin(i, cx);
                            // The tab's own click would also jump.
                            cx.stop_propagation();
                        })),
                )
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.focus_pin(i, cx);
                }));
            pin_tabs.push(tab.into_any_element());
        }

        // Inline filter chips for the query strip (the AST rendered as
        // removable chips). Built up front: the loop borrows self.
        let mut strip_chips: Vec<_> = Vec::new();
        for (gi, (g, v)) in self.strip_chips().iter().enumerate() {
            let (g, v) = (*g, v.clone());
            strip_chips.push(
                div()
                    .id(("wiki-strip-chip", gi))
                    .cursor_pointer()
                    .px_1p5()
                    .h(px(20.))
                    .rounded_full()
                    .bg(theme::tint(theme::accent(), 0.14))
                    .border_1()
                    .border_color(theme::border_strong())
                    .text_xs()
                    .text_color(theme::text())
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(v.clone())
                    .child(div().text_color(theme::muted()).child("×"))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.remove_chip(g, &v, cx);
                    }))
                    .into_any_element(),
            );
        }

        // Breadcrumb bar: the selected row's canonical lineage, each
        // segment jumpable (entry segments) with a ▾ sibling popover.
        // The kind tag sits at the bar's right edge (it used to lead
        // the list and shift every crumb as you navigated); the entry
        // itself closes the path: Evocation > Lv 3 > Fireball.
        let mut crumbs: Vec<_> = Vec::new();
        let sel_kind = self.sel_row().map(|row| self.index.row(row).id.kind);
        let kind_tag: AnyElement = sel_kind.map_or_else(
            || div().into_any_element(),
            |k| {
                let mut root = k.label().to_string();
                if let Some(c) = root.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(root)
                    .into_any_element()
            },
        );
        let sel_lineage: Vec<blackletter_types::wiki::lineage::LineageSeg> = self
            .sel_row()
            .map(|row| self.index.row(row).lineage.clone())
            .unwrap_or_default();
        for (tier, seg) in sel_lineage.iter().enumerate() {
            let jumpable = seg.entry.is_some();
            let has_sibs = !seg.siblings.is_empty();
            let open = self.popover == Some(tier);
            let seg_el = div()
                .id(("wiki-crumb", tier))
                .when(jumpable, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.pick_breadcrumb(tier, cx);
                        }))
                })
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(if jumpable {
                    theme::subtext()
                } else {
                    theme::muted()
                })
                .child(seg.label.clone())
                .when(has_sibs, |d| {
                    d.child(
                        div()
                            .id(("wiki-crumb-chev", tier))
                            .cursor_pointer()
                            .text_color(if open {
                                theme::accent()
                            } else {
                                theme::faint()
                            })
                            .child(if open { "▴" } else { "▾" })
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.toggle_popover(tier, cx);
                                cx.stop_propagation();
                            })),
                    )
                });
            crumbs.push(seg_el.into_any_element());
        }
        // The entry itself closes the path (Spell > Evocation > Lv 3 >
        // Acid Arrow): the leaf crumb, no chevron, current color.
        if let Some(row) = self.sel_row() {
            crumbs.push(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight(600.0))
                    .text_color(theme::text())
                    .child(self.index.row(row).name.clone())
                    .into_any_element(),
            );
        }

        // The kind rail lives in its own cached entity.
        if self.rail_panel.is_none() {
            let panel = cx.new(|_app| RailPanel {
                counts: self.counts.clone(),
                vault: self.vault_counts.clone(),
                selected: self.filter.kinds.clone(),
                scroll: gpui::ScrollHandle::new(),
                last_selected: Vec::new(),
                saved: self.saved.clone(),
                saved_open: self.saved_open,
                vault_label: self
                    .campaign_root
                    .as_ref()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default()
                    .into(),
            });
            self.rail_panel = Some(panel);
            self.rail_sig = self.filter.kinds.clone();
        }
        // Saved queries ride the same push (s changes them).
        if self.saved_sig != self.saved {
            self.saved_sig = self.saved.clone();
            self.sync_rail(cx);
        }
        let rail_panel = self
            .rail_panel
            .clone()
            .expect("just built")
            .cached(StyleRefinement {
                size: SizeRefinement {
                    width: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(design::WIKI_RAIL)),
                    ))),
                    height: Length::Definite(DefiniteLength::Fraction(1.0)).into(),
                },
                ..Default::default()
            });
        // Facet chips live in their own entity (ChipPanel); the drawer
        // shows or hides the panel, the entity stays warm either way.
        if self.chips.is_none() {
            let panel = cx.new(|_app| ChipPanel::new());
            self.chips = Some(panel);
            self.sync_chips(cx);
        }
        let chip_panel = self.chips.clone().expect("just built");
        let chip_panel = chip_panel.cached(StyleRefinement {
            size: SizeRefinement {
                width: Some(Length::Definite(DefiniteLength::Fraction(1.0))),
                height: Some(Length::Definite(DefiniteLength::Absolute(
                    AbsoluteLength::Pixels(px(190.)),
                ))),
            },
            ..Default::default()
        });
        if self.detail_panel.is_none() {
            let panel = cx.new(|_app| DetailPanel::new());
            self.detail_panel = Some(panel);
            self.sync_detail(cx);
        }
        // Compare mode pushes the pinned entries' details into the
        // panel too (the matrix renders across them).
        let compare_details: Vec<Detail> = if self.compare {
            self.pinned
                .iter()
                .filter_map(|(k, idx)| {
                    let row = self.index.find(*k, idx)?;
                    self.detail_for_row(row, cx)
                })
                .collect()
        } else {
            Vec::new()
        };
        if self.compare_sig != (self.compare, self.diff_only, compare_details.clone()) {
            self.compare_sig = (self.compare, self.diff_only, compare_details.clone());
            if let Some(panel) = self.detail_panel.clone() {
                panel.update(cx, |p, cx| {
                    p.compare = self.compare;
                    p.diff_only = self.diff_only;
                    p.compare_details = compare_details.clone();
                    cx.notify();
                });
            }
        }
        let detail_panel = self
            .detail_panel
            .clone()
            .expect("just built")
            .cached(StyleRefinement {
                flex_grow: Some(1.),
                flex_shrink: Some(1.),
                min_size: SizeRefinement {
                    width: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(0.)),
                    ))),
                    height: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(0.)),
                    ))),
                },
                ..Default::default()
            });
        let total = self.hits.len();
        let filter_count = self.filter_count();
        let drawer_open = self.drawer;
        let compare_on = self.compare;
        let pins_n = self.pinned.len();
        let has_sheet = self.has_sheet;
        let owned_on = self.filter.lens == Some(Lens::Owned);
        let eligible_on = self.filter.lens == Some(Lens::Eligible);
        let popover = self.popover.map(|tier| {
            let sibs: Vec<(WikiKind, String, String, bool)> = self
                .sel_row()
                .and_then(|row| self.index.row(row).lineage.get(tier))
                .map(|seg| {
                    let cur = self.hits.get(self.sel).map(|&r| {
                        (
                            self.index.row(r).id.kind,
                            self.index.row(r).id.index.clone(),
                        )
                    });
                    seg.siblings
                        .iter()
                        .map(|s| {
                            let name = self
                                .index
                                .find(s.0, &s.1)
                                .map_or_else(|| s.1.clone(), |j| self.index.row(j).name.clone());
                            let current = cur == Some((s.0, s.1.clone()));
                            (s.0, s.1.clone(), name, current)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let rows: Vec<_> = sibs
                .into_iter()
                .enumerate()
                .map(|(slot, (kind, index, name, current))| {
                    let index = index.clone();
                    div()
                        .id(("wiki-sib", slot))
                        .flex_none()
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .when(!current, |d| d.hover(|dd| dd.bg(theme::surface())))
                        .when(current, |d| d.bg(theme::active()))
                        .text_color(if current {
                            theme::text()
                        } else {
                            theme::subtext()
                        })
                        .child(name)
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(
                                Box::new(SiblingPick {
                                    tier,
                                    kind,
                                    index: index.clone().into(),
                                }),
                                cx,
                            );
                        })
                })
                .collect();
            div()
                .absolute()
                .top(px(56.))
                .left(px(8.))
                .w(px(280.))
                .max_h(px(360.))
                .id("wiki-popover")
                .overflow_y_scroll()
                .bg(theme::surface_alt())
                .border_1()
                .border_color(theme::border_strong())
                .rounded_md()
                .py_1()
                .shadow_lg()
                .child(
                    div()
                        .flex_none()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(theme::dim())
                        .child("siblings"),
                )
                .children(rows)
        });
        let base = div()
            .track_focus(&self.focus_handle)
            // While the ruling form is open its context replaces both wiki
            // contexts at the root: a child overlay's key_context does not
            // shield it from ancestor bindings, and WIKI_CTX's printables
            // (j/k/i/p/r) would steal the form field's keystrokes.
            .key_context(if self.ruling.is_some() {
                FORM_CTX
            } else if self.insert {
                WIKI_INSERT_CTX
            } else {
                WIKI_CTX
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &WikiUp, _window, cx| {
                this.move_sel(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiDown, _window, cx| {
                this.move_sel(1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiAdd, _window, cx| {
                this.add_selected(cx);
            }))
            .on_action(cx.listener(Self::on_wiki_rule))
            .on_action(cx.listener(|this, _: &WikiPrevKind, _window, cx| {
                this.cycle_kind(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiNextKind, _window, cx| {
                this.cycle_kind(1, cx);
            }))
            .on_action(cx.listener(Self::on_wiki_insert))
            .on_action(cx.listener(Self::on_wiki_pin))
            .on_action(cx.listener(Self::on_wiki_filters))
            .on_action(cx.listener(Self::on_wiki_compare))
            .on_action(cx.listener(Self::on_wiki_diff_only))
            .on_action(cx.listener(|this, _: &WikiParent, _window, cx| {
                this.jump_parent(cx);
            }))
            .on_action(cx.listener(|this, _: &WikiSiblingPrev, _window, cx| {
                this.step_sibling(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiSiblingNext, _window, cx| {
                this.step_sibling(1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiBack, window, cx| {
                this.history_step(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiForward, window, cx| {
                this.history_step(1, window, cx);
            }))
            .on_action(cx.listener(Self::on_save_query))
            .on_action(cx.listener(Self::on_escape))
            .on_action(cx.listener(|this, ev: &RowSelected, _window, cx| {
                this.sel = ev.ix.min(this.hits.len().saturating_sub(1));
                // A row click is an entry visit (user ruling): push
                // the mark so ctrl-o walks back through click-browsed
                // entries. Consecutive dedup keeps repeat clicks
                // cheap; j/k movement stays unrecorded.
                if let Some(&row_i) = this.hits.get(this.sel) {
                    let row = this.index.row(row_i);
                    this.push_jump_mark(&(row.id.kind, row.id.index.clone()));
                }
                this.sync_detail(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, ev: &ChipToggled, _window, cx| {
                this.toggle(ev.group, &ev.value, cx);
            }))
            .on_action(cx.listener(|this, ev: &OpenLink, _window, cx| {
                this.jump(&(ev.kind, ev.index.to_string()), cx);
            }))
            .on_action(cx.listener(|this, ev: &CampaignLink, _window, cx| {
                this.open_campaign_link(&ev.target, cx);
            }))
            .on_action(cx.listener(|this, ev: &RailPick, _window, cx| {
                this.select_kind(ev.kind, cx);
            }))
            .on_action(cx.listener(|this, ev: &CrumbPick, _window, cx| {
                this.pick_breadcrumb(ev.tier, cx);
            }))
            .on_action(cx.listener(|this, ev: &CrumbChevron, _window, cx| {
                this.toggle_popover(ev.tier, cx);
            }))
            .on_action(cx.listener(|this, ev: &SiblingPick, _window, cx| {
                this.pick_sibling(ev.tier, (ev.kind, ev.index.to_string()), cx);
            }))
            .on_action(cx.listener(|this, ev: &PinFocus, _window, cx| {
                this.focus_pin(ev.slot, cx);
            }))
            .on_action(cx.listener(|this, ev: &OverlayPick, _window, cx| {
                this.on_overlay_pick(ev, _window, cx);
            }))
            .on_action(cx.listener(|this, ev: &PivotQuery, _window, cx| {
                this.on_pivot_query(ev, _window, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiSpellList, window, cx| {
                this.on_spell_list(&WikiSpellList, window, cx);
            }))
            .on_action(cx.listener(|this, ev: &ChipRemove, _window, cx| {
                this.remove_chip(ev.group, &ev.value, cx);
            }))
            .on_action(cx.listener(|this, ev: &SavedPick, _window, cx| {
                this.apply_saved(ev.slot, cx);
            }))
            .on_action(cx.listener(|this, _: &SavedToggle, _window, cx| {
                this.saved_open = !this.saved_open;
                this.sync_rail(cx);
                cx.notify();
            }))
            // The field_key_actions! macro deliberately omits the
            // destructive/caret keys (the sheet needs custom backspace);
            // the wiki registers them like the picker does. All of them
            // bail while the ruling form owns the keyboard: FORM_CTX
            // rebinds the same actions, and handlers bubble to
            // ancestors — unguarded, form keystrokes would edit the
            // wiki's own query strip.
            .on_action(
                cx.listener(|this, _: &crate::field::FieldBackspace, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().backspace();
                    after_wiki_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldDelete, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().delete_forward();
                    after_wiki_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().delete_word_back();
                    after_wiki_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldLeft, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().step_caret(-1);
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldRight, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().step_caret(1);
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldSubmit, window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    // enter commits like esc leaves: refilter, then back to
                    // normal mode (text stays).
                    this.refilter(cx);
                    this.leave_insert(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldCancel, window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    // esc leaves insert mode; the text (and chips/DSL) stay.
                    this.leave_insert(window, cx);
                }),
            )
            // ---- unified query strip (36px): one field, inline chips,
            // fixed controls. The old stacked search + DSL pair is gone:
            // the strip IS the DSL mirror, and bare words still parse as
            // free-text terms. ----
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(design::WIKI_STRIP))
                    .child(
                        div()
                            .id("wiki-search-box")
                            .flex_1()
                            .min_w_0()
                            .h(px(24.))
                            .on_click(cx.listener(|this, _, window, _cx| {
                                this.insert = true;
                                let fh = this.focus_handle.clone();
                                window.focus(&fh, _cx);
                            }))
                            .child(FieldElement::new(cx.entity())),
                    )
                    .children(strip_chips)
                    .when_some(self.dsl_error.clone(), |d, e| {
                        d.child(div().text_xs().text_color(theme::danger()).child(e))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.insert {
                                theme::good()
                            } else {
                                theme::faint()
                            })
                            .child(self.status.clone().unwrap_or_else(|| {
                                if self.insert {
                                    SharedString::default()
                                } else {
                                    format!("{total} matches").into()
                                }
                            })),
                    )
                    // Filters [f] toggle: the badge counts active
                    // filters when the drawer is collapsed.
                    .child(
                        div()
                            .id("wiki-filters-toggle")
                            .cursor_pointer()
                            .px_2()
                            .h(px(24.))
                            .rounded_md()
                            .when(drawer_open, |d| d.bg(theme::active()))
                            .border_1()
                            .border_color(theme::border_strong())
                            .text_xs()
                            .text_color(theme::subtext())
                            .flex()
                            .items_center()
                            .gap_1()
                            .child("Filters [f]")
                            .when(!drawer_open && filter_count > 0, |d| {
                                d.child(pill(filter_count.to_string(), theme::accent()))
                            })
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.drawer = !this.drawer;
                                this.popover = None;
                                cx.notify();
                            })),
                    )
                    // Sheet-lens pills: only with a sheet in hand.
                    .when(has_sheet, |d| {
                        d.child(
                            div()
                                .id("wiki-lens-owned")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .px_2()
                                .h(px(24.))
                                .rounded_full()
                                .when(owned_on, |dd| dd.bg(theme::good()))
                                .text_xs()
                                .text_color(if owned_on {
                                    theme::accent_text()
                                } else {
                                    theme::muted()
                                })
                                .child("Owned")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.toggle(Group::Sheet, "owned", cx);
                                })),
                        )
                        .child(
                            div()
                                .id("wiki-lens-eligible")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .px_2()
                                .h(px(24.))
                                .rounded_full()
                                .when(eligible_on, |dd| dd.bg(theme::arcane()))
                                .text_xs()
                                .text_color(if eligible_on {
                                    theme::accent_text()
                                } else {
                                    theme::muted()
                                })
                                .child("Eligible")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.toggle(Group::Sheet, "eligible", cx);
                                })),
                        )
                    })
                    // Compare (N) [v].
                    .child(
                        div()
                            .id("wiki-compare-toggle")
                            .cursor_pointer()
                            .px_2()
                            .h(px(24.))
                            .rounded_md()
                            .when(compare_on, |d| d.bg(theme::active()))
                            .border_1()
                            .border_color(theme::border_strong())
                            .text_xs()
                            .text_color(theme::subtext())
                            .child(format!("Compare ({pins_n}) [v]"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.compare && this.pinned.len() < 2 {
                                    this.status = Some("compare needs two pins (p first)".into());
                                    cx.notify();
                                    return;
                                }
                                this.compare = !this.compare;
                                this.popover = None;
                                // Cached-panel repaint, as in on_wiki_compare.
                                window.refresh();
                                cx.notify();
                            })),
                    ),
            )
            // ---- collapsible facet drawer: the full chip grid docks
            // under the strip; f or esc folds it away. ----
            .when(drawer_open, |d| {
                d.child(
                    div()
                        .border_y_1()
                        .border_color(theme::border_strong())
                        .shadow_md()
                        .child(chip_panel.into_any_element()),
                )
            })
            // ---- the pane row: rail | results | detail + context rail.
            // Docked edge-to-edge with 1px hairlines (§2). ----
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().bg(theme::surface()).p_1().min_h_0().child(rail_panel))
                    .child(div().w(px(1.)).bg(theme::border()))
                    // Hit list: virtualized — only visible rows are
                    // built, laid out, and painted per frame.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(design::WIKI_LIST))
                            .min_h_0()
                            .bg(theme::surface())
                            .p_1()
                            .child(
                                uniform_list("wiki-rows", total, {
                                    let hits = self.hits.clone();
                                    let index = std::sync::Arc::clone(&self.index);
                                    let sel = self.sel;
                                    move |range: std::ops::Range<usize>, _window, _cx| {
                                        range
                                            .map(|slot| {
                                                let r = index.row(hits[slot]);
                                                let (save, conc) = r.facets.spell.as_ref().map_or(
                                                    (None, false),
                                                    |f| {
                                                        (
                                                            f.saves.first().map(|s| cap_save(s)),
                                                            f.concentration,
                                                        )
                                                    },
                                                );
                                                Self::row_button(
                                                    r.name.clone(),
                                                    r.summary.clone(),
                                                    save,
                                                    conc,
                                                    slot,
                                                    slot == sel,
                                                )
                                            })
                                            .collect()
                                    }
                                })
                                .track_scroll(&self.list_scroll)
                                .size_full(),
                            ),
                    )
                    .child(div().w(px(1.)).bg(theme::border()))
                    // Detail pane: pin strip + breadcrumb bar ride the
                    // top of THIS column (scoped to the entry under
                    // inspection, not global chrome), then the cached
                    // DetailPanel (main column + context sub-rail).
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .relative()
                            .flex()
                            .flex_col()
                            .bg(theme::surface_alt())
                            .when(!pin_tabs.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .h(px(design::WIKI_PIN))
                                        .border_b_1()
                                        .border_color(theme::border())
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::dim())
                                                .child("pinned"),
                                        )
                                        .children(pin_tabs),
                                )
                            })
                            // Compare mode hides the breadcrumb bar:
                            // it tracks the list selection behind the
                            // matrix, which the matrix has replaced;
                            // the pin strip sits directly above it.
                            .when(!crumbs.is_empty() && !compare_on, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .h(px(design::WIKI_CRUMB))
                                        .border_b_1()
                                        .border_color(theme::border())
                                        .children(crumbs)
                                        // The kind tag sits at the right
                                        // edge: the crumb list starts at
                                        // a fixed x and never shifts as
                                        // you navigate.
                                        .child(div().flex_1())
                                        .child(kind_tag),
                                )
                            })
                            .child(div().flex_1().min_h_0().flex().child(detail_panel))
                            // The sibling popover anchors inside this
                            // column, under the crumb bar.
                            .when_some(popover, |d, p| d.child(p)),
                    ),
            );
        // The sibling popover rides an absolute overlay: surface_alt
        // fill + 1px border_strong (§2), listing the tier's siblings in
        // canonical order with the current entry marked.
        // The ruling form rides the sheet's scrim treatment. While it is
        // open the selection/clipboard macro is NOT attached: its
        // handlers mutate the wiki's own query strip, and FORM_CTX
        // rebinds those same actions for the form's field.
        if let Some(form) = self.ruling.clone() {
            base.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(theme::scrim())
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(56.))
                    .child(form),
            )
        } else {
            crate::field_key_actions!(base, cx, after_wiki_change)
        }
    }
}
