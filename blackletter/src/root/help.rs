//! The help slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    pub(super) fn on_toggle_help(
        &mut self,
        _: &ToggleHelp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.help = !self.help;
        cx.notify();
    }

    pub(super) fn on_close_help(
        &mut self,
        _: &CloseHelp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.help {
            self.help = false;
            cx.notify();
        }
    }

    /// View-specific hotkeys for the bottom tray (design-language.md §2:
    /// globals live behind `?`, the tray shows only the current view's
    /// keys). Wraps instead of clipping at narrow widths.
    pub(super) fn tray_keys(&self, cx: &App) -> Vec<(&'static str, &'static str)> {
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
                    let compare = self
                        .wiki
                        .as_ref()
                        .is_some_and(|w| w.read(cx).compare_mode());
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
    pub(super) fn keycap(key: &'static str, label: &'static str) -> gpui::Div {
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

    pub(super) fn keycaps(entries: Vec<(&'static str, &'static str)>) -> Vec<gpui::Div> {
        entries
            .into_iter()
            .map(|(k, l)| Self::keycap(k, l))
            .collect()
    }

    pub(super) fn help_section(
        title: &'static str,
        rows: &[(&'static str, &'static str)],
    ) -> gpui::Div {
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
    pub(super) fn campaign_label(&self, cx: &App) -> SharedString {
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
}
