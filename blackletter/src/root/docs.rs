//! The docs slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    /// Build (if needed) and focus the dungeon view. Also called at startup
    /// when the session restores into dungeon mode.
    pub fn ensure_dungeon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dungeon.is_none() {
            let view = self.build_dungeon(cx);
            window.focus(&view.read(cx).focus_handle(cx), cx);
        }
    }

    /// Build (if needed) and focus the sheet view.
    pub fn ensure_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.is_none() {
            let view = self.build_sheet(cx);
            window.focus(&view.read(cx).focus_handle(cx), cx);
        }
    }

    /// Build the wiki if needed; never touch focus. The `w` lookup needs
    /// this: grabbing focus before the lookup is known to succeed reads
    /// as a tab-switch on a miss (and re-enters the sheet's update).
    pub(crate) fn build_wiki(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Entity<crate::wiki_view::WikiView>> {
        if let Some(view) = &self.wiki {
            return Some(view.clone());
        }
        let Some(corpus) = self.corpus.clone() else {
            self.status = Some("wiki needs the SRD corpus — open a campaign (ctrl-O)".into());
            return None;
        };
        let weak = cx.entity().downgrade();
        let campaign = self.campaign_layer.clone();
        let campaign_root = self.session.campaign.clone();
        let view = cx.new(|app| {
            let mut view = crate::wiki_view::WikiView::new(
                corpus,
                self.library.clone(),
                Some(weak),
                campaign,
                campaign_root,
                app,
            );
            view.follow_library(app);
            view
        });
        self.wiki = Some(view.clone());
        // The jump list rides the session file: ctrl-o/ctrl-i survive
        // a restart.
        let jumps = self.session.jumps.clone();
        view.update(cx, |v, _cx| v.load_jumps(&jumps));
        Some(view)
    }

    /// Build (if needed) and focus the wiki view. The wiki rides the
    /// effective corpus; with none loaded it stays unbuilt and the
    /// render arm says why.
    pub fn ensure_wiki(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.build_wiki(cx) {
            window.focus(&view.read(cx).focus_handle(cx), cx);
        }
    }

    /// Build the sheet view (first character of the campaign, else a fresh
    /// doc) and register its autosave saver.
    pub(super) fn build_sheet(&mut self, cx: &mut Context<Self>) -> Entity<SheetView> {
        let (doc, dir) = self.sheet_doc_or_new();
        self.open_doc(doc, dir, cx)
    }

    /// Open `doc` as the sheet view (wizard-created characters arrive this
    /// way, plan Task 5.1), registering its autosave saver.
    pub fn open_doc(
        &mut self,
        doc: SheetDoc,
        dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Entity<SheetView> {
        let root = cx.entity().downgrade();
        let view = sheet_view::build(
            doc,
            dir.clone(),
            self.corpus.clone(),
            self.library.clone(),
            root,
            cx,
        );
        let weak = view.downgrade();
        let id = view.entity_id();
        cx.global_mut::<Autosave>().register(
            id,
            Box::new(move |cx| weak.update(cx, |v, _| v.save_if_dirty()).unwrap_or(false)),
        );
        self.sheet = Some(view.clone());
        self.remember_open_sheet(&view, cx);
        view
    }

    /// Record the open sheet in the session (most-recent-first) so the
    /// next launch re-opens the sheet that was actually on screen rather
    /// than the campaign's alphabetically-first character.
    pub(super) fn remember_open_sheet(
        &mut self,
        view: &gpui::Entity<SheetView>,
        cx: &mut Context<Self>,
    ) {
        if let Some(file) = view.read(cx).doc().file.clone()
            && self.session.sheets.first() != Some(&file)
        {
            self.session.sheets.retain(|p| *p != file);
            self.session.sheets.insert(0, file);
            self.session.sheets.truncate(8);
            self.save_session(cx);
        }
    }

    #[cfg(test)]
    pub fn wizard(&self) -> Option<&Entity<crate::wizard::WizardView>> {
        self.wizard.as_ref()
    }

    #[cfg(test)]
    pub fn planner(&self) -> Option<&Entity<crate::planner_view::PlannerView>> {
        self.planner.as_ref()
    }

    /// Open the new-character wizard (ctrl-shift-n).
    pub(super) fn on_new_character(
        &mut self,
        _: &NewCharacter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(corpus) = self.corpus.clone() else {
            self.set_status("the wizard needs the SRD corpus — it was not found", cx);
            return;
        };
        if self.wizard.is_some() {
            // A draft already exists: re-enter the workshop, keep it.
            self.set_mode(Mode::Workshop, window, cx);
            return;
        }
        let root = cx.entity().downgrade();
        let view = cx.new(|cx| {
            crate::wizard::WizardView::new(
                corpus,
                self.library.clone(),
                move |outcome, window, cx| {
                    root.update(cx, |r, cx| r.on_wizard_finish(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        let handle = view.read(cx).focus_handle(cx);
        self.wizard = Some(view);
        self.set_mode(Mode::Workshop, window, cx);
        // set_mode early-returns when the mode is unchanged (e.g. ctrl-
        // shift-n pressed while the Workshop tab is already open), and
        // that early return skips its focus handoff — the wizard would
        // render with the keyboard parked elsewhere (live probe: every
        // keystroke logged ctx=[]). Hand it focus unconditionally.
        window.focus(&handle, cx);
        self.set_status("new character wizard", cx);
    }

    /// The wizard's answer: on success, adopt the character as the open
    /// sheet and save it into the campaign (when one is open).
    pub(super) fn on_wizard_finish(
        &mut self,
        outcome: crate::wizard::WizardOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::wizard::WizardOutcome::Finished(character) = outcome else {
            // Escape discards the draft; the workshop tab stays open in
            // its empty state. The wizard holds window focus, and gpui
            // clears focus when the focused entity is dropped (the drop
            // lands after this update frame — reclaiming afterwards
            // loses to it), so the root reclaims focus *before* the
            // wizard is released.
            self.set_status("draft discarded", cx);
            window.focus(&self.focus_handle, cx);
            self.wizard = None;
            cx.notify();
            return;
        };
        let name = character.name.clone();
        let dir = self
            .session
            .campaign
            .as_ref()
            .map(|root| crate::campaign::Campaign { root: root.clone() }.characters_dir());
        let mut doc = SheetDoc::with_character(*character);
        if let Some(dir) = dir.clone() {
            match doc.save_to_dir(&dir) {
                Ok(Some(p)) => self.set_status(
                    format!(
                        "created {name} (saved {})",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    cx,
                ),
                Ok(None) => self.set_status(format!("created {name}"), cx),
                Err(e) => self.set_status(format!("created {name} — save failed: {e}"), cx),
            }
        } else {
            self.set_status(
                format!("created {name} — open a campaign (ctrl-O) to save it"),
                cx,
            );
        }
        self.mode = Mode::Sheet;
        self.session.mode = StoredMode::Sheet;
        self.save_session(cx);
        let view = self.open_doc(doc, dir, cx);
        // Focus before releasing the wizard (see the cancel-branch note:
        // dropping the focused entity clears focus after the frame).
        window.focus(&view.read(cx).focus_handle(cx), cx);
        self.wizard = None;
        cx.notify();
    }

    pub(super) fn sheet_doc_or_new(&self) -> (SheetDoc, Option<PathBuf>) {
        // `session.sheets` is the last-open-first stack: startup re-opens
        // the sheet the app was actually looking at, not the campaign's
        // alphabetically-first character (live check 2026-12-11: the
        // field was written but never read, so every launch opened the
        // wrong sheet).
        if let Some(last) = self.session.sheets.first()
            && let Ok(doc) = SheetDoc::load(last)
        {
            let dir = last.parent().map(std::path::Path::to_path_buf);
            return (doc, dir);
        }
        if let Some(root) = &self.session.campaign {
            let campaign = crate::campaign::Campaign { root: root.clone() };
            let dir = campaign.characters_dir();
            if let Some(first) = campaign.list_characters().into_iter().next()
                && let Ok(doc) = SheetDoc::load(&first)
            {
                return (doc, Some(dir));
            }
            return (SheetDoc::new(campaign.meta().name), Some(dir));
        }
        (SheetDoc::new("New Sheet"), None)
    }

    /// Open a sheet file at an ARBITRARY path — outside the campaign's
    /// `characters/` folder, which the ctrl-p picker and cycle keys
    /// cannot reach. Saves land beside the file.
    pub fn open_sheet_path(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The CLI arg implies the Sheet tab regardless of the stored mode.
        self.set_mode(Mode::Sheet, window, cx);
        match SheetDoc::load(path) {
            Ok(doc) => {
                let dir = path.parent().map(std::path::Path::to_path_buf);
                let view = self.open_doc(doc, dir, cx);
                window.focus(&view.read(cx).focus_handle(cx), cx);
                self.set_status(format!("opened sheet {}", path.display()), cx);
            }
            Err(e) => self.set_status(format!("could not open {}: {e}", path.display()), cx),
        }
    }

    /// Cycle the open sheet within the campaign's `characters/` folder.
    pub fn switch_sheet(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.session.campaign.clone() else {
            self.set_status("no campaign open (ctrl-O)", cx);
            return;
        };
        let campaign = crate::campaign::Campaign { root };
        let list = campaign.list_characters();
        if list.is_empty() {
            self.set_status("no sheets in this campaign", cx);
            return;
        }
        let current = self
            .sheet
            .as_ref()
            .and_then(|v| v.read(cx).doc().file.clone());
        let idx = list
            .iter()
            .position(|p| Some(p) == current.as_ref())
            .unwrap_or(0);
        let next = (idx as i32 + delta).rem_euclid(list.len() as i32) as usize;
        let path = list[next].clone();
        self.open_sheet_at(&campaign.characters_dir(), &path, window, cx);
    }

    /// `ctrl-p`: a picker over the campaign's characters (the cycle keys
    /// stay for quick switching; this is the "jump straight there" path).
    pub(super) fn on_switch_character(
        &mut self,
        _: &SwitchCharacter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        let Some(root) = self.session.campaign.clone() else {
            self.set_status("no campaign open (ctrl-O)", cx);
            return;
        };
        let campaign = crate::campaign::Campaign { root };
        let list = campaign.list_characters();
        if list.is_empty() {
            self.set_status("no sheets in this campaign", cx);
            return;
        }
        let rows: Vec<(String, String, String)> = list
            .iter()
            .map(|p| {
                let name = p
                    .file_stem()
                    .map_or_else(|| "?".to_string(), |s| s.to_string_lossy().into_owned());
                (p.display().to_string(), name, String::new())
            })
            .collect();
        let root_ent = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            crate::picker::Picker::with_rows(
                crate::picker::PickKind::Character,
                rows,
                move |outcome, window, cx| {
                    root_ent
                        .update(cx, |r, cx| r.on_character_pick(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.set_status(
            "character picker: type to filter, enter opens, esc closes",
            cx,
        );
    }

    pub(super) fn on_character_pick(
        &mut self,
        outcome: crate::picker::PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        if let crate::picker::PickerOutcome::Chosen(index) = outcome {
            let path = PathBuf::from(&index);
            let dir = path
                .parent()
                .map_or_else(|| PathBuf::from("."), |p| p.to_path_buf());
            self.open_sheet_at(&dir, &path, window, cx);
            return;
        }
        if let Some(view) = self.sheet.as_ref() {
            window.focus(&view.read(cx).focus_handle(cx), cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
    }

    /// Close the current sheet (saving if dirty) and open `path`.
    pub(super) fn open_sheet_at(
        &mut self,
        characters_dir: &std::path::Path,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.sheet.take() {
            let id = view.entity_id();
            view.update(cx, |v, _| {
                v.save_if_dirty();
            });
            cx.global_mut::<Autosave>().unregister(id);
        }
        match SheetDoc::load(path) {
            Ok(doc) => {
                let _ = characters_dir;
                let name = doc.character.name.clone();
                let view = self.build_sheet_with(doc, Some(characters_dir.to_path_buf()), cx);
                window.focus(&view.read(cx).focus_handle(cx), cx);
                self.set_status(format!("opened sheet {name}"), cx);
            }
            Err(e) => self.set_status(format!("could not open {}: {e}", path.display()), cx),
        }
    }

    pub(super) fn build_sheet_with(
        &mut self,
        doc: SheetDoc,
        dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Entity<SheetView> {
        let root = cx.entity().downgrade();
        let view = sheet_view::build(
            doc,
            dir,
            self.corpus.clone(),
            self.library.clone(),
            root,
            cx,
        );
        let weak = view.downgrade();
        let id = view.entity_id();
        cx.global_mut::<Autosave>().register(
            id,
            Box::new(move |cx| weak.update(cx, |v, _| v.save_if_dirty()).unwrap_or(false)),
        );
        self.sheet = Some(view.clone());
        self.remember_open_sheet(&view, cx);
        view
    }

    /// Build the dungeon view (first dungeon of the campaign, else a fresh
    /// doc) and register its autosave saver.
    pub(super) fn build_dungeon(&mut self, cx: &mut Context<Self>) -> Entity<DungeonView> {
        let (doc, dir) = self.dungeon_doc_or_new();
        self.build_dungeon_with(doc, dir, cx)
    }

    pub(super) fn build_dungeon_with(
        &mut self,
        doc: DungeonDoc,
        dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Entity<DungeonView> {
        let root = cx.entity().downgrade();
        let view = dungeon_view::build(doc, dir, root, cx);
        let weak = view.downgrade();
        let id = view.entity_id();
        cx.global_mut::<Autosave>().register(
            id,
            Box::new(move |cx| weak.update(cx, |v, _| v.save_if_dirty()).unwrap_or(false)),
        );
        self.dungeon = Some(view.clone());
        view
    }

    pub(super) fn dungeon_doc_or_new(&self) -> (DungeonDoc, Option<PathBuf>) {
        if let Some(root) = &self.session.campaign {
            let campaign = crate::campaign::Campaign { root: root.clone() };
            let dir = campaign.dungeons_dir();
            if let Some(first) = campaign.list_dungeons().into_iter().next()
                && let Ok(doc) = DungeonDoc::load(&first)
            {
                return (doc, Some(dir));
            }
            return (DungeonDoc::new(campaign.meta().name), Some(dir));
        }
        (DungeonDoc::new("New Dungeon"), None)
    }
}
