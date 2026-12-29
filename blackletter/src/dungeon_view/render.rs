//! The dungeon view's `Render` impl, the help overlay text, and the
//! root-facing constructor.

use super::*;

impl Render for DungeonView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_bounds = window.bounds();
        // Geometry for hit-testing, from the window bounds (the canvas fills
        // the window, so the paint closure sees the same bounds).
        let bounds = paint::floor_bounds(&self.doc.dungeon, self.active_floor)
            .unwrap_or((self.cursor, self.cursor));
        let fit_bounds = match self.fit_ref {
            Some(r) => r,
            None => {
                self.fit_ref = Some(bounds);
                bounds
            }
        };
        let geo = paint::fit(win_bounds, fit_bounds.0, fit_bounds.1, self.zoom, self.pan);
        self.geo = Some(geo);

        let frame = paint::Frame {
            d: self.doc.dungeon.clone(),
            floor: self.active_floor,
            cursor: self.cursor,
            cursor_room: self.cursor_room(),
            selected_door: self.selected_door,
            pending_door: self.pending_door,
            path: self.path_overlay.as_ref().map(|(p, _)| p.clone()),
            path_safe: self.path_overlay.as_ref().is_some_and(|(_, s)| *s),
        };
        let (zoom, pan) = (self.zoom, self.pan);

        let click = cx.listener(
            |view: &mut DungeonView, ev: &gpui::ClickEvent, window, cx| {
                view.focus_handle.focus(window, cx);
                if view.field.is_some() {
                    return; // the field owns the keyboard; clicks wait
                }
                let Some(geo) = view.geo else { return };
                let cell = paint::cell_at(geo, ev.position());
                view.cursor = cell;
                view.selected_door = None;
                if let Some(rid) = view.cursor_room() {
                    view.doc.edit(|d| d.set_party_position(Some(rid)));
                    view.path_overlay = None;
                }
                view.keep_cursor_visible(window);
                cx.notify();
            },
        );
        let down_mid = cx.listener(|view: &mut DungeonView, ev: &gpui::MouseDownEvent, _, _| {
            view.dragging = Some(ev.position);
        });
        let down_right = cx.listener(|view: &mut DungeonView, ev: &gpui::MouseDownEvent, _, _| {
            view.dragging = Some(ev.position);
        });
        let up_mid = cx.listener(|view: &mut DungeonView, _: &gpui::MouseUpEvent, _, _| {
            view.dragging = None;
        });
        let up_right = cx.listener(|view: &mut DungeonView, _: &gpui::MouseUpEvent, _, _| {
            view.dragging = None;
        });
        let moved = cx.listener(|view: &mut DungeonView, ev: &gpui::MouseMoveEvent, _, cx| {
            if let Some(start) = view.dragging {
                view.pan += Vec2::new(
                    f32::from(ev.position.x) - f32::from(start.x),
                    f32::from(ev.position.y) - f32::from(start.y),
                );
                view.dragging = Some(ev.position);
                cx.notify();
            }
        });
        let wheel = cx.listener(
            |view: &mut DungeonView, ev: &gpui::ScrollWheelEvent, _, cx| {
                let y = match ev.delta {
                    gpui::ScrollDelta::Lines(d) => d.y,
                    gpui::ScrollDelta::Pixels(d) => f32::from(d.y) / 20.0,
                };
                if y != 0.0 {
                    view.zoom_by(1.0 + y * 0.15, cx);
                }
            },
        );

        let floors: Vec<(SharedString, bool)> = self
            .doc
            .dungeon
            .floors
            .iter()
            .map(|f| {
                (
                    format!("{} {}", f.id.0 + 1, f.name).into(),
                    f.id == self.active_floor,
                )
            })
            .collect();
        let title = format!(
            "{}{} — zoom {:.0}% — floor {}",
            self.doc.dungeon.name,
            if self.doc.dirty { " *" } else { "" },
            self.zoom * 100.0,
            self.active_floor.0 + 1,
        );
        let show_help = self.show_help;

        let field_active = self.field.is_some();
        let panel_data = self.panel_data();
        div()
            .key_context(if field_active { FIELD_CTX } else { DUNGEON_CTX })
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .bg(theme::bg())
            .overflow_hidden()
            .id("dungeon-canvas")
            .on_click(click)
            .on_mouse_down(MouseButton::Middle, down_mid)
            .on_mouse_down(MouseButton::Right, down_right)
            .on_mouse_up(MouseButton::Middle, up_mid)
            .on_mouse_up(MouseButton::Right, up_right)
            .on_mouse_move(moved)
            .on_scroll_wheel(wheel)
            .on_action(cx.listener(|v, _: &MoveWest, w, c| v.on_move(Direction::W, w, c)))
            .on_action(cx.listener(|v, _: &MoveSouth, w, c| v.on_move(Direction::S, w, c)))
            .on_action(cx.listener(|v, _: &MoveNorth, w, c| v.on_move(Direction::N, w, c)))
            .on_action(cx.listener(|v, _: &MoveEast, w, c| v.on_move(Direction::E, w, c)))
            .on_action(cx.listener(|v, _: &MoveNw, w, c| v.on_move(Direction::NW, w, c)))
            .on_action(cx.listener(|v, _: &MoveNe, w, c| v.on_move(Direction::NE, w, c)))
            .on_action(cx.listener(|v, _: &MoveSw, w, c| v.on_move(Direction::SW, w, c)))
            .on_action(cx.listener(|v, _: &MoveSe, w, c| v.on_move(Direction::SE, w, c)))
            .on_action(
                cx.listener(|v, _: &SelectDoorWest, w, c| v.on_select_door(Direction::W, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorSouth, w, c| v.on_select_door(Direction::S, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorNorth, w, c| v.on_select_door(Direction::N, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorEast, w, c| v.on_select_door(Direction::E, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorNw, w, c| v.on_select_door(Direction::NW, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorNe, w, c| v.on_select_door(Direction::NE, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorSw, w, c| v.on_select_door(Direction::SW, w, c)),
            )
            .on_action(
                cx.listener(|v, _: &SelectDoorSe, w, c| v.on_select_door(Direction::SE, w, c)),
            )
            .on_action(cx.listener(|v, a: &ArmDoor, w, c| v.on_arm_door(a, w, c)))
            .on_action(cx.listener(|v, a: &FloorUp, w, c| v.on_floor_up(a, w, c)))
            .on_action(cx.listener(|v, a: &FloorDown, w, c| v.on_floor_down(a, w, c)))
            .on_action(cx.listener(|v, a: &CycleFloorUp, w, c| v.on_cycle_floor_up(a, w, c)))
            .on_action(cx.listener(|v, a: &CycleFloorDown, w, c| v.on_cycle_floor_down(a, w, c)))
            .on_action(cx.listener(|v, a: &PartyHere, w, c| v.on_party_here(a, w, c)))
            .on_action(cx.listener(|v, a: &JumpParty, w, c| v.on_jump_party(a, w, c)))
            .on_action(cx.listener(|v, a: &JumpEntrance, w, c| v.on_jump_entrance(a, w, c)))
            .on_action(cx.listener(|v, a: &PathBetween, w, c| v.on_path_between(a, w, c)))
            .on_action(cx.listener(|v, a: &PathEntrance, w, c| v.on_path_entrance(a, w, c)))
            .on_action(cx.listener(|v, a: &DeleteThing, w, c| v.on_delete(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleTrap, w, c| v.on_toggle_trap(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleSecret, w, c| v.on_toggle_secret(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleC, w, c| v.on_toggle_c(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleExit, w, c| v.on_toggle_exit(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleEnemies, w, c| v.on_toggle_enemies(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleLoot, w, c| v.on_toggle_loot(a, w, c)))
            .on_action(cx.listener(|v, a: &CycleLock, w, c| v.on_cycle_lock(a, w, c)))
            .on_action(cx.listener(|v, a: &ZoomIn, w, c| v.on_zoom_in(a, w, c)))
            .on_action(cx.listener(|v, a: &ZoomOut, w, c| v.on_zoom_out(a, w, c)))
            .on_action(cx.listener(|v, a: &ZoomReset, w, c| v.on_zoom_reset(a, w, c)))
            .on_action(cx.listener(|v, a: &Undo, w, c| v.on_undo(a, w, c)))
            .on_action(cx.listener(|v, a: &Redo, w, c| v.on_redo(a, w, c)))
            .on_action(cx.listener(|v, a: &SaveDungeon, w, c| v.on_save(a, w, c)))
            .on_action(cx.listener(|v, a: &Cancel, w, c| v.on_cancel(a, w, c)))
            .on_action(cx.listener(|v, a: &ToggleHelp, w, c| v.on_toggle_help(a, w, c)))
            .child(
                gpui::canvas(
                    move |_, _, _| frame,
                    move |bounds, frame, window, cx| {
                        let geo = paint::fit(bounds, fit_bounds.0, fit_bounds.1, zoom, pan);
                        paint::paint(&frame, geo, bounds, window, cx);
                    },
                )
                .size_full(),
            )
            .children(floors.iter().enumerate().map(|(i, (name, active))| {
                div()
                    .absolute()
                    .top_2()
                    .left(px(8.0 + i as f32 * 110.0))
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .bg(if *active {
                        theme::accent()
                    } else {
                        theme::room_fill()
                    })
                    .text_color(if *active { theme::bg() } else { theme::muted() })
                    .text_xs()
                    .child(name.clone())
            }))
            .child(
                div()
                    .absolute()
                    .top_2()
                    .right_2()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(title),
            )
            .child(room_panel(panel_data, cx.entity()))
            .on_action(cx.listener(|v, a: &RenameRoom, w, c| v.on_rename_room(a, w, c)))
            .on_action(cx.listener(|v, a: &EditNotes, w, c| v.on_edit_notes(a, w, c)))
            .on_action(
                cx.listener(|v, a: &crate::field::FieldSubmit, w, c| v.on_field_submit(a, w, c)),
            )
            .on_action(
                cx.listener(|v, a: &crate::field::FieldCancel, w, c| v.on_field_cancel(a, w, c)),
            )
            .when(field_active, |this| {
                let this = crate::field_key_actions!(this, cx, after_field_change);
                this.on_action(cx.listener(|v, _: &crate::field::FieldBackspace, _, cx| {
                    v.field_mut().backspace();
                    cx.notify();
                }))
                .on_action(cx.listener(|v, _: &crate::field::FieldDelete, _, cx| {
                    v.field_mut().delete_forward();
                    cx.notify();
                }))
                .on_action(
                    cx.listener(|v, _: &crate::field::FieldDeleteWordBack, _, cx| {
                        v.field_mut().delete_word_back();
                        cx.notify();
                    }),
                )
                .on_action(cx.listener(|v, _: &crate::field::FieldLeft, _, cx| {
                    v.field_mut().step_caret(-1);
                    cx.notify();
                }))
                .on_action(cx.listener(
                    |v, _: &crate::field::FieldRight, _, cx| {
                        v.field_mut().step_caret(1);
                        cx.notify();
                    },
                ))
            })
            .when(show_help, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_8()
                        .right_2()
                        .w(px(360.0))
                        .p_3()
                        .rounded(px(6.0))
                        .bg(theme::room_fill())
                        .border_1()
                        .border_color(theme::room_border())
                        .text_xs()
                        .text_color(theme::text())
                        .child(HELP),
                )
            })
    }
}

const HELP: &str = r#"hjkl yubn     move cursor (8-way)
d + dir       place door (auto-creates room)
d + ,/.       stairs up / down
shift+hjkl    select door that way
  t s c ^L    door: trap / secret / open / lock DC
  Del         delete selected door (or cursor room)
space         party here        shift-T jump to party
g             jump entrance     , . [ ] switch floors
p             route party→cursor
shift-P       route cursor→entrance
t s c x e o   room: trap secret searched exit enemies loot
^= ^-         zoom in / out    = 0 reset + center on party
enter         rename room       shift-O edit notes
ctrl-z / ctrl-shift-z  undo / redo    ctrl-s save
?             this help               esc cancel/clear"#;

/// Constructor used by the root view: builds the entity and wires actions.
pub fn build(
    doc: DungeonDoc,
    dungeons_dir: Option<PathBuf>,
    root: WeakEntity<RootView>,
    cx: &mut Context<RootView>,
) -> gpui::Entity<DungeonView> {
    cx.new(|cx| DungeonView::new(doc, dungeons_dir, root, cx))
}
