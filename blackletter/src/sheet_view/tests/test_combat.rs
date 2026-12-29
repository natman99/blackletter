//! Sheet view tests: the combat slice.

use super::*;

#[gpui::test]
fn damage_respects_concentration_and_rest_restores(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            c.start_concentration("Haste", 13);
        });
    });
    cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "d");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).field.is_some()),
        "d opens the damage field"
    );
    cx.simulate_keystrokes(window.into(), "4");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).field.as_ref().unwrap().1.text().to_string()),
        "4"
    );
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let (hp, conc) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (
            c.health.current,
            c.concentrating.as_ref().map(|k| k.spell_name.clone()),
        )
    });
    assert_eq!(hp, 6, "4 bludgeoning against nothing resisted");
    // The concentration save is a real d20 roll: Haste survives on a save,
    // is broken otherwise. Either is consistent; anything else is not.
    assert!(
        conc.as_deref().is_none_or(|s| s == "Haste"),
        "concentration is kept or broken, never renamed"
    );

    // Long rest brings HP back to full.
    cx.simulate_keystrokes(window.into(), "shift-s");
    cx.run_until_parked();
    let full = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (c.health.current, c.max_health_total())
    });
    assert_eq!(full.0, full.1);
}

#[gpui::test]
fn f_heals_through_the_amount_field(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.current);
    // Take 4 damage first so the heal isn't clamped at max HP.
    cx.simulate_keystrokes(window.into(), "d 4 enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "f 3 enter");
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(view.read(cx).doc().character.health.current, hp0 - 4 + 3);
    });
}

#[gpui::test]
fn dice_tray_rolls_all_kinds(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    // Attack with advantage: "a" opens the prompt, "a" marks adv.
    cx.simulate_keystrokes(window.into(), "a a enter");
    cx.run_until_parked();
    let log = cx.read(|cx| view.read(cx).roll_log.clone());
    assert_eq!(log.len(), 1, "{log:?}");
    // NB: a natural 20 appends " CRIT!" after the (adv) marker, so
    // match the marker with contains, not ends_with (flaky otherwise).
    assert!(
        log[0].starts_with("attack ") && log[0].contains("(adv)"),
        "{log:?}"
    );
    // Save.
    cx.simulate_keystrokes(window.into(), "v d e x enter");
    cx.run_until_parked();
    let log = cx.read(|cx| view.read(cx).roll_log.clone());
    assert!(
        log.last().is_some_and(|l| l.starts_with("Dex save")),
        "{log:?}"
    );
    // Check by skill prefix.
    cx.simulate_keystrokes(window.into(), "c p e r enter");
    cx.run_until_parked();
    let log = cx.read(|cx| view.read(cx).roll_log.clone());
    assert!(
        log.last()
            .is_some_and(|l| l.starts_with("Perception check")),
        "{log:?}"
    );
    // Damage expression with a type: resisted/vulnerable/no effect.
    cx.simulate_keystrokes(window.into(), "x 2 d 6 enter");
    cx.run_until_parked();
    let log = cx.read(|cx| view.read(cx).roll_log.clone());
    assert!(log.last().is_some_and(|l| l.starts_with("2d6:")), "{log:?}");
    assert_eq!(log.len(), 4);
}

#[gpui::test]
fn massive_overflow_kills_instantly(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
    cx.run_until_parked();
    // Default sheet: 10 max HP. 30 damage -> overflow 20 >= 10: dead.
    cx.simulate_keystrokes(window.into(), "d 3 0 enter");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).doc().character.is_dead()));
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.health.current),
        0
    );
    // Undo revives the whole event.
    cx.simulate_keystrokes(window.into(), "ctrl-z");
    cx.run_until_parked();
    assert!(!cx.read(|cx| view.read(cx).doc().character.is_dead()));
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.health.current),
        10
    );
}

#[gpui::test]
fn combat_hit_dice_and_death_saves(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
    cx.run_until_parked();
    // Damage down to 4/10, then spend the single d10 hit die.
    cx.simulate_keystrokes(window.into(), "d 4 enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.health.current),
        6
    );
    // Add 5 temp HP, apply 6 damage, health should be 6 (prev test) - 1 and temp HP should be zero
    cx.simulate_keystrokes(window.into(), "j j + + + + +");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "d 6 enter");
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.health.current),
        5
    );
    assert_eq!(cx.read(|cx| view.read(cx).doc().character.health.bonus), 0);
    // Row 8 = spend hit die (j x6 from row 2).
    cx.simulate_keystrokes(window.into(), "j j j j j j");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).sel), 8);
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    let (hp, dice) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (c.health.current, c.classes.classes[0].healing_die_remaining)
    });
    assert!(hp > 5, "hit die healed ({hp})");
    assert_eq!(dice, 0, "the L1 die is spent");
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.classes.classes[0].healing_die_remaining),
        0,
        "no dice left to spend"
    );
    // z on the hit-die row refunds the last die and takes back the
    // heal (user bug 2026-12-13: the tooltip promised this, it
    // never worked).
    let healed_hp = cx.read(|cx| view.read(cx).doc().character.health.current);
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
    let (hp2, dice2) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (c.health.current, c.classes.classes[0].healing_die_remaining)
    });
    assert_eq!(dice2, 1, "the die comes back");
    assert!(
        hp2 < healed_hp,
        "the heal is taken back ({hp2} < {healed_hp})"
    );
    // Row 9 = death save roll. While standing (HP > 0) the roll is
    // REFUSED (2026-11-29: the engine resets pips at HP > 0, which
    // looked like a flip-flopping counter), so pips stay at zero.
    cx.simulate_keystrokes(window.into(), "j");
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(
            c.death_saves.successes + c.death_saves.failures,
            0,
            "no pips from a death save rolled while standing"
        );
        assert!(c.health.current > 0, "the refused roll changed nothing");
    });
    // Down at 0 HP: the roll records a pip (or a nat 20 revives, or
    // a third success stabilizes — any of those is consistent).
    view.update(cx, |v, _| v.doc.edit(|c| c.health.current = 0));
    let hp_before = cx.read(|cx| view.read(cx).doc().character.health.current);
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    let (ds, hp_after) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (c.death_saves, c.health.current)
    });
    // RNG branches: a pip is recorded; a nat 20 revives (regain 1 HP,
    // pips reset) or stabilizes — both leave no pips behind, so ANY HP
    // change and `stable` are accepted alternates (flaky-proof).
    assert!(
        ds.successes + ds.failures > 0 || ds.stable || hp_after != hp_before,
        "a save was recorded, a nat 20 moved HP, or stabilized"
    );
    cx.simulate_keystrokes(window.into(), "S"); // shift-S long rest
    cx.run_until_parked();
    let ds = cx.read(|cx| view.read(cx).doc().character.death_saves);
    assert_eq!(
        ds.successes + ds.failures,
        0,
        "long rest clears death saves"
    );
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.classes.classes[0].healing_die_remaining),
        1,
        "long rest regains the spent die"
    );
}

#[gpui::test]
fn conditions_add_tick_and_remove(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]"); // Conditions
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Conditions);
    // Row 0 is Blinded in the picker: apply it, then set a 2-round timer.
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).sel), 0);
    assert!(cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .conditions
            .conditions
            .iter()
            .any(|c| c.kind.to_string() == "Blinded")
    }));
    cx.simulate_keystrokes(window.into(), "+ +");
    cx.run_until_parked();
    // Two ticks expire it; the third tick would leave nothing to remove.
    cx.simulate_keystrokes(window.into(), "t t");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view
            .read(cx)
            .doc()
            .character
            .conditions
            .conditions
            .is_empty()),
        "expired conditions are removed by tick_conditions"
    );
    // Space again removes the condition.
    cx.simulate_keystrokes(window.into(), "space t");
    cx.run_until_parked();
    assert!(cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .conditions
            .conditions
            .iter()
            .any(|c| c.kind.to_string() == "Blinded")
    }));
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert!(cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .conditions
            .conditions
            .is_empty()
    }));
}

#[gpui::test]
fn manual_death_saves_on_the_combat_rows(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
    cx.run_until_parked();
    // Row 11: successes via +.
    cx.simulate_keystrokes(window.into(), "j j j j j j j j j j j");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).sel), 11);
    cx.simulate_keystrokes(window.into(), "+ +");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.death_saves.successes),
        2,
        "+/- sets successes manually"
    );
    // Row 12: failures via +.
    cx.simulate_keystrokes(window.into(), "j +");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.death_saves.failures),
        1,
        "+/- sets failures manually"
    );
    // Row 13: space toggles stable.
    cx.simulate_keystrokes(window.into(), "j space");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).doc().character.death_saves.stable),
        "space toggles stable"
    );
    // A third success on row 11 auto-stabilizes.
    cx.simulate_keystrokes(window.into(), "k k +");
    cx.run_until_parked();
    cx.read(|cx| {
        let ds = &view.read(cx).doc().character.death_saves;
        assert_eq!(ds.successes, 3);
        assert!(ds.stable, "three successes stabilize");
    });
    // Undo walks every manual change back.
    cx.simulate_keystrokes(window.into(), "ctrl-z ctrl-z ctrl-z ctrl-z ctrl-z");
    cx.run_until_parked();
    cx.read(|cx| {
        let ds = &view.read(cx).doc().character.death_saves;
        assert_eq!(ds.successes, 0);
        assert_eq!(ds.failures, 0);
        assert!(!ds.stable);
    });
}

#[gpui::test]
fn conditions_fold_out_their_descriptions(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]"); // Conditions
    cx.run_until_parked();
    // Applying a condition stores the SRD text on it (fold-out source).
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    let desc = cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .conditions
            .conditions
            .iter()
            .find(|c| c.kind.to_string() == "Blinded")
            .map(|c| c.desc.clone())
            .unwrap_or_default()
    });
    assert!(desc.contains("can't see"), "SRD text stored: {desc:?}");
    // enter folds the description out (and back).
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).expanded),
        Some((Section::Conditions, 0))
    );
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).expanded), None);
}
