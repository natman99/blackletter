//! The root view: mode tabs, the active mode's view, the status bar.
//!
//! The status bar is the app's only feedback channel (chonk rule): every
//! open/save/load/import path reports success AND failure here, never stderr.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Render, SharedString, Window,
    actions, div, prelude::*, svg,
};

use crate::autosave::Autosave;
use crate::design;
use crate::dungeon_view::{self, DungeonDoc, DungeonView};
use crate::session::{Session, StoredMode};
use crate::sheet_view::{self, SheetDoc, SheetView};
use crate::theme;
use blackletter_types::{database::corpus::Corpus, library::Library};
use std::path::PathBuf;
use std::sync::Arc;

mod campaign;
mod campaigns;
mod docs;
mod help;
mod modes;
mod render;
#[cfg(test)]
mod tests;
use render::file_hash;
mod workshop;

actions!(
    blackletter,
    [
        ModeSheet,
        ModeDungeon,
        ModeWiki,
        ModeWorkshop,
        WorkshopPrevSub,
        WorkshopNextSub,
        NewCampaign,
        OpenCampaign,
        PrevDungeon,
        NextDungeon,
        NewCharacter,
        SwitchCharacter,
        CycleTheme,
        ToggleHelp,
        CloseHelp
    ]
);

/// Static binding reference for the `?` overlay (mirrors the keybinding
/// tables in root/sheet/dungeon/wiki; keep in sync when rebinding).
const GLOBAL_KEYS: &[(&str, &str)] = &[
    ("ctrl-1/2/3/4", "sheet / dungeon / wiki / workshop"),
    ("ctrl-n", "new campaign"),
    ("ctrl-o", "open campaign"),
    ("ctrl-p", "switch character"),
    ("ctrl-shift-n", "new character"),
    ("ctrl-t", "cycle theme"),
    ("?", "this help"),
    ("esc", "close help"),
];
const SHEET_KEYS: &[(&str, &str)] = &[
    ("j/k", "move"),
    ("[ ]", "section"),
    ("enter", "expand"),
    ("e", "rename"),
    ("+/-", "level up/down"),
    ("w", "wiki lookup"),
    ("/", "add picker"),
    ("n", "new custom"),
    ("s / shift-s", "short/long rest"),
    ("d/f", "damage/heal"),
    ("z", "restore slot/charge/die"),
    ("a/v/c/x", "attack/save/check/damage roll"),
    ("u", "use charge"),
    ("shift-d", "delete grant"),
    ("shift-m", "remove class"),
    ("ctrl-z / ctrl-shift-z", "undo/redo"),
    ("ctrl-s", "save"),
];
const DUNGEON_KEYS: &[(&str, &str)] = &[
    ("h/j/k/l y/u/b/n", "move 8-way"),
    ("shift+dir", "select door"),
    ("d", "arm door"),
    ("ctrl-,/.", "prev/next dungeon"),
];
const WIKI_KEYS: &[(&str, &str)] = &[
    ("i", "query (type DSL or words)"),
    ("j/k", "move"),
    ("f", "facet drawer"),
    ("u", "parent (up one tier)"),
    ("shift-h/l", "sibling step"),
    ("ctrl-o/i", "jump back/fwd"),
    ("v", "compare pins"),
    ("d", "diff only (in compare)"),
    ("p", "pin"),
    ("s", "save smart query"),
    ("f2", "add to sheet"),
    ("r", "rule"),
    ("[ ]", "cycle kind"),
    ("esc", "close popover/drawer, leave insert"),
];

/// The app-wide keymap. Context-scoped contexts arrive with the modes; these
/// are global because mode switching and campaign open work from anywhere.
pub fn keybindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-1", ModeSheet, None),
        KeyBinding::new("ctrl-2", ModeDungeon, None),
        KeyBinding::new("ctrl-3", ModeWiki, None),
        KeyBinding::new("ctrl-4", ModeWorkshop, None),
        // Sub-tab chords inside the workshop; the wizard and the sheet
        // bind [ and ] in their own contexts and shadow these while
        // focused, and the handlers no-op outside the workshop tab.
        KeyBinding::new("[", WorkshopPrevSub, None),
        KeyBinding::new("]", WorkshopNextSub, None),
        KeyBinding::new("ctrl-n", NewCampaign, None),
        KeyBinding::new("ctrl-shift-n", NewCharacter, None),
        KeyBinding::new("ctrl-o", OpenCampaign, None),
        KeyBinding::new("ctrl-,", PrevDungeon, None),
        KeyBinding::new("ctrl-.", NextDungeon, None),
        KeyBinding::new("ctrl-p", SwitchCharacter, None),
        KeyBinding::new("ctrl-t", CycleTheme, None),
        KeyBinding::new("?", ToggleHelp, None),
        // esc closes the help overlay; context-scoped esc bindings
        // (wiki insert, picker, form) win over this global one.
        KeyBinding::new("esc", CloseHelp, None),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Sheet,
    Dungeon,
    Wiki,
    Workshop,
}

/// Sub-tabs inside the Workshop tab (workshop plan): the Planner is
/// live; Inspector/Staging are the Phase 2/3 homes already claimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkshopTab {
    #[default]
    Planner,
    Inspector,
    Staging,
    Monsters,
}

pub struct RootView {
    mode: Mode,
    status: Option<SharedString>,
    focus_handle: FocusHandle,
    session: Session,
    session_path: Option<PathBuf>,
    /// The effective corpus: base (vendored SRD + system pack) with the
    /// open campaign's `corpus/` layer merged on top (campaign rows win
    /// on duplicate indexes). `None` disables the pickers.
    corpus: Option<Arc<Corpus>>,
    /// The corpus before the campaign layer, kept so switching
    /// campaigns rebuilds the effective corpus instead of stacking.
    corpus_base: Option<Corpus>,
    /// SYSTEM house-rules file (roadmap item 3); the campaign's own
    /// `house-rules.json` layers on top at refresh time. `None` in
    /// tests keeps the GUI off real config files.
    overrides_path: Option<PathBuf>,
    /// The custom-content library (plan Task 4.3), loaded at startup and
    /// saved on every change; every sheet view shares this one entity.
    library: Entity<Library>,
    /// Where the library persists; `None` (tests) keeps it in memory only.
    library_path: Option<PathBuf>,
    /// Hash of library.json as we last read or wrote it: the file
    /// watcher's echo-suppression (our own saves must not reload).
    library_file_hash: std::cell::Cell<u64>,
    dungeon: Option<Entity<DungeonView>>,
    sheet: Option<Entity<SheetView>>,
    /// The reference wiki (plan wiki Phase C); rebuilt whenever the
    /// effective corpus changes.
    wiki: Option<Entity<crate::wiki_view::WikiView>>,
    /// The campaign-notes layer (campaign plan C2): loaded from
    /// `session.vault` (Shale's index, read-only), scoped to the open
    /// campaign's folder name when a vault subfolder matches.
    campaign_layer: Option<Arc<blackletter_types::campaign::CampaignIndex>>,
    /// `vault: <dir name>` / `vault: <dir name> (unscoped)` for the
    /// status bar; None when no layer is loaded (nothing shown).
    vault_label: Option<String>,
    /// Cheap layer identity (vault, campaign, note count, unscoped);
    /// on Wiki-tab entry a changed identity rebuilds the open wiki.
    campaign_layer_sig: Option<(PathBuf, Option<PathBuf>, usize, bool)>,
    /// The new-character wizard (plan Task 5.1), open as a full view.
    wizard: Option<Entity<crate::wizard::WizardView>>,
    workshop_tab: WorkshopTab,
    planner: Option<Entity<crate::planner_view::PlannerView>>,
    monster_workshop: Option<Entity<crate::monster_workshop::MonsterWorkshopView>>,
    /// The character-switch picker (ctrl-p).
    picker: Option<Entity<crate::picker::Picker>>,
    /// Live OS-appearance follower (system theme); installed once the
    /// window exists (`init_theme`).
    _appearance_sub: Option<gpui::Subscription>,
    /// The `?` keybinding help overlay (design-language.md §2: global
    /// keys live here, the hotkey tray shows view keys only).
    help: bool,
}

impl RootView {
    pub fn new(
        cx: &mut gpui::App,
        session: Session,
        session_path: Option<PathBuf>,
        corpus: Option<Arc<Corpus>>,
        library: Library,
        library_path: Option<PathBuf>,
        overrides_path: Option<PathBuf>,
    ) -> Self {
        let library = cx.new(|_| library);
        let mode = session.mode.into();
        let mut view = Self {
            mode,
            status: None,
            focus_handle: cx.focus_handle(),
            session,
            session_path,
            corpus_base: corpus.as_ref().map(|c| (**c).clone()),
            corpus,
            library,
            library_path,
            library_file_hash: std::cell::Cell::new(0),
            overrides_path,
            dungeon: None,
            sheet: None,
            wiki: None,
            campaign_layer: None,
            vault_label: None,
            campaign_layer_sig: None,
            wizard: None,
            workshop_tab: WorkshopTab::default(),
            planner: None,
            monster_workshop: None,
            picker: None,
            _appearance_sub: None,
            help: false,
        };
        // The session's campaign may ship a `corpus/` pack; merge it on
        // top of the base so a reopened campaign restores its content.
        if let Err(e) = view.refresh_campaign_corpus() {
            eprintln!("campaign corpus pack not loaded: {e}");
        }
        if view.corpus.is_none() {
            view.status = Some("SRD corpus not found — pickers disabled".into());
        }
        view
    }

    /// Rebuild the effective corpus from the base plus the open
    /// campaign's `corpus/` folder (merged last: campaign rows win on
    /// duplicate indexes). Returns the pack's error text when the merge
    /// failed; the base corpus stays usable either way.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// Install the persisted theme and start following the OS appearance.
    /// Called once the window exists (main.rs, before the first frame).
    pub fn init_theme(&mut self, window: &mut Window) {
        theme::set_theme(self.session.theme, window.appearance());
        self._appearance_sub = Some(window.observe_window_appearance(|window, _cx| {
            // Only the System setting tracks the OS; set_theme no-ops when
            // the resolved palette is unchanged, so explicit themes stay put.
            if theme::set_theme(theme::setting(), window.appearance()) {
                window.refresh();
            }
        }));
    }

    fn on_cycle_theme(&mut self, _: &CycleTheme, window: &mut Window, cx: &mut Context<Self>) {
        self.session.theme = self.session.theme.next();
        theme::set_theme(self.session.theme, window.appearance());
        self.save_session(cx);
        let resolved = match self.session.theme {
            crate::theme::ThemeSetting::System => {
                format!(
                    "system ({})",
                    if theme::is_dark() { "dark" } else { "light" }
                )
            }
            s => s.label().to_string(),
        };
        self.set_status(format!("theme: {resolved}  (ctrl-t cycles)"), cx);
        window.refresh();
    }

    /// Report a line in the status bar (chonk rule: success lines too).
    pub fn set_status(&mut self, line: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some(line.into());
        cx.notify();
    }

    pub(crate) fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        // Session persists on mode change: the file is tiny and this is the
        // moment both the mode and a representative window size are known.
        self.session.mode = mode.into();
        let b = window.bounds();
        self.session.window_size = Some((f32::from(b.size.width), f32::from(b.size.height)));
        self.save_session(cx);
        // Focus the incoming view unconditionally (live bug 2026-11-29:
        // clicking the Sheet/Dungeon tab only focused a *newly built*
        // view, so switching back to an existing one left the keyboard
        // parked until a second click).
        match mode {
            Mode::Dungeon => {
                self.ensure_dungeon(window, cx);
                if let Some(view) = self.dungeon.clone() {
                    window.focus(&view.read(cx).focus_handle(cx), cx);
                }
            }
            Mode::Wiki => {
                // Reload the layer on Wiki-tab entry (staleness contract):
                // if its identity moved since the open wiki was built,
                // drop the wiki so ensure_wiki rebuilds it with the
                // fresh layer.
                let before = self.campaign_layer_sig.clone();
                self.refresh_campaign_layer();
                if self.wiki.is_some() && self.campaign_layer_sig != before {
                    self.wiki = None;
                }
                self.ensure_wiki(window, cx);
                if let Some(view) = self.wiki.clone() {
                    window.focus(&view.read(cx).focus_handle(cx), cx);
                }
            }
            Mode::Sheet => {
                self.ensure_sheet(window, cx);
                if let Some(view) = self.sheet.clone() {
                    window.focus(&view.read(cx).focus_handle(cx), cx);
                }
            }
            Mode::Workshop => {
                // The wizard is a pane, not a modal: leaving the tab
                // keeps the draft (the entity survives, unrendered);
                // re-entry hands it the keyboard back. With no draft
                // the Planner takes the keyboard (it survives too —
                // branches and computed diffs are simply there on
                // return); only the placeholder panes park focus on
                // the root.
                if let Some(view) = self.wizard.clone() {
                    window.focus(&view.read(cx).focus_handle(cx), cx);
                } else if self.workshop_tab == WorkshopTab::Planner {
                    self.ensure_planner(window, cx);
                } else if self.workshop_tab == WorkshopTab::Monsters {
                    self.ensure_monster_workshop(window, cx);
                } else {
                    window.focus(&self.focus_handle, cx);
                }
            }
        }
        cx.notify();
    }
}
