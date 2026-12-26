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
    fn refresh_campaign_corpus(&mut self) -> Result<(), String> {
        // The wiki indexes the effective corpus AND the campaign layer;
        // force both rebuilds (the vault index is hundreds of rows —
        // reloading here is microseconds, and there is no watcher).
        self.wiki = None;
        self.refresh_campaign_layer();
        let Some(root) = self.session.campaign.clone() else {
            let Some(base) = self.corpus_base.clone() else {
                self.corpus = None;
                return Ok(());
            };
            let mut corpus = base;
            let report = self.apply_house_rules(&mut corpus);
            self.corpus = Some(Arc::new(corpus));
            return report;
        };
        let dir = crate::session::campaign_corpus_dir(&root);
        if !dir.is_dir() {
            let Some(base) = self.corpus_base.clone() else {
                self.corpus = None;
                return Ok(());
            };
            let mut corpus = base;
            let report = self.apply_house_rules(&mut corpus);
            self.corpus = Some(Arc::new(corpus));
            return report;
        }
        // With no vendored SRD the campaign pack still loads on its own.
        let mut corpus = self.corpus_base.clone().unwrap_or_default();
        match corpus.merge_dir(&dir) {
            Ok(()) => {
                // House rules fold over EVERY content layer, re-applied
                // on each refresh: a campaign row can shadow a
                // house-ruled index, and a bad rules file must not
                // cost the campaign its pack — the corpus stays
                // unruled and the problems are reported.
                let report = self.apply_house_rules(&mut corpus);
                self.corpus = Some(Arc::new(corpus));
                report
            }
            Err(e) => {
                self.corpus = self.corpus_base.clone().map(Arc::new);
                Err(format!("{e:#}"))
            }
        }
    }

    /// (Re)load the campaign-notes layer from `session.vault`. Never
    /// errors: a missing DB, unreadable DB, or schema mismatch already
    /// degrades to an empty layer inside `CampaignIndex::load`. When a
    /// campaign folder is open, scope the layer to the vault subfolder
    /// of the same name (`Endara/…` when `campaign/Endara` is open);
    /// if that prefix matches nothing, keep the whole vault and say so
    /// in the status bar (a renamed campaign must not blank the layer).
    fn refresh_campaign_layer(&mut self) {
        self.campaign_layer = None;
        self.vault_label = None;
        self.campaign_layer_sig = None;
        let Some(vault) = self.session.vault.clone() else {
            return;
        };
        let full = blackletter_types::campaign::CampaignIndex::load(&vault);
        if full.is_empty() {
            return;
        }
        let prefix = self
            .session
            .campaign
            .as_ref()
            .and_then(|c| c.file_name())
            .map(|n| format!("{}/", n.to_string_lossy()));
        let (layer, unscoped) = match &prefix {
            Some(p) => {
                let scoped = full.scoped(p);
                if scoped.is_empty() {
                    (full, true)
                } else {
                    (scoped, false)
                }
            }
            None => (full, false),
        };
        let name = vault.file_name().map_or_else(
            || vault.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.vault_label = Some(if unscoped {
            format!("vault: {name} (unscoped)")
        } else {
            format!("vault: {name}")
        });
        self.campaign_layer_sig = Some((
            vault,
            self.session.campaign.clone(),
            layer.notes().len(),
            unscoped,
        ));
        self.campaign_layer = Some(Arc::new(layer));
    }

    /// The status-bar campaign-layer line (`vault: <name>`), for tests;
    /// the render path reads the same field.
    #[allow(dead_code)] // read by tests; the status bar renders it
    pub fn vault_status(&self) -> Option<String> {
        self.vault_label.clone()
    }

    /// Fold the house-rules files (system first, campaign last — same
    /// precedence as the corpus packs) into the effective corpus.
    /// Returns every problem found, joined; the corpus keeps whatever
    /// rules applied cleanly before the first failure.
    fn apply_house_rules(&self, corpus: &mut Corpus) -> Result<(), String> {
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Some(p) = &self.overrides_path {
            paths.push(p.clone());
        }
        if let Some(root) = &self.session.campaign {
            paths.push(crate::session::campaign_overrides_path(root));
        }
        let mut problems: Vec<String> = Vec::new();
        for p in &paths {
            match blackletter_types::overrides::Overrides::load(p) {
                Ok(ov) => {
                    if let Err(e) = ov.apply(corpus) {
                        problems.extend(e);
                    }
                }
                Err(e) => problems.push(format!("house rules {p:?}: {e:#}")),
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }

    /// The effective corpus (base + campaign layer). Read by tests; the
    /// views hold their own clones.
    #[allow(dead_code)]
    pub fn corpus(&self) -> Option<&Arc<Corpus>> {
        self.corpus.as_ref()
    }

    /// The shared custom-content library entity (plan Task 4.3).
    #[cfg(test)] // used by the sheet tests' library-seeding helpers
    pub fn library(&self) -> &Entity<Library> {
        &self.library
    }

    /// Cache the library to disk (Task 4.3: everything added shows up in
    /// future sessions). False when no path is configured or the write
    /// failed; the caller reports.
    pub fn save_library(&self, cx: &gpui::App) -> bool {
        let Some(path) = &self.library_path else {
            return false;
        };
        let ok = self.library.read(cx).save(path).is_ok();
        if ok {
            // Record what we just wrote so the watcher ignores its own
            // echo (2026-12-04: agent writes via MCP library_* tools
            // land in the same file the GUI saves).
            self.library_file_hash.set(file_hash(path).unwrap_or(0));
        }
        ok
    }

    /// Poll library.json every couple of seconds: an external writer
    /// (the MCP server taking agent scrapes) changes the file, the
    /// entity reloads, and every picker plus the wiki follows. Own
    /// saves are suppressed by the recorded hash; an unreadable file
    /// keeps the in-memory library — never a silent reset.
    pub fn start_library_watch(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(path) = self.library_path.clone() else {
            return;
        };
        self.library_file_hash.set(file_hash(&path).unwrap_or(0));
        let me = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let Some(root) = me.upgrade() else { return };
                let Some(hash) = file_hash(&path) else {
                    continue;
                };
                root.update(cx, |r, cx| {
                    if hash == r.library_file_hash.get() {
                        return;
                    }
                    r.library_file_hash.set(hash);
                    match blackletter_types::library::Library::load(&path) {
                        Ok(lib) => r.library.update(cx, |l, cx| {
                            *l = lib;
                            cx.notify();
                        }),
                        Err(e) => eprintln!(
                            "blackletter: {} unreadable ({e:#}) — keeping the in-memory library",
                            path.display()
                        ),
                    }
                });
            }
        })
        .detach();
    }

    #[cfg(test)]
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

    fn on_toggle_help(&mut self, _: &ToggleHelp, _window: &mut Window, cx: &mut Context<Self>) {
        self.help = !self.help;
        cx.notify();
    }

    fn on_close_help(&mut self, _: &CloseHelp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.help {
            self.help = false;
            cx.notify();
        }
    }

    /// View-specific hotkeys for the bottom tray (design-language.md §2:
    /// globals live behind `?`, the tray shows only the current view's
    /// keys). Wraps instead of clipping at narrow widths.
    fn tray_keys(&self, cx: &App) -> Vec<(&'static str, &'static str)> {
        match self.mode {
            Mode::Workshop => match (&self.wizard, self.workshop_tab) {
                (Some(_), _) => vec![("enter", "next"), ("esc", "discard draft")],
                (None, WorkshopTab::Planner) => vec![
                    ("f", "fork"),
                    ("+/-", "branch level"),
                    ("j/k", "cursor"),
                    ("a", "ASI picker"),
                    ("t", "feat picker"),
                    ("s", "subclass picker"),
                    ("r", "rebuild"),
                    ("c", "commit"),
                    ("d", "discard"),
                    ("x", "pin"),
                    ("shift-x", "unpin"),
                    ("[ ]", "sub-tabs"),
                ],
                (None, WorkshopTab::Monsters) => vec![
                    ("1-4", "templates"),
                    ("/", "clone from SRD"),
                    ("enter", "edit row"),
                    ("+/-", "bump"),
                    ("t", "add trait"),
                    ("a", "add action"),
                    ("x", "delete row"),
                    ("ctrl-s", "export"),
                    ("[ ]", "sub-tabs"),
                ],
                (None, _) => vec![("ctrl-shift-n", "new character"), ("[ ]", "sub-tabs")],
            },
            Mode::Sheet => vec![
                ("j/k", "move"),
                ("[ ]", "section"),
                ("enter", "expand"),
                ("w", "wiki"),
                ("/", "add"),
                ("shift-d", "delete"),
            ],
            Mode::Dungeon => vec![
                ("h/j/k/l", "move"),
                ("shift+dir", "door"),
                ("d", "arm door"),
                ("ctrl-,/.", "dungeons"),
            ],
            Mode::Wiki => {
                let insert = self.wiki.as_ref().is_some_and(|w| w.read(cx).insert_mode());
                if insert {
                    vec![("esc", "done"), ("enter", "commit")]
                } else {
                    let compare =
                        self.wiki.as_ref().is_some_and(|w| w.read(cx).compare_mode());
                    let mut keys = vec![
                        ("i", "query"),
                        ("j/k", "move"),
                        ("f", "filters"),
                        ("u", "parent"),
                        ("shift-h/l", "sibling"),
                        ("ctrl-o/i", "jump back/fwd"),
                        ("v", "compare"),
                        // `d` only means something while the matrix is
                        // up: the tray shows it only then.
                        ("p", "pin"),
                        ("s", "save query"),
                        ("shift-s", "spell list"),
                        ("f2", "add"),
                        ("r", "rule"),
                        ("[ ]", "kind"),
                    ];
                    if compare {
                        // Insert after the compare entry it modifies.
                        keys.insert(7, ("d", "diff"));
                    }
                    keys
                }
            }
        }
    }

    /// One tray/help entry: keycap in mono `subtext`, label muted
    /// (design-language.md §2).
    fn keycap(key: &'static str, label: &'static str) -> gpui::Div {
        div()
            .flex()
            .gap_1()
            .items_center()
            .child(
                div()
                    .font_family(crate::design::MONO)
                    .text_color(theme::subtext())
                    .child(key),
            )
            .child(div().text_color(theme::muted()).child(label))
    }

    fn keycaps(entries: Vec<(&'static str, &'static str)>) -> Vec<gpui::Div> {
        entries
            .into_iter()
            .map(|(k, l)| Self::keycap(k, l))
            .collect()
    }

    fn help_section(title: &'static str, rows: &[(&'static str, &'static str)]) -> gpui::Div {
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .w(gpui::px(72.))
                    .text_xs()
                    .text_color(theme::muted())
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_wrap()
                    .gap_x(gpui::px(design::SPACE_3))
                    .gap_y(gpui::px(design::SPACE_1))
                    .text_xs()
                    .children(rows.iter().map(|(k, l)| Self::keycap(k, l))),
            )
    }

    /// "Campaign · Character" for the status bar's left side.
    fn campaign_label(&self, cx: &App) -> SharedString {
        let campaign = self
            .session
            .campaign
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let character = self
            .sheet
            .as_ref()
            .map(|s| s.read(cx).character_name())
            .unwrap_or_default();
        match (campaign.is_empty(), character.is_empty()) {
            (true, true) => String::new(),
            (true, false) => character,
            (false, true) => campaign,
            (false, false) => format!("{campaign} · {character}"),
        }
        .into()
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
    fn build_sheet(&mut self, cx: &mut Context<Self>) -> Entity<SheetView> {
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
    fn remember_open_sheet(&mut self, view: &gpui::Entity<SheetView>, cx: &mut Context<Self>) {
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
    fn on_new_character(&mut self, _: &NewCharacter, window: &mut Window, cx: &mut Context<Self>) {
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
    fn on_wizard_finish(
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

    fn sheet_doc_or_new(&self) -> (SheetDoc, Option<PathBuf>) {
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
    fn on_switch_character(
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

    fn on_character_pick(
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
    fn open_sheet_at(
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

    fn build_sheet_with(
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
    fn build_dungeon(&mut self, cx: &mut Context<Self>) -> Entity<DungeonView> {
        let (doc, dir) = self.dungeon_doc_or_new();
        self.build_dungeon_with(doc, dir, cx)
    }

    fn build_dungeon_with(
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

    fn dungeon_doc_or_new(&self) -> (DungeonDoc, Option<PathBuf>) {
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

    fn on_mode_sheet(&mut self, _: &ModeSheet, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(Mode::Sheet, window, cx);
    }

    fn on_mode_dungeon(&mut self, _: &ModeDungeon, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(Mode::Dungeon, window, cx);
    }

    fn on_mode_wiki(&mut self, _: &ModeWiki, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(Mode::Wiki, window, cx);
    }

    fn on_mode_workshop(&mut self, _: &ModeWorkshop, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(Mode::Workshop, window, cx);
    }

    fn on_workshop_prev_sub(
        &mut self,
        _: &WorkshopPrevSub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_workshop_sub(-1, window, cx);
    }

    fn on_workshop_next_sub(
        &mut self,
        _: &WorkshopNextSub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_workshop_sub(1, window, cx);
    }

    fn cycle_workshop_sub(&mut self, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        // [ and ] are bound at the root context; everywhere else they
        // belong to another view (or nothing) — no-op here.
        if self.mode != Mode::Workshop || self.wizard.is_some() {
            return;
        }
        let idx = match self.workshop_tab {
            WorkshopTab::Planner => 0,
            WorkshopTab::Inspector => 1,
            WorkshopTab::Staging => 2,
            WorkshopTab::Monsters => 3,
        };
        self.workshop_tab = match (idx + dir + 4) % 4 {
            0 => WorkshopTab::Planner,
            1 => WorkshopTab::Inspector,
            2 => WorkshopTab::Staging,
            _ => WorkshopTab::Monsters,
        };
        match self.workshop_tab {
            WorkshopTab::Planner => self.ensure_planner(window, cx),
            WorkshopTab::Monsters => self.ensure_monster_workshop(window, cx),
            _ => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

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
            v.set_party(blackletter_types::workshop::PartySnapshot::from_characters(&party), cx);
        });
        window.focus(&view.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn on_planner_commit(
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

    fn on_open_campaign(&mut self, _: &OpenCampaign, _: &mut Window, cx: &mut Context<Self>) {
        let root = cx.entity().downgrade();
        crate::files::pick_folder(
            move |picked, cx| {
                let Some(path) = picked else { return };
                let _ = root.update(cx, |view, cx| view.open_campaign(path, cx));
            },
            cx,
        );
    }

    fn on_prev_dungeon(&mut self, _: &PrevDungeon, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Sheet {
            self.switch_sheet(-1, window, cx);
        } else {
            self.switch_dungeon(-1, window, cx);
        }
    }

    fn on_next_dungeon(&mut self, _: &NextDungeon, window: &mut Window, cx: &mut Context<Self>) {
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

    fn on_new_campaign(&mut self, _: &NewCampaign, _: &mut Window, cx: &mut Context<Self>) {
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

    fn save_session(&mut self, cx: &mut Context<Self>) {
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

    /// The Workshop's internal sub-tab strip ([ / ] walk it).
    fn workshop_sub_bar(&self, cx: &Context<Self>) -> impl IntoElement {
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
    fn tab(&self, label: &'static str, active: bool, cx: &Context<Self>) -> impl IntoElement {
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
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .child(self.monster_workshop.clone().expect("ensured on entry")),
                                    )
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
fn file_hash(path: &std::path::Path) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let bytes = std::fs::read(path).ok()?;
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    Some(h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn open(cx: &mut TestAppContext) -> (gpui::WindowHandle<RootView>, gpui::Entity<RootView>) {
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            crate::autosave::Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                None,
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
            .unwrap();
        let root = window.root(cx).unwrap();
        (window, root)
    }

    fn mode(cx: &TestAppContext, root: &gpui::Entity<RootView>) -> Mode {
        cx.read(|cx| root.read(cx).mode())
    }

    #[gpui::test]
    fn library_watch_picks_up_external_writes(cx: &mut TestAppContext) {
        // The MCP server (agent scrape) writes library.json behind the
        // app's back; the watcher reloads the shared entity. Temp dir
        // only — never real config paths.
        let dir = std::env::temp_dir().join(format!("bl_libwatch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.json");
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            crate::autosave::Autosave::init(cx);
        });
        let root = cx.update(|cx| {
            cx.new(|cx| {
                RootView::new(
                    cx,
                    Session::default(),
                    None,
                    None,
                    Library::default(),
                    Some(path.clone()),
                    None,
                )
            })
        });
        root.update(cx, |r, cx| r.start_library_watch(cx));
        let mut lib = Library::default();
        lib.spells.insert(
            "Scraped Spark".into(),
            blackletter_types::sheet::spells::Spell {
                name: "Scraped Spark".into(),
                level: 1,
                ..Default::default()
            },
        );
        lib.save(&path).unwrap();
        cx.background_executor
            .advance_clock(std::time::Duration::from_secs(3));
        cx.run_until_parked();
        let has = root.read_with(cx, |r, cx| {
            r.library().read(cx).spells.contains_key("Scraped Spark")
        });
        assert!(has, "the external library.json write was picked up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn question_mark_toggles_help_and_esc_closes_it(cx: &mut TestAppContext) {
        let (window, root) = open(cx);
        assert!(!cx.read(|cx| root.read(cx).help));
        cx.simulate_keystrokes(window.into(), "?");
        cx.run_until_parked();
        assert!(cx.read(|cx| root.read(cx).help));
        cx.simulate_keystrokes(window.into(), "esc");
        cx.run_until_parked();
        assert!(!cx.read(|cx| root.read(cx).help));
    }

    #[gpui::test]
    fn startup_folds_house_rules_into_the_corpus(cx: &mut TestAppContext) {
        let dir =
            std::env::temp_dir().join(format!("blackletter_root_overrides_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rules = dir.join("house-rules.json");
        std::fs::write(
            &rules,
            r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"GM ruling"}]"#,
        )
        .unwrap();
        let srd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let corpus = Arc::new(
            Corpus::load(&srd, blackletter_types::database::reference::Edition::Y2014).unwrap(),
        );
        let root = cx.add_window(|_window, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                Some(corpus),
                Library::default(),
                None,
                Some(rules.clone()),
            )
        });
        // The effective corpus carries the ruled value AND the citation;
        // the wiki index stamps the row for the detail badge.
        let root = root.root(cx).unwrap();
        cx.read(|cx| {
            let root = root.read(cx);
            let c = root.corpus().expect("corpus");
            assert_eq!(c.spell("fireball").unwrap().level, 4);
            assert!(c.is_house_ruled("fireball"));
            assert_eq!(c.house_rules["fireball"][0].source, "GM ruling");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn ctrl_t_cycles_theme_and_reports_it(cx: &mut TestAppContext) {
        let (window, root) = open(cx);
        // Theme state is a thread-local; don't assume the fresh default,
        // just that one chord advances the cycle exactly one step.
        let want = crate::theme::setting().next();
        cx.simulate_keystrokes(window.into(), "ctrl-t");
        cx.run_until_parked();
        assert_eq!(crate::theme::setting(), want);
        cx.read(|cx| {
            let line = root.read(cx).status.clone().unwrap_or_default();
            assert!(line.contains(want.label()), "status bar was: {line}");
        });
        let want2 = want.next();
        cx.simulate_keystrokes(window.into(), "ctrl-t");
        cx.run_until_parked();
        assert_eq!(crate::theme::setting(), want2);
    }

    #[gpui::test]
    fn ctrl_chords_switch_modes(cx: &mut TestAppContext) {
        let (window, root) = open(cx);
        assert_eq!(mode(cx, &root), Mode::Sheet);
        cx.simulate_keystrokes(window.into(), "ctrl-2");
        cx.run_until_parked();
        assert_eq!(mode(cx, &root), Mode::Dungeon);
        cx.simulate_keystrokes(window.into(), "ctrl-1");
        cx.run_until_parked();
        assert_eq!(mode(cx, &root), Mode::Sheet);
    }

    #[gpui::test]
    fn mode_change_persists_to_the_session_file(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("bl_session_persist_{}", std::process::id()));
        let path = dir.join("session.json");
        let _ = std::fs::remove_file(&path);
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            crate::autosave::Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session::default(),
                Some(path.clone()),
                None,
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-2");
        cx.run_until_parked();
        let saved = crate::session::load(&path);
        assert_eq!(saved.mode, crate::session::StoredMode::Dungeon);
        assert!(saved.window_size.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Write a minimal sheet JSON into `path`; the name is the marker
    /// the assertions read back.
    fn write_sheet(path: &std::path::Path, name: &str) {
        let character = blackletter_types::Character::new(
            name.to_string(),
            1,
            blackletter_types::HitPoints {
                current: 8,
                max: 8,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            blackletter_types::class::ClassType::Fighter,
            blackletter_types::AbilityScores::default(),
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_string_pretty(&character).unwrap()).unwrap();
    }

    #[gpui::test]
    fn startup_reopens_the_session_sheet_not_the_alphabetical_first(cx: &mut TestAppContext) {
        // Live-check hole: `session.sheets` was written but never read,
        // so every launch opened the campaign's first character.
        let dir = std::env::temp_dir().join(format!("bl_session_sheet_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::campaign::Campaign::create(dir.clone()).unwrap();
        let chars = crate::campaign::Campaign { root: dir.clone() }.characters_dir();
        write_sheet(&chars.join("Aldric.json"), "Aldric");
        write_sheet(&chars.join("Zeda.json"), "Zeda");

        let mut session = Session::default();
        session.campaign = Some(dir.clone());
        session.sheets = vec![chars.join("Zeda.json")];
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            crate::autosave::Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            RootView::new(cx, session, None, None, Library::default(), None, None)
        });
        let root = window.root(cx).unwrap();
        window
            .update(cx, |view, window, cx| {
                view.ensure_sheet(window, cx);
            })
            .unwrap();
        let opened = cx.read(|cx| {
            root.read(cx)
                .sheet
                .as_ref()
                .map(|v| v.read(cx).doc().file.clone())
        });
        assert_eq!(
            opened.flatten().as_deref(),
            Some(chars.join("Zeda.json").as_path())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn a_sheet_outside_the_campaign_folder_can_be_opened(cx: &mut TestAppContext) {
        // Live-check hole: ctrl-p and the cycle keys only reach the
        // campaign's characters/ dir; a stray sheet was unreachable.
        let dir = std::env::temp_dir().join(format!("bl_loose_sheet_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loose = dir.join("elsewhere").join("Loose.json");
        write_sheet(&loose, "Loose");
        let (window, root) = open(cx);
        window
            .update(cx, |view, window, cx| {
                view.open_sheet_path(&loose, window, cx);
            })
            .unwrap();
        let opened = cx.read(|cx| {
            root.read(cx).sheet.as_ref().map(|v| {
                (
                    v.read(cx).doc().file.clone(),
                    v.read(cx).doc().character.name.clone(),
                )
            })
        });
        let (file, name) = opened.expect("sheet view built");
        assert_eq!(file.as_deref(), Some(loose.as_path()));
        assert_eq!(name, "Loose");
        // And it lands in the session stack for the next launch.
        assert_eq!(
            cx.read(|cx| root.read(cx).session.sheets.clone()),
            vec![loose.clone()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn open_campaign_reports_happy_and_error_paths(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("bl_open_campaign_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (_window, root) = open(cx);

        // A plain folder is refused; the session keeps no campaign.
        std::fs::create_dir_all(&dir).unwrap();
        root.update(cx, |view, cx| view.open_campaign(dir.clone(), cx));
        assert!(cx.read(|cx| root.read(cx).session.campaign.is_none()));

        // A real campaign folder opens and is remembered in the session.
        // Its `corpus/` pack layers onto the corpus (campaign wins).
        crate::campaign::Campaign::create(dir.clone()).unwrap();
        std::fs::create_dir_all(dir.join("corpus")).unwrap();
        std::fs::write(
            dir.join("corpus").join("5e-SRD-Feats.json"),
            r#"[{"index":"probe-feat","name":"Probe Feat","prerequisites":[],"desc":["probe"],"url":""}]"#,
        )
        .unwrap();
        root.update(cx, |view, cx| view.open_campaign(dir.clone(), cx));
        assert_eq!(
            cx.read(|cx| root.read(cx).session.campaign.clone()),
            Some(dir.clone())
        );
        assert!(
            cx.read(|cx| root
                .read(cx)
                .corpus()
                .is_some_and(|c| c.feats.iter().any(|f| f.index == "probe-feat"))),
            "campaign corpus pack must merge on open"
        );

        // Switching to a campaign without a pack drops the layer — the
        // effective corpus is rebuilt from the base, never stacked.
        let dir2 =
            std::env::temp_dir().join(format!("bl_open_campaign_{}_two", std::process::id()));
        crate::campaign::Campaign::create(dir2.clone()).unwrap();
        root.update(cx, |view, cx| view.open_campaign(dir2.clone(), cx));
        assert!(
            cx.read(|cx| root
                .read(cx)
                .corpus()
                .is_none_or(|c| c.feats.iter().all(|f| f.index != "probe-feat"))),
            "campaign corpus layer must not leak into other campaigns"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    /// A root with the fixture vault configured, a campaign folder of
    /// `campaign_name` open, and the SRD corpus loaded (the wiki needs
    /// it). Everything lives under one temp dir — never external paths.
    fn wiki_layer_env(
        cx: &mut TestAppContext,
        campaign_name: &str,
    ) -> (
        gpui::WindowHandle<RootView>,
        gpui::Entity<RootView>,
        PathBuf,
    ) {
        let dir = std::env::temp_dir().join(format!(
            "bl_wiki_layer_{}_{}",
            std::process::id(),
            campaign_name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = dir.join("Dnd");
        blackletter_types::campaign::fixture::create_fixture_vault(&vault).expect("fixture vault");
        let campaign = dir.join(campaign_name);
        crate::campaign::Campaign::create(campaign.clone()).expect("campaign folder");
        let srd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let corpus = Arc::new(
            Corpus::load(&srd, blackletter_types::database::reference::Edition::Y2014)
                .expect("vendored corpus loads"),
        );
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            crate::autosave::Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session {
                    vault: Some(vault.clone()),
                    ..Session::default()
                },
                None,
                Some(corpus),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
            .unwrap();
        let root = window.root(cx).unwrap();
        root.update(cx, |view, cx| view.open_campaign(campaign.clone(), cx));
        (window, root, dir)
    }

    #[gpui::test]
    fn wiki_tab_loads_the_campaign_layer_scoped_to_the_campaign(cx: &mut TestAppContext) {
        let (window, root, dir) = wiki_layer_env(cx, "Endara");
        // Enter the Wiki tab: the wiki builds with the campaign layer,
        // scoped by the campaign folder's name ("Endara/").
        cx.simulate_keystrokes(window.into(), "ctrl-3");
        cx.run_until_parked();
        cx.read(|cx| {
            let root = root.read(cx);
            assert_eq!(root.vault_status().as_deref(), Some("vault: Dnd"));
            let wiki = root.wiki().expect("wiki built on tab entry");
            let counts = wiki.read(cx).rail_counts();
            assert!(
                counts.contains(&(blackletter_types::wiki::WikiKind::Character, 2)),
                "rail counts must include the campaign Character rows: {counts:?}"
            );
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn campaign_without_a_matching_vault_folder_falls_back_unscoped(cx: &mut TestAppContext) {
        let (window, root, dir) = wiki_layer_env(cx, "Menocht");
        cx.simulate_keystrokes(window.into(), "ctrl-3");
        cx.run_until_parked();
        cx.read(|cx| {
            let root = root.read(cx);
            assert_eq!(
                root.vault_status().as_deref(),
                Some("vault: Dnd (unscoped)"),
                "a campaign named differently than its vault folder keeps the whole layer"
            );
            let wiki = root.wiki().expect("wiki built");
            let counts = wiki.read(cx).rail_counts();
            assert!(
                counts.contains(&(blackletter_types::wiki::WikiKind::Character, 2)),
                "the unscoped fallback still feeds the layer: {counts:?}"
            );
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn no_vault_key_means_no_campaign_layer_and_no_status(cx: &mut TestAppContext) {
        let (window, root) = open(cx);
        cx.simulate_keystrokes(window.into(), "ctrl-3");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).vault_status()), None);
    }

    /// The [ / ] sub-tab chords inside the Workshop (workshop plan):
    /// bound at the root context and wired to handlers — the missing
    /// `.on_action` wiring pitfall makes a bound key silently dead, so
    /// this drives the keystrokes, not the methods.
    #[gpui::test]
    fn the_workshop_sub_tab_chords_cycle_planner_inspector_staging(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(crate::wizard::wizard_keys());
            cx.bind_keys(crate::planner_view::planner_keys());
            cx.bind_keys(crate::monster_workshop::monster_workshop_keys());
            Autosave::init(cx);
        });
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let corpus = std::sync::Arc::new(
            blackletter_types::database::corpus::Corpus::load(
                &dir,
                blackletter_types::database::reference::Edition::Y2014,
            )
            .expect("vendored corpus loads"),
        );
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                Some(corpus),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-4");
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        assert_eq!(root.read_with(cx, |r, _| r.mode()), Mode::Workshop);
        assert_eq!(
            root.read_with(cx, |r, _| r.workshop_tab()),
            WorkshopTab::Planner,
            "the Planner is the default sub-tab"
        );
        // The Planner took the keyboard on entry; [ and ] are bound at
        // the root context and must still reach the root handlers.
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        assert_eq!(
            root.read_with(cx, |r, _| r.workshop_tab()),
            WorkshopTab::Inspector,
            "] advances the sub-tab"
        );
        cx.simulate_keystrokes(window.into(), "] ]");
        cx.run_until_parked();
        assert_eq!(
            root.read_with(cx, |r, _| r.workshop_tab()),
            WorkshopTab::Monsters,
            "] reaches the Monsters sub-tab"
        );
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        assert_eq!(
            root.read_with(cx, |r, _| r.workshop_tab()),
            WorkshopTab::Planner,
            "] wraps back to the Planner"
        );
        cx.simulate_keystrokes(window.into(), "[");
        cx.run_until_parked();
        assert_eq!(
            root.read_with(cx, |r, _| r.workshop_tab()),
            WorkshopTab::Monsters,
            "[ walks backwards"
        );
    }

    /// Live-GUI finding (2026-12-14 probe): ctrl-shift-n opened the
    /// wizard from the Sheet tab but did nothing from the Workshop's
    /// Planner sub-tab, where the Planner entity holds focus. This
    /// mirrors that exact sequence — the chord must reach the root's
    /// NewCharacter handler no matter which view has the keyboard.
    #[gpui::test]
    fn ctrl_shift_n_opens_the_wizard_from_the_planner(cx: &mut gpui::TestAppContext) {
        use crate::autosave::Autosave;
        use crate::session::Session;
        cx.update(|cx| {
            cx.bind_keys(keybindings());
            cx.bind_keys(crate::sheet_view::keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(crate::wizard::wizard_keys());
            cx.bind_keys(crate::planner_view::planner_keys());
            cx.bind_keys(crate::monster_workshop::monster_workshop_keys());
            Autosave::init(cx);
        });
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let corpus = std::sync::Arc::new(
            blackletter_types::database::corpus::Corpus::load(
                &dir,
                blackletter_types::database::reference::Edition::Y2014,
            )
            .expect("vendored corpus loads"),
        );
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session {
                    mode: crate::session::StoredMode::Workshop,
                    ..Session::default()
                },
                None,
                Some(corpus),
                Library::default(),
                None,
                None,
            )
        });
        window
            .update(cx, |view, window, cx| {
                view.init_theme(window);
                // Mirror main.rs's startup path for a restored workshop
                // session: sheet + planner built, keyboard on the
                // Planner — no ctrl-4 chord involved.
                view.ensure_sheet(window, cx);
                view.ensure_planner(window, cx);
            })
            .unwrap();
        let root = window.root(cx).unwrap();
        assert_eq!(root.read_with(cx, |r, _| r.mode()), Mode::Workshop);
        assert!(
            root.read_with(cx, |r, _| r.planner().is_some()),
            "the Planner is built and focused on workshop restore"
        );
        // The chord that silently died in the live probe.
        cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
        cx.run_until_parked();
        assert!(
            root.read_with(cx, |r, _| r.wizard().is_some()),
            "ctrl-shift-n opens the wizard while the Planner holds focus"
        );
        // …and the wizard must HOLD the keyboard: set_mode early-returns
        // when the mode is unchanged (already Workshop), skipping its
        // focus handoff, so the wizard rendered with focus parked on the
        // Planner (live probe: every keystroke logged ctx=[]).
        let focused = window
            .update(cx, |_, window, cx| window.focused(cx))
            .unwrap();
        let wizard_handle = root
            .read_with(cx, |r, cx| r.wizard().unwrap().read(cx).focus_handle(cx));
        assert_eq!(
            focused.as_ref(),
            Some(&wizard_handle),
            "the wizard holds window focus after ctrl-shift-n from the Planner"
        );
    }
}
