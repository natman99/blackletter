//! The edit slice of `DungeonView` (root: `mod.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl DungeonView {
    /// Open the one-line editor over the cursor room's name.
    pub(super) fn on_rename_room(
        &mut self,
        _: &RenameRoom,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rid) = self.cursor_room() else {
            self.report("cursor is not on a room", cx);
            return;
        };
        let Some(r) = self.doc.dungeon.room(rid) else {
            return;
        };
        let initial = r.name.clone().unwrap_or_default();
        let mut field = Field::new(&initial);
        // Rename opens with the name selected: typing replaces it, which is
        // what a rename means; the old name is one arrow key away.
        field.select_all();
        self.field = Some((FieldTarget::RoomName(rid), field));
        self.report("renaming room — enter commits, esc cancels", cx);
        cx.notify();
    }

    /// Open the one-line editor over the cursor room's notes.
    pub(super) fn on_edit_notes(&mut self, _: &EditNotes, _: &mut Window, cx: &mut Context<Self>) {
        let Some(rid) = self.cursor_room() else {
            self.report("cursor is not on a room", cx);
            return;
        };
        let Some(r) = self.doc.dungeon.room(rid) else {
            return;
        };
        let initial = r.notes.clone();
        self.field = Some((FieldTarget::RoomNotes(rid), Field::new(&initial)));
        self.report("editing notes — enter commits, esc cancels", cx);
        cx.notify();
    }

    pub(super) fn on_field_submit(
        &mut self,
        _: &crate::field::FieldSubmit,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_field(cx);
    }

    pub(super) fn on_field_cancel(
        &mut self,
        _: &crate::field::FieldCancel,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field.take().is_some() {
            self.report("edit cancelled", cx);
            cx.notify();
        }
    }

    /// Write the field's text into its target (one undo snapshot), or drop it
    /// if the target vanished underneath (deleted room).
    pub(super) fn commit_field(&mut self, cx: &mut Context<Self>) {
        let Some((target, field)) = self.field.take() else {
            return;
        };
        let text = field.text().trim().to_string();
        let (label, ok) = match target {
            FieldTarget::RoomName(rid) => {
                let existed = self.doc.dungeon.room(rid).is_some();
                if existed {
                    let t = text.clone();
                    self.doc.edit(move |d| {
                        if let Some(r) = d.room_mut(rid) {
                            r.name = if t.is_empty() { None } else { Some(t) };
                        }
                    });
                }
                (format!("room renamed to {text}"), existed)
            }
            FieldTarget::RoomNotes(rid) => {
                let existed = self.doc.dungeon.room(rid).is_some();
                if existed {
                    let t = text.clone();
                    self.doc.edit(move |d| {
                        if let Some(r) = d.room_mut(rid) {
                            r.notes = t;
                        }
                    });
                }
                ("notes updated".to_string(), existed)
            }
        };
        if ok {
            self.report(label, cx);
        } else {
            self.report("that room is gone — edit dropped", cx);
        }
        cx.notify();
    }

    pub(super) fn cursor_room(&self) -> Option<RoomId> {
        self.doc.dungeon.room_at(self.active_floor, self.cursor)
    }

    /// What the room inspector shows, gathered before the element chain so
    /// the chain's `cx.listener` borrows don't collide with the panel's.
    /// States come out as (label, color) pairs for the panel's labeled
    /// badge rows (design-language.md §5) — no `trap:-` shorthand.
    pub(super) fn panel_data(&self) -> (Option<PanelRoom>, bool) {
        use blackletter_dungeon::model::{EnemyState, LootState, TrapState};
        let field_open = self.field.is_some();
        let Some(r) = self
            .cursor_room()
            .and_then(|rid| self.doc.dungeon.room(rid))
        else {
            return (None, field_open);
        };
        let name = r.name.clone().unwrap_or_else(|| format!("Room {}", r.id.0));
        let trap = match r.trap {
            TrapState::None => ("-", theme::muted()),
            TrapState::Active => ("ACTIVE", theme::warn()),
            TrapState::Disarmed => ("disarmed", theme::good()),
        };
        let enemies = match r.enemies {
            EnemyState::Unknown => ("-", theme::muted()),
            EnemyState::Active => ("ACTIVE", theme::danger()),
            EnemyState::Cleared => ("cleared", theme::good()),
        };
        let loot = match r.loot {
            LootState::Unknown | LootState::None => ("-", theme::muted()),
            LootState::Present => ("present", theme::accent()),
            LootState::Taken => ("taken", theme::muted()),
        };
        let mut status: Vec<(String, gpui::Hsla)> = Vec::new();
        if r.secret {
            status.push(("secret".into(), theme::muted()));
        }
        if r.searched {
            status.push(("searched".into(), theme::muted()));
        }
        if r.is_exit {
            status.push(("exit".into(), theme::accent()));
        }
        if let Some(p) = r.parent {
            status.push((format!("child of #{}", p.0), theme::muted()));
        }
        (
            Some(PanelRoom {
                name,
                trap,
                enemies,
                loot,
                status,
                notes: r.notes.clone(),
            }),
            field_open,
        )
    }

    /// The single mutation path: snapshot/undo via the doc, drop the stale
    /// path overlay, repaint.
    pub(super) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Dungeon)) {
        self.doc.edit(f);
        self.path_overlay = None;
        cx.notify();
    }

    /// Fallible mutation: reports the error to the status bar on failure.
    pub(super) fn try_edit<T>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Dungeon) -> Result<T, blackletter_dungeon::model::DungeonError>,
    ) -> Option<T> {
        match self.doc.try_edit(f) {
            Ok(t) => {
                self.path_overlay = None;
                cx.notify();
                Some(t)
            }
            Err(e) => {
                self.report(format!("{e}"), cx);
                None
            }
        }
    }

    pub(super) fn move_cursor(
        &mut self,
        dir: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_door {
            self.place_horizontal(dir, window, cx);
            return;
        }
        self.cursor += dir.offset();
        self.selected_door = None;
        self.path_overlay = None;
        self.keep_cursor_visible(window);
        cx.notify();
    }

    pub(super) fn place_horizontal(
        &mut self,
        dir: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_door = false;
        let Some(from) = self.cursor_room() else {
            self.report("doors start from a room, not an empty cell", cx);
            return;
        };
        if let Some(target) = self.try_edit(cx, |d| d.add_horizontal_door(from, dir)) {
            self.select_new_room(target, window, cx);
            self.report(format!("door {dir:?} placed → room {target}"), cx);
        }
    }

    pub(super) fn place_vertical(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_door = false;
        let Some(from) = self.cursor_room() else {
            self.report("stairs start from a room, not an empty cell", cx);
            return;
        };
        let target = self.try_edit(cx, |d| d.add_vertical_door(from, up, VerticalKind::Stairs));
        if let Some(target) = target {
            self.select_new_room(target, window, cx);
            self.report(
                format!("stairs {} → room {target}", if up { "up" } else { "down" }),
                cx,
            );
        }
    }

    pub(super) fn select_door(&mut self, dir: Direction, cx: &mut Context<Self>) {
        let Some(from) = self.cursor_room() else {
            self.selected_door = None;
            cx.notify();
            return;
        };
        // Doors are stored once per connection, from either side.
        let found = self.doc.dungeon.doors.iter().find(|d| {
            (d.from == from && matches!(d.connection, Connection::Horizontal(dd) if dd == dir))
                || (d.target == from
                    && matches!(d.connection, Connection::Horizontal(dd) if dd == dir.opposite()))
        });
        match found {
            Some(d) => {
                self.selected_door = Some(d.id);
                self.report(
                    format!("door {} selected — t/s/c/L edit, Del delete", d.id),
                    cx,
                );
            }
            None => {
                self.selected_door = None;
                self.report("no door that way", cx);
            }
        }
        cx.notify();
    }

    pub(super) fn edit_door(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Door) -> String,
    ) {
        let Some(id) = self.selected_door else {
            self.report("no door selected (shift+hjkl selects one)", cx);
            return;
        };
        let mut msg = String::new();
        let edited = self.doc.dungeon.doors.iter().any(|d| d.id == id);
        if !edited {
            self.selected_door = None;
            self.report("that door is gone", cx);
            return;
        }
        self.edit(cx, |d| {
            if let Some(door) = d.doors.iter_mut().find(|d| d.id == id) {
                msg = f(door);
            }
        });
        self.report(format!("door {id}: {msg}"), cx);
    }

    pub(super) fn edit_room(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Room) -> String,
    ) {
        let Some(rid) = self.cursor_room() else {
            self.report("no room under the cursor", cx);
            return;
        };
        let mut msg = String::new();
        self.edit(cx, |d| {
            if let Some(r) = d.room_mut(rid) {
                msg = f(r);
            }
        });
        self.report(format!("room {rid}: {msg}"), cx);
    }

    pub(super) fn step_floor(&mut self, delta: i32, wrap: bool, cx: &mut Context<Self>) {
        let n = self.doc.dungeon.floors.len() as i32;
        if n == 0 {
            return;
        }
        let idx = self
            .doc
            .dungeon
            .floors
            .iter()
            .position(|f| f.id == self.active_floor)
            .unwrap_or(0) as i32;
        let next = if wrap {
            (idx + delta).rem_euclid(n)
        } else {
            (idx + delta).clamp(0, n - 1)
        };
        self.active_floor = self.doc.dungeon.floors[next as usize].id;
        self.selected_door = None;
        self.fit_ref = None;
        cx.notify();
    }

    pub(super) fn jump_to(&mut self, rid: RoomId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.doc.dungeon.room(rid) {
            self.cursor = r.position;
            self.active_floor = r.floor;
            self.center_cursor(window);
            cx.notify();
        }
    }

    /// Pan so the cursor cell sits at the canvas center.
    pub(super) fn center_cursor(&mut self, window: &mut Window) {
        let Some(geo) = self.geo else { return };
        let b = window.bounds();
        let c = paint::cell_center(geo, self.cursor);
        self.pan += glam::Vec2::new(
            f32::from(b.origin.x + b.size.width / 2.0 - c.x),
            f32::from(b.origin.y + b.size.height / 2.0 - c.y),
        );
    }

    pub(super) fn show_path(&mut self, from: RoomId, to: RoomId, cx: &mut Context<Self>) {
        match path::find_path(&self.doc.dungeon, from, to) {
            Some(p) => {
                let safe = path::path_is_safe(&self.doc.dungeon, &p);
                self.report(
                    format!(
                        "route to room {to}: {} rooms, {}",
                        p.len(),
                        if safe { "safe" } else { "UNSAFE" }
                    ),
                    cx,
                );
                self.path_overlay = Some((p, safe));
                cx.notify();
            }
            None => self.report("no route", cx),
        }
    }

    /// The cursor lands on the freshly created room. The view does **not**
    /// re-fit (that used to change zoom on every add); it only pans when the
    /// new room would otherwise sit off-screen.
    pub(super) fn select_new_room(
        &mut self,
        rid: RoomId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = self.doc.dungeon.room(rid) {
            self.cursor = r.position;
            self.active_floor = r.floor;
            self.selected_door = None;
            self.path_overlay = None;
            self.keep_cell_visible(window, self.cursor);
        }
        cx.notify();
    }

    pub(super) fn keep_cursor_visible(&mut self, window: &mut Window) {
        self.keep_cell_visible(window, self.cursor);
    }

    pub(super) fn keep_cell_visible(&mut self, window: &mut Window, cell: glam::IVec2) {
        let Some(geo) = self.geo else { return };
        let bounds = window.bounds();
        let rect = paint::cell_rect(geo, cell);
        let mut pan = self.pan;
        if rect.origin.x < bounds.origin.x {
            pan.x += f32::from(bounds.origin.x - rect.origin.x) + 20.0;
        }
        if rect.origin.y < bounds.origin.y {
            pan.y += f32::from(bounds.origin.y - rect.origin.y) + 20.0;
        }
        let right = rect.origin.x + rect.size.width;
        if right > bounds.origin.x + bounds.size.width {
            pan.x -= f32::from(right - bounds.origin.x - bounds.size.width) + 20.0;
        }
        let bottom = rect.origin.y + rect.size.height;
        if bottom > bounds.origin.y + bounds.size.height {
            pan.y -= f32::from(bottom - bounds.origin.y - bounds.size.height) + 20.0;
        }
        self.pan = pan;
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        match self.dungeons_dir.clone() {
            Some(dir) => match self.doc.save_to_dir(&dir) {
                Ok(Some(p)) => self.report(
                    format!(
                        "saved {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    cx,
                ),
                Ok(None) => self.report("nothing to save", cx),
                Err(e) => self.report(format!("save failed: {e}"), cx),
            },
            None => self.report("open a campaign (ctrl-O) before saving dungeons", cx),
        }
    }

    /// Autosave hook: write if dirty and a campaign dir is known.
    pub fn save_if_dirty(&mut self) -> bool {
        if !self.doc.dirty {
            return false;
        }
        let Some(dir) = self.dungeons_dir.clone() else {
            return false;
        };
        self.doc.save_to_dir(&dir).is_ok()
    }

    pub(super) fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.zoom = (self.zoom * factor).clamp(0.2, 8.0);
        cx.notify();
    }
}
