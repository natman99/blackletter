//! The actions slice of `DungeonView` (root: `mod.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl DungeonView {
    // ---- action handlers ---------------------------------------------------

    pub(super) fn on_move(&mut self, dir: Direction, window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(dir, window, cx);
    }

    pub(super) fn on_select_door(
        &mut self,
        dir: Direction,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_door(dir, cx);
    }

    pub(super) fn on_arm_door(&mut self, _: &ArmDoor, _: &mut Window, cx: &mut Context<Self>) {
        self.pending_door = false;
        if self.cursor_room().is_some() {
            self.pending_door = true;
            self.report(
                "door armed — hjkl/yubn place it, ,/. stairs, esc cancels",
                cx,
            );
        } else {
            self.report("arm doors from a room, not an empty cell", cx);
        }
    }

    pub(super) fn on_floor_up(&mut self, _: &FloorUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_door {
            self.place_vertical(true, window, cx);
        } else {
            self.step_floor(-1, false, cx);
        }
    }

    pub(super) fn on_floor_down(
        &mut self,
        _: &FloorDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_door {
            self.place_vertical(false, window, cx);
        } else {
            self.step_floor(1, false, cx);
        }
    }

    pub(super) fn on_cycle_floor_up(
        &mut self,
        _: &CycleFloorUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_floor(-1, true, cx);
    }

    pub(super) fn on_cycle_floor_down(
        &mut self,
        _: &CycleFloorDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_floor(1, true, cx);
    }

    pub(super) fn on_party_here(&mut self, _: &PartyHere, _: &mut Window, cx: &mut Context<Self>) {
        match self.cursor_room() {
            Some(rid) => {
                self.edit(cx, |d| d.set_party_position(Some(rid)));
                self.report(format!("party → room {rid}"), cx);
            }
            None => self.report("no room under the cursor", cx),
        }
    }

    pub(super) fn on_jump_party(
        &mut self,
        _: &JumpParty,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.doc.dungeon.party_position {
            Some(rid) => self.jump_to(rid, window, cx),
            None => self.report("party is off the map", cx),
        }
    }

    pub(super) fn on_jump_entrance(
        &mut self,
        _: &JumpEntrance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let e = self.doc.dungeon.entrance;
        self.jump_to(e, window, cx);
    }

    pub(super) fn on_path_between(
        &mut self,
        _: &PathBetween,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self
            .doc
            .dungeon
            .party_position
            .unwrap_or(self.doc.dungeon.entrance);
        match self.cursor_room() {
            Some(to) => self.show_path(from, to, cx),
            None => self.report("route to a room — move the cursor onto one", cx),
        }
    }

    pub(super) fn on_path_entrance(
        &mut self,
        _: &PathEntrance,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let e = self.doc.dungeon.entrance;
        match self.cursor_room() {
            Some(from) => self.show_path(from, e, cx),
            None => self.report("route from a room — move the cursor onto one", cx),
        }
    }

    pub(super) fn on_delete(&mut self, _: &DeleteThing, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_door {
            if self.try_edit(cx, |d| d.try_delete_door(id)).is_some() {
                self.selected_door = None;
                self.report(format!("door {id} deleted"), cx);
            }
        } else if let Some(rid) = self.cursor_room()
            && self.try_edit(cx, |d| d.try_delete_room(rid)).is_some()
        {
            self.report(format!("room {rid} deleted"), cx);
        }
    }

    pub(super) fn on_toggle_trap(
        &mut self,
        _: &ToggleTrap,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_door.is_some() {
            self.edit_door(cx, |d| {
                d.trapped = !d.trapped;
                format!("trapped {}", if d.trapped { "yes" } else { "no" })
            });
        } else {
            self.edit_room(cx, |r| {
                r.trap = r.trap.cycle();
                format!("trap {:?}", r.trap)
            });
        }
    }

    pub(super) fn on_toggle_secret(
        &mut self,
        _: &ToggleSecret,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_door.is_some() {
            self.edit_door(cx, |d| {
                d.secret = !d.secret;
                format!("secret {}", if d.secret { "yes" } else { "no" })
            });
        } else {
            self.edit_room(cx, |r| {
                r.secret = !r.secret;
                format!("secret {}", if r.secret { "yes" } else { "no" })
            });
        }
    }

    pub(super) fn on_toggle_c(&mut self, _: &ToggleC, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_door.is_some() {
            self.edit_door(cx, |d| {
                d.open = !d.open;
                format!("open {}", if d.open { "yes" } else { "no" })
            });
        } else {
            self.edit_room(cx, |r| {
                r.searched = !r.searched;
                format!("searched {}", if r.searched { "yes" } else { "no" })
            });
        }
    }

    pub(super) fn on_toggle_exit(
        &mut self,
        _: &ToggleExit,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_room(cx, |r| {
            r.is_exit = !r.is_exit;
            format!("exit {}", if r.is_exit { "yes" } else { "no" })
        });
    }

    pub(super) fn on_toggle_enemies(
        &mut self,
        _: &ToggleEnemies,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_room(cx, |r| {
            r.enemies = r.enemies.cycle();
            format!("enemies {:?}", r.enemies)
        });
    }

    pub(super) fn on_toggle_loot(
        &mut self,
        _: &ToggleLoot,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_room(cx, |r| {
            r.loot = r.loot.cycle();
            format!("loot {:?}", r.loot)
        });
    }

    pub(super) fn on_cycle_lock(&mut self, _: &CycleLock, _: &mut Window, cx: &mut Context<Self>) {
        self.edit_door(cx, |d| {
            d.lock = match d.lock {
                None => Some(Lock::SRD),
                Some(l) if l.dc == Lock::SRD.dc => Some(Lock::HARD),
                Some(_) => None,
            };
            match d.lock {
                Some(Lock { dc }) => format!("locked DC {dc}"),
                None => "unlocked".into(),
            }
        });
    }

    pub(super) fn on_zoom_in(&mut self, _: &ZoomIn, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(1.25, cx);
    }

    pub(super) fn on_zoom_out(&mut self, _: &ZoomOut, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(1.0 / 1.25, cx);
    }

    pub(super) fn on_zoom_reset(
        &mut self,
        _: &ZoomReset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.fit_ref = None;
        // Recompute the fit now so the party centering uses the fresh
        // geometry; the cursor (selection) does not move.
        if let Some((min, max)) = paint::floor_bounds(&self.doc.dungeon, self.active_floor) {
            let geo = paint::fit(window.bounds(), min, max, 1.0, Vec2::ZERO);
            self.fit_ref = Some((min, max));
            if let Some(rid) = self.doc.dungeon.party_position
                && let Some(r) = self.doc.dungeon.room(rid)
            {
                let c = paint::cell_center(geo, r.position);
                let b = window.bounds();
                self.pan += glam::Vec2::new(
                    f32::from(b.origin.x + b.size.width / 2.0 - c.x),
                    f32::from(b.origin.y + b.size.height / 2.0 - c.y),
                );
            }
        }
        cx.notify();
    }

    pub(super) fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.undo() {
            self.path_overlay = None;
            self.selected_door = None;
            self.report("undone", cx);
            cx.notify();
        } else {
            self.report("nothing to undo", cx);
        }
    }

    pub(super) fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.redo() {
            self.path_overlay = None;
            self.selected_door = None;
            self.report("redone", cx);
            cx.notify();
        } else {
            self.report("nothing to redo", cx);
        }
    }

    pub(super) fn on_save(&mut self, _: &SaveDungeon, _: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
    }

    pub(super) fn on_cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        self.pending_door = false;
        self.path_overlay = None;
        self.selected_door = None;
        cx.notify();
    }

    pub(super) fn on_toggle_help(
        &mut self,
        _: &ToggleHelp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_help = !self.show_help;
        cx.notify();
    }
}
