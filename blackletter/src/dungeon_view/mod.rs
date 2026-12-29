//! The dungeon map view: canvas rendering + full keyboard CRUD.
//!
//! Key model (mirrors the old tracker, plus keyboard door selection):
//! the cursor is a *cell*; `hjkl`/`yubn` move it 8-way; `d` arms a door and
//! the next direction (or `,`/`.` for stairs) places it; `shift`+direction
//! selects the door that way for editing (`t` trap, `s` secret, `c` open,
//! `L` lock cycle, `Del` delete); room toggles apply when the cursor is on a
//! room and no door is selected. `?` shows the full keymap in-app.

mod actions;
mod doc;
mod edit;
mod paint;
mod render;
pub use render::build;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use glam::Vec2;
use gpui::{
    Context, FocusHandle, Focusable, KeyBinding, MouseButton, Pixels, Point, Render, SharedString,
    WeakEntity, Window, actions, div, prelude::*, px,
};

use blackletter_dungeon::dungeon::path;
use blackletter_dungeon::model::{
    Connection, Direction, Door, DoorId, Dungeon, FloorId, Lock, Room, RoomId, VerticalKind,
};

use crate::field::{Field, FieldElement, FieldOwner};
use crate::root::RootView;
use crate::theme;
pub use doc::DungeonDoc;
use paint::Geometry;

pub const DUNGEON_CTX: &str = "Dungeon";
/// Active while the one-line editor is open: the dungeon keys go quiet and the
/// field keys take over (shale's context-scoped chord scheme).
pub const FIELD_CTX: &str = "Field";

/// One room's inspector content: labeled badge rows, not shorthand.
/// The one-line editor rides in the panel when one is open.
struct PanelRoom {
    name: String,
    trap: (&'static str, gpui::Hsla),
    enemies: (&'static str, gpui::Hsla),
    loot: (&'static str, gpui::Hsla),
    status: Vec<(String, gpui::Hsla)>,
    notes: String,
}

/// 18px badge for the inspector rows (design-language.md §4): tint fill,
/// semantic text; a bare "-" stays plain muted text.
fn state_badge(value: &str, color: gpui::Hsla) -> gpui::AnyElement {
    if value == "-" {
        return div()
            .text_color(theme::muted())
            .child("-")
            .into_any_element();
    }
    div()
        .h(gpui::px(crate::design::BADGE))
        .px(gpui::px(6.0))
        .flex()
        .items_center()
        .rounded_full()
        .bg(theme::tint(color, 0.15))
        .text_color(color)
        .child(value.to_string())
        .into_any_element()
}

/// Labeled inspector row: fixed muted label column + badge(s).
fn badge_row(label: &'static str, value: (&str, gpui::Hsla)) -> gpui::AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .py_1()
        .child(div().w(px(56.0)).text_color(theme::muted()).child(label))
        .child(state_badge(value.0, value.1))
        .into_any_element()
}

/// Room inspector, docked top-right (design-language.md §5):
/// `surface_alt()` card with a 1px `border_strong()` edge and labeled
/// badge rows for Traps/Enemies/Loot/Status.
fn room_panel(
    data: (Option<PanelRoom>, bool),
    entity: gpui::Entity<DungeonView>,
) -> impl IntoElement {
    let (room, field_open) = data;
    let mut this = div()
        .absolute()
        .top_10()
        .right_2()
        .w(px(240.0))
        .p_3()
        .bg(theme::surface_alt())
        .border_1()
        .border_color(theme::border_strong())
        .text_xs()
        .text_color(theme::text());
    match room {
        Some(r) => {
            this = this
                .child(div().text_color(theme::accent()).child(r.name))
                .child(badge_row("TRAPS", r.trap))
                .child(badge_row("ENEMIES", r.enemies))
                .child(badge_row("LOOT", r.loot))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .child(div().w(px(56.0)).text_color(theme::muted()).child("STATUS"))
                        .when(r.status.is_empty(), |d| {
                            d.child(div().text_color(theme::muted()).child("-"))
                        })
                        .children(r.status.iter().map(|(v, c)| state_badge(v, *c))),
                );
            if !r.notes.is_empty() && !field_open {
                this = this.child(div().pt_1().text_color(theme::muted()).child(r.notes));
            }
        }
        None => {
            this = this.child(
                div()
                    .text_color(theme::muted())
                    .child("no room under cursor"),
            )
        }
    }
    if field_open {
        this = this.child(div().mt_2().child(FieldElement::new(entity)));
    }
    this
}

/// `$after` hook for [`crate::field_key_actions!`]: cut/paste change the text,
/// and nothing downstream reranks off a dungeon field.
pub fn after_field_change(_v: &mut DungeonView, _cx: &mut gpui::Context<DungeonView>) {}

actions!(
    dungeon,
    [
        MoveWest,
        MoveSouth,
        MoveNorth,
        MoveEast,
        MoveNw,
        MoveNe,
        MoveSw,
        MoveSe,
        SelectDoorWest,
        SelectDoorSouth,
        SelectDoorNorth,
        SelectDoorEast,
        SelectDoorNw,
        SelectDoorNe,
        SelectDoorSw,
        SelectDoorSe,
        ArmDoor,
        FloorUp,
        FloorDown,
        CycleFloorUp,
        CycleFloorDown,
        PartyHere,
        JumpParty,
        JumpEntrance,
        PathBetween,
        PathEntrance,
        DeleteThing,
        ToggleTrap,
        ToggleSecret,
        ToggleC,
        ToggleExit,
        ToggleEnemies,
        ToggleLoot,
        CycleLock,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        Undo,
        Redo,
        SaveDungeon,
        Cancel,
        ToggleHelp,
        RenameRoom,
        EditNotes,
    ]
);

pub fn keybindings() -> Vec<KeyBinding> {
    let ctx = Some(DUNGEON_CTX);
    let mut kb: Vec<KeyBinding> = Vec::new();
    macro_rules! bind {
        ($($key:literal => $action:ident),* $(,)?) => {
            $( kb.push(KeyBinding::new($key, $action, ctx)); )*
        };
    }
    bind!(
        "h" => MoveWest,
        "j" => MoveSouth,
        "k" => MoveNorth,
        "l" => MoveEast,
        "y" => MoveNw,
        "u" => MoveNe,
        "b" => MoveSw,
        "n" => MoveSe,
        "shift-h" => SelectDoorWest,
        "shift-j" => SelectDoorSouth,
        "shift-k" => SelectDoorNorth,
        "shift-l" => SelectDoorEast,
        "shift-y" => SelectDoorNw,
        "shift-u" => SelectDoorNe,
        "shift-b" => SelectDoorSw,
        "shift-n" => SelectDoorSe,
        "d" => ArmDoor,
        "," => FloorUp,
        "." => FloorDown,
        "[" => CycleFloorUp,
        "]" => CycleFloorDown,
        "space" => PartyHere,
        "shift-t" => JumpParty,
        "g" => JumpEntrance,
        "p" => PathBetween,
        "shift-p" => PathEntrance,
        "delete" => DeleteThing,
        "backspace" => DeleteThing,
        "t" => ToggleTrap,
        "s" => ToggleSecret,
        "c" => ToggleC,
        "x" => ToggleExit,
        "e" => ToggleEnemies,
        "o" => ToggleLoot,
        "ctrl-l" => CycleLock,
        "ctrl-=" => ZoomIn,
        "ctrl-shift-=" => ZoomIn,
        "ctrl--" => ZoomOut,
        "=" => ZoomReset,
        "0" => ZoomReset,
        "ctrl-z" => Undo,
        "ctrl-shift-z" => Redo,
        "ctrl-y" => Redo,
        "ctrl-s" => SaveDungeon,
        "escape" => Cancel,
        "?" => ToggleHelp,
        "enter" => RenameRoom,
        "shift-o" => EditNotes,
    );
    kb
}

pub struct DungeonView {
    doc: DungeonDoc,
    /// Folder new saves land in (from the open campaign).
    dungeons_dir: Option<PathBuf>,
    cursor: glam::IVec2,
    active_floor: FloorId,
    selected_door: Option<DoorId>,
    pending_door: bool,
    path_overlay: Option<(Vec<RoomId>, bool)>,
    zoom: f32,
    pan: Vec2,
    /// Bounds the view was fit to. Frozen so adding rooms does not re-zoom;
    /// cleared when a re-fit is wanted (floor switch, reset).
    fit_ref: Option<(glam::IVec2, glam::IVec2)>,
    geo: Option<Geometry>,
    show_help: bool,
    dragging: Option<Point<Pixels>>,
    /// An active one-line editor: what it edits, and its text.
    field: Option<(FieldTarget, Field)>,
    /// Stands in for `field()` when no field is active (the trait wants a `&`).
    blank: Field,
    focus_handle: FocusHandle,
    root: WeakEntity<RootView>,
}

/// What the active [`Field`] edits.
#[derive(Clone, Copy)]
pub enum FieldTarget {
    RoomName(RoomId),
    RoomNotes(RoomId),
}

impl DungeonView {
    pub fn new(
        doc: DungeonDoc,
        dungeons_dir: Option<PathBuf>,
        root: WeakEntity<RootView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let entrance = doc.dungeon.room(doc.dungeon.entrance);
        let (cursor, active_floor) = entrance
            .map(|r| (r.position, r.floor))
            .unwrap_or((glam::IVec2::ZERO, FloorId(0)));
        Self {
            doc,
            dungeons_dir,
            cursor,
            active_floor,
            selected_door: None,
            pending_door: false,
            path_overlay: None,
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit_ref: None,
            geo: None,
            show_help: false,
            dragging: None,
            field: None,
            blank: Field::new(""),
            focus_handle: cx.focus_handle(),
            root,
        }
    }

    #[allow(dead_code)] // used by tests; the floor badge will read it too
    pub fn active_floor_id(&self) -> FloorId {
        self.active_floor
    }

    #[allow(dead_code)] // read by tests and the future tab bar
    pub fn doc(&self) -> &DungeonDoc {
        &self.doc
    }

    #[allow(dead_code)] // campaign switches land in Phase 2.5
    pub fn set_dungeons_dir(&mut self, dir: Option<PathBuf>) {
        self.dungeons_dir = dir;
    }

    fn report(&self, line: impl Into<SharedString>, cx: &mut Context<Self>) {
        let line = line.into();
        let root = self.root.clone();
        cx.defer(move |cx| {
            root.update(cx, |root, cx| root.set_status(line, cx)).ok();
        });
    }
}
impl FieldOwner for DungeonView {
    fn field(&self) -> &Field {
        self.field.as_ref().map_or(&self.blank, |(_, f)| f)
    }

    fn field_mut(&mut self) -> &mut Field {
        match &mut self.field {
            Some((_, f)) => f,
            None => &mut self.blank,
        }
    }

    fn family(&self) -> SharedString {
        crate::design::MONO.into()
    }

    fn size(&self) -> f32 {
        12.0
    }

    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Printable characters reach the active field through this; with no field
/// active the view claims no selection and swallows nothing.
impl gpui::EntityInputHandler for DungeonView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (_, f) = self.field.as_ref()?;
        let (text, used) = f.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.as_ref()?.1.caret_selection())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        // The panel field is keyboard-driven; the IME candidate geometry it
        // would answer with the field's live bounds is not needed yet.
        None
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, f)) = self.field.as_mut() {
            f.replace_utf16(range_utf16, new_text);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Composition is not tracked separately: the composing text is shown
        // as ordinary text.
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let offset = self.field.as_ref()?.1.offset_from_utf16(range_utf16.start);
        let x = crate::field::PAD + (offset as f32 * crate::field::approx_char_width());
        Some(gpui::Bounds::from_corners(
            gpui::point(bounds.left() + px(x), bounds.top()),
            gpui::point(bounds.left() + px(x + 8.), bounds.bottom()),
        ))
    }
}

impl Focusable for DungeonView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
