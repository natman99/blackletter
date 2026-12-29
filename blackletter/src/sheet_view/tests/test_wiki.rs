//! Sheet view tests: the wiki slice.

use super::*;

#[gpui::test]
fn wiki_preview_shows_the_item_delta_without_touching_the_sheet(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ] w");
    cx.run_until_parked();
    let wiki = cx
        .read(|cx| root.read(cx).wiki().cloned())
        .expect("wiki built");
    let (delta, known) = wiki.update(cx, |v, cx| {
        assert!(v.open_by_name(Some(WikiKind::Item), "breastplate", cx));
        let d = v.selected_detail(cx).expect("detail");
        (d.delta.clone(), d.on_sheet)
    });
    assert_eq!(known, Some(false));
    assert!(
        delta.iter().any(|l| l.contains("armor base")),
        "expected an armor-base delta, got {delta:?}"
    );
    // The live sheet is untouched: preview never mutates.
    let view = sheet(cx, &root);
    cx.read(|cx| {
        assert!(view.read(cx).doc().character.inventory.0.is_empty());
    });
}

#[gpui::test]
fn wiki_f2_adds_the_entry_to_the_sheet(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    // Reach the wiki through the sheet-side jump (Conditions row).
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ] w");
    cx.run_until_parked();
    let wiki = cx
        .read(|cx| root.read(cx).wiki().cloned())
        .expect("wiki built");
    wiki.update(cx, |v, cx| {
        assert!(v.open_by_name(Some(WikiKind::Spell), "fireball", cx));
        v.add_selected(cx);
    });
    cx.run_until_parked();
    let view = sheet(cx, &root);
    cx.read(|cx| {
        assert!(
            view.read(cx)
                .doc()
                .character
                .spells
                .spells
                .iter()
                .any(|(_, s)| s.name == "Fireball"),
            "fireball imported onto the character"
        );
    });
}

#[gpui::test]
fn w_jumps_the_wiki_to_the_row_entry(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    // Basic class rows jump to the class's wiki entry (user ask:
    // w on the class list opens it in the wiki).
    cx.simulate_keystrokes(window.into(), "w");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Wiki);
    let wiki = cx
        .read(|cx| root.read(cx).wiki().cloned())
        .expect("wiki built");
    cx.read(|cx| {
        assert_eq!(
            wiki.read(cx).selected_entry(),
            Some((blackletter_types::wiki::WikiKind::Class, "fighter".into())),
            "the sheet's class row opened its class entry"
        );
    });
    // Back to the sheet for the Conditions leg.
    cx.simulate_keystrokes(window.into(), "ctrl-1");
    cx.run_until_parked();
    // Walk to Conditions; the first row is the SRD Blinded condition.
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "w");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Wiki);
}

#[gpui::test]
fn w_finds_magic_items_and_stays_on_misses(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    view.update(cx, |v, _cx| {
        v.doc.edit(|c| {
            c.inventory
                .0
                .insert("Bag of Holding".into(), Default::default());
            c.inventory
                .0
                .insert("Flimflam Widget".into(), Default::default());
        });
        v.section = Section::Inventory;
        v.sel = 1; // BTree order: Flimflam Widget — no wiki entry.
    });
    // A miss must NOT switch tabs: the report lives on the sheet bar.
    cx.simulate_keystrokes(window.into(), "w");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Sheet);
    // A magic item resolves: the sheet's Item guess used to miss it.
    view.update(cx, |v, _cx| v.sel = 0); // Bag of Holding
    cx.simulate_keystrokes(window.into(), "w");
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(root.read(cx).mode(), Mode::Wiki);
        let wiki = root.read(cx).wiki().expect("wiki built").read(cx);
        assert_eq!(
            wiki.selected_entry(),
            Some((WikiKind::MagicItem, "bag-of-holding".into()))
        );
    });
}
