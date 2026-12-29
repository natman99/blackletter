//! Sheet view tests: the library slice.

use super::*;

#[gpui::test]
fn spell_picker_adds_a_spell_via_the_conversion(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "/");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).picker.is_some()),
        "/ opens the spell picker"
    );
    cx.simulate_input(window.into(), "water walk");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let spells = cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .spells
            .spells
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    });
    assert!(
        spells.iter().any(|s| s == "Water Walk"),
        "Water Walk must be in the spellbook: {spells:?}"
    );
    assert!(
        cx.read(|cx| view.read(cx).picker.is_none()),
        "picker dismisses after picking"
    );
}

#[gpui::test]
fn the_custom_form_adds_a_spell_to_the_library(cx: &mut TestAppContext) {
    // Task 4.3 slice C: `n` opens the add-menu, ctrl-s lands the entry
    // in the library entity (and, with a path configured, on disk).
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "n");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).form.is_some()),
        "n opens the custom-entry form in the Spells section"
    );
    // enter edits the name row; type; enter commits; ctrl-s saves.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "Moonfire Bolt");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter ctrl-s");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).form.is_none()),
        "form dismisses after saving"
    );
    let spells = cx.read(|cx| {
        root.read(cx)
            .library()
            .read(cx)
            .spells
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    });
    assert_eq!(spells, vec!["Moonfire Bolt"], "library holds the new spell");
    // And it shows up in the picker straight away.
    cx.simulate_keystrokes(window.into(), "/");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "moonfire");
    cx.run_until_parked();
    let rows = cx.read(|cx| {
        view.read(cx)
            .picker
            .as_ref()
            .map(|p| p.read(cx).row_indexes())
            .unwrap_or_default()
    });
    assert_eq!(rows, vec!["custom:Moonfire Bolt"]);
}

#[gpui::test]
fn the_library_file_caches_added_content(cx: &mut TestAppContext) {
    // The user's rule: anything added is cached and shows up in future
    // sessions. Drive the form with a real library path in a temp dir.
    let dir = std::env::temp_dir().join(format!("bl_form_lib_{}", std::process::id()));
    let path = dir.join("nested/library.json");
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        crate::autosave::Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            Some(path.clone()),
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    let root = window.root(cx).unwrap();
    let _ = window.update(cx, |view, window, cx| view.ensure_sheet(window, cx));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "Ember Lance");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter ctrl-s");
    cx.run_until_parked();
    let back = Library::load(&path).expect("library file was written");
    assert!(
        back.spells.contains_key("Ember Lance"),
        "the add is cached on disk"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = view;
}

#[gpui::test]
fn a_library_spell_flows_through_the_picker(cx: &mut TestAppContext) {
    // Task 4.3: custom content rides the same picker as SRD content.
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    root.update(cx, |root, cx| {
        root.library().update(cx, |lib, _| {
            lib.spells.insert(
                "Moonfire Bolt".into(),
                blackletter_types::sheet::spells::Spell {
                    name: "Moonfire Bolt".into(),
                    level: 4,
                    ..Default::default()
                },
            );
        });
    });
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "/");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "moonfire");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let spells = cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .spells
            .spells
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    });
    assert!(
        spells.iter().any(|s| s == "Moonfire Bolt"),
        "library spell must land in the spellbook: {spells:?}"
    );
}

#[gpui::test]
fn race_picker_sets_typed_race_fields_from_the_srd(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "/"); // Basic -> race
    cx.run_until_parked();
    cx.simulate_input(window.into(), "dwarf");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let race = cx.read(|cx| view.read(cx).doc().character.race.clone());
    let race = race.expect("race set from the picker");
    assert_eq!(race.name, "Dwarf");
    assert_eq!(race.speed, Some(25));
    assert!(
        race.ability_bonuses
            .iter()
            .any(|b| b.score == Score::Con && b.bonus == 2),
        "Dwarf carries its typed CON bonus"
    );
}

#[gpui::test]
fn picker_escape_cancels_without_touching_the_sheet(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "/");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "dwarf");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).picker.is_none()));
    // The fresh sheet's default Elf race is untouched (no Dwarf import).
    assert_eq!(
        cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .race
                .as_ref()
                .map(|r| r.name.clone())
        }),
        Some("Elf".to_string())
    );
    // Focus returns to the sheet: a sheet chord still works.
    cx.simulate_keystrokes(window.into(), "]");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Abilities);
}
