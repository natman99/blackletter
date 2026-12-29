//! The render slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    /// The Workshop's internal sub-tab strip ([ / ] walk it).
    pub(super) fn workshop_sub_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let row = |label: &'static str, tab: WorkshopTab| {
            let active = self.workshop_tab == tab;
            div()
                .id(label)
                .px_2()
                .py_1()
                .text_sm()
                .when(active, |d| d.underline().text_color(theme::accent()))
                .when(!active, |d| d.text_color(theme::faint()))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.workshop_tab = tab;
                    match tab {
                        WorkshopTab::Planner => this.ensure_planner(window, cx),
                        WorkshopTab::Monsters => this.ensure_monster_workshop(window, cx),
                        _ => window.focus(&this.focus_handle, cx),
                    }
                    cx.notify();
                }))
        };
        div()
            .flex()
            .gap_1()
            .px_2()
            .pt_1()
            .child(row("Planner", WorkshopTab::Planner))
            .child(row("Inspector", WorkshopTab::Inspector))
            .child(row("Staging", WorkshopTab::Staging))
            .child(row("Monsters", WorkshopTab::Monsters))
    }

    /// Underline tab (design-language.md §2): active = 2px bottom accent
    /// bar, no pill fill; the bar sits on the top bar's hairline.
    pub(super) fn tab(
        &self,
        label: &'static str,
        active: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(label)
            .cursor_pointer()
            .h(gpui::px(design::TOP_BAR - design::HAIRLINE))
            .px_3()
            .flex()
            .flex_col()
            .text_color(if active { theme::text() } else { theme::dim() })
            .hover(|d| d.text_color(theme::accent_hover()))
            .on_click(cx.listener(move |this, _, window, cx| match label {
                "Sheet" => this.set_mode(Mode::Sheet, window, cx),
                "Dungeon" => this.set_mode(Mode::Dungeon, window, cx),
                "Wiki" => this.set_mode(Mode::Wiki, window, cx),
                // The catch-all used to be Dungeon, so clicking the
                // Workshop tab opened the dungeon tracker.
                _ => this.set_mode(Mode::Workshop, window, cx),
            }))
            .child(div().flex_1().flex().items_center().child(label))
            .child(
                div()
                    .w_full()
                    .h(gpui::px(2.))
                    .when(active, |d| d.bg(theme::accent())),
            )
    }
}

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Push the open sheet's character into the wiki (lens chips,
        // owned/eligible hits). Deferred via App::defer — not
        // Context::defer_in, which re-updates root to hand the closure
        // &mut root, and the wiki's refilter reads root for the
        // known-badge. When the deferred closure runs, root is off the
        // stack.
        if let Some(wiki) = self.wiki.clone() {
            let snap = self.sheet_view().map(|s| s.read(cx).character_snapshot());
            let wiki = wiki.downgrade();
            cx.defer(move |cx| {
                if let Some(wiki) = wiki.upgrade() {
                    wiki.update(cx, |v, cx| v.note_sheet(snap, cx));
                }
            });
        }
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // Body font for the whole app (inherited by every child);
            // mono surfaces opt back in via design::MONO.
            .font_family(crate::design::SANS)
            .bg(theme::bg())
            .text_color(theme::text())
            .on_action(cx.listener(Self::on_mode_sheet))
            .on_action(cx.listener(Self::on_mode_dungeon))
            .on_action(cx.listener(Self::on_mode_wiki))
            .on_action(cx.listener(Self::on_mode_workshop))
            .on_action(cx.listener(Self::on_workshop_prev_sub))
            .on_action(cx.listener(Self::on_workshop_next_sub))
            .on_action(cx.listener(Self::on_new_campaign))
            .on_action(cx.listener(Self::on_open_campaign))
            .on_action(cx.listener(Self::on_prev_dungeon))
            .on_action(cx.listener(Self::on_next_dungeon))
            .on_action(cx.listener(Self::on_new_character))
            .on_action(cx.listener(Self::on_switch_character))
            .on_action(cx.listener(Self::on_cycle_theme))
            .on_action(cx.listener(Self::on_toggle_help))
            .on_action(cx.listener(Self::on_close_help))
            // Top bar: nib mark + mode tabs (design-language.md §2).
            .child(
                div()
                    .flex()
                    .flex_col()
                    .bg(theme::surface())
                    .child(
                        div()
                            .h(gpui::px(design::TOP_BAR - design::HAIRLINE))
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .child(
                                svg()
                                    .path("blackletter-transparent.svg")
                                    .w(gpui::px(design::MARK))
                                    .h(gpui::px(design::MARK))
                                    .text_color(theme::accent()),
                            )
                            .child(self.tab("Sheet", self.mode == Mode::Sheet, cx))
                            .child(self.tab("Dungeon", self.mode == Mode::Dungeon, cx))
                            .child(self.tab("Wiki", self.mode == Mode::Wiki, cx))
                            .child(self.tab("Workshop", self.mode == Mode::Workshop, cx)),
                    )
                    .child(div().h(gpui::px(design::HAIRLINE)).bg(theme::border())),
            )
            // Center: the active mode's view. min_h_0 is load-bearing:
            // flex items default to min-height:auto (content-sized), so
            // without it this row grows past the window and the sheet's
            // scroll viewport never engages at short window heights.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .px_1()
                    .bg(theme::bg())
                    .child(
                        match (
                            self.mode,
                            self.dungeon.clone(),
                            self.sheet.clone(),
                            self.wiki.clone(),
                        ) {
                            (Mode::Workshop, _, _, _) => match (
                                self.wizard.clone(),
                                self.workshop_tab,
                                self.planner.clone(),
                            ) {
                                (Some(view), _, _) => view.into_any_element(),
                                (None, WorkshopTab::Planner, Some(view)) => div()
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .child(self.workshop_sub_bar(cx))
                                    .child(div().flex_1().min_h_0().child(view))
                                    .into_any_element(),
                                (None, WorkshopTab::Planner, None) => div()
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .child(self.workshop_sub_bar(cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_2xl()
                                            .child("Planner — needs the SRD corpus"),
                                    )
                                    .into_any_element(),
                                (None, WorkshopTab::Monsters, _) => div()
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .child(self.workshop_sub_bar(cx))
                                    .child(div().flex_1().min_h_0().child(
                                        self.monster_workshop.clone().expect("ensured on entry"),
                                    ))
                                    .into_any_element(),
                                (None, tab, _) => div()
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .child(self.workshop_sub_bar(cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_2xl()
                                            .child(match tab {
                                                WorkshopTab::Inspector => {
                                                    "Inspector — provenance tree & linter (Phase 2)"
                                                }
                                                WorkshopTab::Staging => {
                                                    "Staging — what-ifs & prep loadouts (Phase 3)"
                                                }
                                                WorkshopTab::Monsters => unreachable!(),
                                                WorkshopTab::Planner => unreachable!(),
                                            }),
                                    )
                                    .into_any_element(),
                            },
                            (Mode::Dungeon, Some(view), _, _) => view.into_any_element(),
                            (Mode::Dungeon, None, _, _) => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_2xl()
                                .child("Dungeon mode — open a campaign (ctrl-O)")
                                .into_any_element(),
                            (Mode::Sheet, _, Some(view), _) => view.into_any_element(),
                            (Mode::Sheet, _, None, _) => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_2xl()
                                .child("Sheet mode — open a campaign (ctrl-O)")
                                .into_any_element(),
                            (Mode::Wiki, _, _, Some(view)) => view.into_any_element(),
                            (Mode::Wiki, _, _, None) => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_2xl()
                                .child("Wiki — SRD corpus not found")
                                .into_any_element(),
                        },
                    )
                    .when_some(self.picker.clone(), |d, p| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .bg(theme::scrim())
                                .flex()
                                .flex_col()
                                .items_center()
                                .pt(gpui::px(56.))
                                .child(p),
                        )
                    }),
            )
            // Bottom chrome (design-language.md §2): hairline, 24px hotkey
            // tray (view keys only, wraps instead of clipping), hairline,
            // 24px status bar: mode badge + campaign/character left,
            // feedback + theme right.
            .child(div().h(gpui::px(design::HAIRLINE)).bg(theme::border()))
            .child(
                div()
                    .min_h(gpui::px(design::TRAY))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(gpui::px(design::SPACE_3))
                    .px_2()
                    .text_xs()
                    .bg(theme::surface())
                    .children(Self::keycaps(self.tray_keys(cx))),
            )
            .child(div().h(gpui::px(design::HAIRLINE)).bg(theme::border()))
            .child(
                div()
                    .h(gpui::px(design::STATUS))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .text_sm()
                    .bg(theme::surface())
                    .child({
                        let insert = self.mode == Mode::Wiki
                            && self.wiki.as_ref().is_some_and(|w| w.read(cx).insert_mode());
                        div()
                            .text_xs()
                            .text_color(if insert {
                                theme::good()
                            } else {
                                theme::muted()
                            })
                            .child(if insert { "INSERT" } else { "NORMAL" })
                    })
                    .child(
                        div()
                            .text_color(theme::muted())
                            .child(self.campaign_label(cx)),
                    )
                    // Campaign-layer line: `vault: <name>` when scoped,
                    // `vault: <name> (unscoped)` on the fallback, absent
                    // when no layer is loaded (the only feedback channel).
                    .when_some(self.vault_label.clone(), |d, v| {
                        d.child(div().text_xs().text_color(theme::dim()).child(v))
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(theme::muted())
                            .truncate()
                            .child(self.status.clone().unwrap_or_default()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::dim())
                            .child(theme::setting().label()),
                    ),
            )
            // `?` help overlay: the full binding list (globals live here,
            // not in the tray).
            .when(self.help, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .bg(theme::surface_alt())
                                .border_1()
                                .border_color(theme::border_strong())
                                .rounded(gpui::px(design::R_CARD))
                                .p_3()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().text_sm().text_color(theme::text()).child("Keys"))
                                .child(Self::help_section("GLOBAL", GLOBAL_KEYS))
                                .child(Self::help_section("SHEET", SHEET_KEYS))
                                .child(Self::help_section("DUNGEON", DUNGEON_KEYS))
                                .child(Self::help_section("WIKI", WIKI_KEYS))
                                .child(div().text_xs().text_color(theme::dim()).child("esc close")),
                        ),
                )
            })
    }
}

/// Hash of a file's bytes; None when unreadable (missing counts).
pub(super) fn file_hash(path: &std::path::Path) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let bytes = std::fs::read(path).ok()?;
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    Some(h.finish())
}
