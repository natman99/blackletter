//! Dungeon view tests.

use super::*;
use crate::root::RootView;
use crate::session::Session;
use gpui::{Entity, TestAppContext, WindowHandle};

fn open_dungeon(cx: &mut TestAppContext) -> (WindowHandle<RootView>, Entity<RootView>) {
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(keybindings());
        cx.bind_keys(crate::field::field_keys(FIELD_CTX));
        crate::autosave::Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session::default(),
            None,
            None,
            blackletter_types::library::Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-2");
    cx.run_until_parked();
    (window, window.root(cx).unwrap())
}

fn dungeon(cx: &TestAppContext, root: &Entity<RootView>) -> blackletter_dungeon::model::Dungeon {
    cx.read(|cx| {
        root.read(cx)
            .dungeon_view()
            .expect("dungeon view")
            .read(cx)
            .doc()
            .dungeon
            .clone()
    })
}

#[gpui::test]
#[ignore]
fn bench_dungeon_frames(cx: &mut TestAppContext) {
    use std::time::Instant;
    let (window, root) = open_dungeon(cx);
    // A 16-room corridor with doors: enough geometry to matter.
    cx.simulate_keystrokes(
        window.into(),
        "d l d l d l d l d l d l d l d l d k d k d k d k",
    );
    cx.run_until_parked();
    let t = Instant::now();
    for _ in 0..50 {
        let _ = window.update(cx, |v, window, cx| {
            let _ = v.render(window, cx);
        });
    }
    eprintln!("dungeon root render x50 (element build): {:?}", t.elapsed());
    let t = Instant::now();
    for _ in 0..10 {
        root.update(cx, |_v, cx| cx.notify());
        cx.run_until_parked();
    }
    eprintln!("dungeon full frame idle x10: {:?}", t.elapsed());
    let t = Instant::now();
    for _ in 0..10 {
        cx.simulate_keystrokes(window.into(), "l");
        cx.run_until_parked();
    }
    eprintln!("dungeon full frame keystroke x10: {:?}", t.elapsed());
}

#[gpui::test]
fn keys_build_and_edit_a_dungeon(cx: &mut TestAppContext) {
    let (window, root) = open_dungeon(cx);

    // d + l: arm a door, place it east (auto-creates the room).
    cx.simulate_keystrokes(window.into(), "d l");
    cx.run_until_parked();
    let d = dungeon(cx, &root);
    assert_eq!(d.rooms.len(), 2);
    assert_eq!(d.doors.len(), 1);

    // The new room is selected by the placement itself.
    let cur = cx.read(|cx| root.read(cx).dungeon_view().unwrap().read(cx).cursor);
    assert_eq!(
        cur,
        glam::IVec2::new(1, 0),
        "placement selects the new room"
    );

    // Toggle enemies on it, then undo the toggle.
    cx.simulate_keystrokes(window.into(), "e");
    cx.run_until_parked();
    let d = dungeon(cx, &root);
    assert_eq!(
        d.room_at(d.floors[0].id, glam::IVec2::new(1, 0))
            .and_then(|id| d.room(id))
            .map(|r| r.enemies),
        Some(blackletter_dungeon::model::EnemyState::Active)
    );
    cx.simulate_keystrokes(window.into(), "ctrl-z");
    cx.run_until_parked();
    let d = dungeon(cx, &root);
    assert_eq!(d.rooms.len(), 2);

    // Select the door east and cycle its lock to the SRD DC.
    cx.simulate_keystrokes(window.into(), "h shift-l ctrl-l");
    cx.run_until_parked();
    let d = dungeon(cx, &root);
    assert_eq!(d.doors[0].lock, Some(Lock::SRD));

    // Delete the room under the cursor.
    cx.simulate_keystrokes(window.into(), "l delete");
    cx.run_until_parked();
    let d = dungeon(cx, &root);
    assert_eq!(d.rooms.len(), 1);
}

#[gpui::test]
fn stairs_and_floor_switching(cx: &mut TestAppContext) {
    let (window, root) = open_dungeon(cx);
    // d + . : stairs down from the entrance.
    cx.simulate_keystrokes(window.into(), "d .");
    cx.run_until_parked();
    let d = dungeon(cx, &root);
    assert_eq!(d.floors.len(), 2);
    assert_eq!(d.rooms.len(), 2);

    // . steps to floor 2; the new room is there at the same cell.
    cx.simulate_keystrokes(window.into(), ".");
    cx.run_until_parked();
    let view = cx.read(|cx| root.read(cx).dungeon_view().unwrap().clone());
    let floor_rooms = cx.read(|cx| {
        let v = view.read(cx);
        v.doc()
            .dungeon
            .rooms
            .iter()
            .filter(|r| r.floor == v.active_floor_id())
            .count()
    });
    assert_eq!(floor_rooms, 1);
}

/// Enter opens the rename field, typed text lands in it through the input
/// handler, and enter commits it to the room.
#[test]
fn enter_rename_type_enter_commits() {
    let mut cx = TestAppContext::single();
    let (window, root) = open_dungeon(&mut cx);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let opened = cx.read(|cx| {
        root.read(cx)
            .dungeon_view()
            .unwrap()
            .read(cx)
            .field
            .is_some()
    });
    assert!(opened, "enter opened the field");
    cx.simulate_input(window.into(), "Goblin Lair");
    cx.run_until_parked();
    let typed = cx.read(|cx| {
        root.read(cx)
            .dungeon_view()
            .unwrap()
            .read(cx)
            .field
            .as_ref()
            .map(|(_, f)| f.text().to_string())
    });
    assert_eq!(
        typed.as_deref(),
        Some("Goblin Lair"),
        "input reached the field"
    );
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let d = dungeon(&cx, &root);
    let rid = d.entrance;
    assert_eq!(d.room(rid).unwrap().name.as_deref(), Some("Goblin Lair"));
}

/// Escape drops the field without touching the room.
#[test]
fn escape_cancels_the_field() {
    let mut cx = TestAppContext::single();
    let (window, root) = open_dungeon(&mut cx);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "nope");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    let d = dungeon(&cx, &root);
    assert_ne!(d.room(d.entrance).unwrap().name.as_deref(), Some("nope"));
}
