//! Sheet view tests: the purse slice.

use super::*;

#[gpui::test]
fn purse_plus_minus_nudge_the_selected_coin(cx: &mut TestAppContext) {
    // Regression (user bug 2026-12-13): +/- did nothing on the
    // Purse tab — on_level_up's section whitelist predated the
    // section and fell through to "+ does nothing on this tab".
    use blackletter_types::sheet::purse::Purse;
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| v.doc.edit(|c| c.purse = Purse::from_gold(10)));
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
    cx.run_until_parked();
    // Down to the gp row (pp, gp), then nudge.
    cx.simulate_keystrokes(window.into(), "j + + -");
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &view.read(cx).doc().character.purse;
        assert_eq!(p.gp, 11, "+ + - on the gp row: 10 -> 11");
        assert_eq!(p.pp, 0, "the cursor is on gp, not pp");
    });
}

#[gpui::test]
fn purse_spend_breaks_a_coin_with_smart_change(cx: &mut TestAppContext) {
    use blackletter_types::sheet::purse::Purse;
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| v.doc.edit(|c| c.purse = Purse::from_gold(1)));
    // Walk to the Purse tab (Basic..Purse = 6 gates).
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section), Section::Purse);
    // Spend 1 sp (10 cp): the gp breaks, change comes back in
    // silver (the user's smart-change ruling).
    cx.simulate_keystrokes(window.into(), "x 1s enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &view.read(cx).doc().character.purse;
        assert_eq!(p.gp, 0);
        assert_eq!(p.sp, 9, "smart change: 9 sp, not 90 cp");
        assert_eq!(p.ledger.last().unwrap().note, "Spent");
    });
    // Spend more than the purse holds: refused, nothing moves.
    cx.simulate_keystrokes(window.into(), "x 5g enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &view.read(cx).doc().character.purse;
        assert_eq!(p.sp, 9, "a refused payment pays nothing");
    });
}

#[gpui::test]
fn purse_break_consolidate_and_gem_sale(cx: &mut TestAppContext) {
    use blackletter_types::sheet::purse::{Coin, Purse};
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            c.purse = Purse {
                gp: 2,
                sp: 145,
                ..Default::default()
            };
            c.purse.add_treasure("Bloodstone", 2, 50 * 100);
        });
    });
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
    cx.run_until_parked();
    // Row 3 = sp: space breaks one silver into ten copper.
    cx.simulate_keystrokes(window.into(), "j j j space");
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &view.read(cx).doc().character.purse;
        assert_eq!(p.sp, 144);
        assert_eq!(p.cp, 10, "one sp broke into ten cp");
    });
    // c consolidates every full stack.
    cx.simulate_keystrokes(window.into(), "c");
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &view.read(cx).doc().character.purse;
        // Full cascade: 10 cp -> 1 sp; 145 sp -> 14 gp + 5 sp;
        // 16 gp -> 1 pp + 6 gp. Breaking never changed the value.
        assert_eq!(p.pp, 1);
        assert_eq!(p.gp, 6);
        assert_eq!(p.sp, 5);
        assert_eq!(p.cp, 0);
        assert_eq!(p.total_cp(), 2 * 100 + 145 * 10, "value preserved");
    });
    // Walk to the Bloodstone row (5 coins + header row index 5 is
    // the first gem) and sell one with s.
    cx.simulate_keystrokes(window.into(), "j j");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "s");
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &view.read(cx).doc().character.purse;
        assert_eq!(p.treasures.len(), 1);
        assert_eq!(p.gp, 56, "50 gp credited onto the 6 gp held");
        assert_eq!(p.ledger.last().unwrap().note, "Sold 1x Bloodstone");
    });
    let _ = Coin::Gp;
}

#[gpui::test]
fn inventory_add_equip_and_quantity(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ] ]"); // Inventory
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Inventory);
    // Row 0 is the add-item row on an empty inventory.
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "d a g g e r enter");
    cx.run_until_parked();
    let items = cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .inventory
            .0
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    });
    assert_eq!(items, vec!["dagger".to_string()]);
    // +/- adjusts quantity; - back to zero removes.
    cx.simulate_keystrokes(window.into(), "+");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.inventory.0["dagger"].quantity),
        2
    );
    // space on the item equips it.
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).doc().character.inventory.0["dagger"].equipped));
    cx.simulate_keystrokes(window.into(), "- -");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).doc().character.inventory.0.is_empty()));
}

#[gpui::test]
fn inventory_picker_adds_an_srd_item(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ] ]"); // Inventory
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "/");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "flail");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let items = cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .inventory
            .0
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    });
    assert!(items.iter().any(|i| i == "Flail"), "items: {items:?}");
}
