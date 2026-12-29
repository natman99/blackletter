//! The campaigns slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    pub(super) fn on_open_campaign(
        &mut self,
        _: &OpenCampaign,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = cx.entity().downgrade();
        crate::files::pick_folder(
            move |picked, cx| {
                let Some(path) = picked else { return };
                let _ = root.update(cx, |view, cx| view.open_campaign(path, cx));
            },
            cx,
        );
    }

    pub(super) fn on_prev_dungeon(
        &mut self,
        _: &PrevDungeon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == Mode::Sheet {
            self.switch_sheet(-1, window, cx);
        } else {
            self.switch_dungeon(-1, window, cx);
        }
    }

    pub(super) fn on_next_dungeon(
        &mut self,
        _: &NextDungeon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == Mode::Sheet {
            self.switch_sheet(1, window, cx);
        } else {
            self.switch_dungeon(1, window, cx);
        }
    }

    /// Cycle the open dungeon within the campaign's `dungeons/` folder.
    /// The outgoing doc is saved first if dirty.
    pub fn switch_dungeon(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.session.campaign.clone() else {
            self.set_status("no campaign open (ctrl-O)", cx);
            return;
        };
        let campaign = crate::campaign::Campaign { root };
        let list = campaign.list_dungeons();
        if list.is_empty() {
            self.set_status("no dungeons in this campaign", cx);
            return;
        }
        let current = self
            .dungeon
            .as_ref()
            .and_then(|v| v.read(cx).doc().file.clone());
        let idx = list
            .iter()
            .position(|p| Some(p) == current.as_ref())
            .unwrap_or(0);
        let next = (idx as i32 + delta).rem_euclid(list.len() as i32) as usize;
        let path = list[next].clone();
        if let Some(view) = self.dungeon.take() {
            let id = view.entity_id();
            view.update(cx, |v, _| {
                v.save_if_dirty();
            });
            cx.global_mut::<Autosave>().unregister(id);
        }
        match DungeonDoc::load(&path) {
            Ok(doc) => {
                let name = doc.dungeon.name.clone();
                let view = self.build_dungeon_with(doc, Some(campaign.dungeons_dir()), cx);
                window.focus(&view.read(cx).focus_handle(cx), cx);
                self.set_status(format!("opened dungeon {name}"), cx);
            }
            Err(e) => self.set_status(format!("could not open {}: {e}", path.display()), cx),
        }
    }

    pub(super) fn on_new_campaign(
        &mut self,
        _: &NewCampaign,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = cx.entity().downgrade();
        crate::files::pick_folder(
            move |picked, cx| {
                let Some(path) = picked else { return };
                let _ = root.update(cx, |view, cx| view.new_campaign(path, cx));
            },
            cx,
        );
    }

    /// Point the app at an existing campaign folder; reports to the status bar.
    pub fn open_campaign(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if !crate::campaign::Campaign::is_campaign(&path) {
            self.set_status(format!("not a campaign folder: {}", path.display()), cx);
            return;
        }
        let campaign = crate::campaign::Campaign { root: path.clone() };
        self.session.campaign = Some(path);
        self.save_session(cx);
        // The campaign may ship a `corpus/` pack: rebuild the effective
        // corpus (base + campaign layer) before the views come back. A
        // broken pack is reported but never blocks opening the campaign.
        let corpus_note = match self.refresh_campaign_corpus() {
            Ok(())
                if self
                    .session
                    .campaign
                    .as_deref()
                    .is_some_and(|root| crate::session::campaign_corpus_dir(root).is_dir()) =>
            {
                " (+ campaign corpus)".to_string()
            }
            Ok(()) => String::new(),
            Err(e) => format!(" (campaign corpus not loaded: {e})"),
        };
        // The mode views are campaign-scoped: rebuild them lazily so the new
        // campaign's docs (and their save dirs) take over.
        self.dungeon = None;
        self.sheet = None;
        self.set_status(
            format!(
                "opened campaign {} — {} sheets, {} dungeons{corpus_note}",
                campaign.meta().name,
                campaign.list_characters().len(),
                campaign.list_dungeons().len()
            ),
            cx,
        );
    }

    /// Create the campaign skeleton in `path` (a fresh or empty folder) and open it.
    pub fn new_campaign(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        match crate::campaign::Campaign::create(path.clone()) {
            Ok(campaign) => {
                self.session.campaign = Some(path);
                self.save_session(cx);
                // A fresh campaign has no `corpus/` pack, but dropping
                // any previous campaign's layer here keeps the
                // effective corpus honest.
                let _ = self.refresh_campaign_corpus();
                self.set_status(format!("created campaign {}", campaign.meta().name), cx);
            }
            Err(e) => self.set_status(format!("could not create campaign: {e}"), cx),
        }
    }

    pub(super) fn save_session(&mut self, cx: &mut Context<Self>) {
        // The wiki's jump list is the live copy; fold it into the
        // session before writing (no wiki = leave the stored list).
        if let Some(wiki) = self.wiki.clone() {
            self.session.jumps = wiki.read(cx).jump_marks_for_session();
        }
        if let Some(path) = self.session_path.clone() {
            let _ = crate::session::save(&path, &self.session);
        }
    }

    #[allow(dead_code)] // read by tests; the tab bar will use it
    pub fn dungeon_view(&self) -> Option<&gpui::Entity<DungeonView>> {
        self.dungeon.as_ref()
    }

    #[allow(dead_code)] // read by sheet_view tests
    #[cfg(test)]
    pub fn workshop_tab(&self) -> WorkshopTab {
        self.workshop_tab
    }

    pub fn sheet_view(&self) -> Option<&gpui::Entity<SheetView>> {
        self.sheet.as_ref()
    }

    // Read by the wiki import tests; the app routes through the entity
    // it holds, so the binary never calls this.
    #[allow(dead_code)]
    #[must_use]
    pub fn wiki(&self) -> Option<&Entity<crate::wiki_view::WikiView>> {
        self.wiki.as_ref()
    }

    // Read by the session restore path (Task 1.2).
    #[allow(dead_code)]
    pub fn mode(&self) -> Mode {
        self.mode
    }
}
