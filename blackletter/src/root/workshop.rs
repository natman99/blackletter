//! The workshop slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    /// Build (if needed), load from the open sheet, and focus the
    /// Planner. Corpus-less installs keep the root focused (the
    /// Planner has nothing to reason about).
    pub fn ensure_planner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.planner.is_none() {
            let Some(corpus) = self.corpus.clone() else {
                window.focus(&self.focus_handle, cx);
                return;
            };
            let root = cx.entity().downgrade();
            let view = cx.new(|cx| {
                crate::planner_view::PlannerView::new(
                    corpus,
                    move |c, window, cx| {
                        root.update(cx, |r, cx| r.on_planner_commit(c, window, cx))
                            .ok();
                    },
                    cx,
                )
            });
            self.planner = Some(view.clone());
        }
        let planner = self.planner.clone().expect("just built");
        if let Some(sheet) = self.sheet.clone() {
            let c = sheet.read(cx).doc().character.clone();
            let path = sheet.read(cx).doc().file.clone();
            planner.update(cx, |p, cx| p.load(&c, path.as_deref(), cx));
        }
        window.focus(&planner.read(cx).focus_handle(cx), cx);
    }

    /// The Planner's commit: the branch character replaces the open
    /// sheet in one undo snapshot (ctrl-z on the sheet reverts).
    /// Build (if needed) and focus the Monster Workshop. With a
    /// campaign open it also carries the campaign root (export
    /// target) and a party snapshot for the matchup rail.
    pub fn ensure_monster_workshop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.monster_workshop.is_none() {
            let Some(corpus) = self.corpus.clone() else {
                window.focus(&self.focus_handle, cx);
                return;
            };
            let view = cx.new(|cx| {
                let mut v = crate::monster_workshop::MonsterWorkshopView::new(corpus, cx);
                v.set_entity(cx.entity());
                v
            });
            self.monster_workshop = Some(view.clone());
        }
        let view = self.monster_workshop.clone().expect("just built");
        let root = self.session.campaign.clone();
        let party: Vec<blackletter_types::sheet::Character> = root
            .as_ref()
            .map(|root| {
                let campaign = crate::campaign::Campaign { root: root.clone() };
                campaign
                    .list_characters()
                    .into_iter()
                    .filter_map(|path| {
                        crate::sheet_view::SheetDoc::load(&campaign.characters_dir().join(&path))
                            .map(|doc| doc.character)
                            .ok()
                    })
                    .collect()
            })
            .unwrap_or_default();
        view.update(cx, |v, cx| {
            v.set_campaign_root(root);
            v.set_party(
                blackletter_types::workshop::PartySnapshot::from_characters(&party),
                cx,
            );
        });
        window.focus(&view.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn on_planner_commit(
        &mut self,
        c: blackletter_types::sheet::Character,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = c.name.clone();
        match self.sheet.clone() {
            Some(sheet) => {
                sheet.update(cx, |v, _| v.replace_character(c));
                self.set_status(
                    format!("planner branch committed for {name} (ctrl-z undoes)"),
                    cx,
                );
            }
            None => self.set_status("planner commit needs an open sheet", cx),
        }
    }
}
