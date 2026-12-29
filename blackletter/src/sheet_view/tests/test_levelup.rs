//! Sheet view tests: the levelup slice.

use super::*;

#[gpui::test]
fn level_keys_change_levels_and_derived_numbers(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    let pb0 = cx.read(|cx| view.read(cx).doc().character.skills.proficiency_bonus);
    cx.simulate_keystrokes(window.into(), "= = = =");
    cx.run_until_parked();
    let (level, pb) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (c.classes.total_level(), c.skills.proficiency_bonus)
    });
    assert_eq!(level, 5);
    assert_eq!((pb0, pb), (2, 3), "PB derives from total level");
    // Undo walks the snapshots back one keystroke at a time.
    cx.simulate_keystrokes(window.into(), "ctrl-z ctrl-z ctrl-z ctrl-z");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.classes.total_level()),
        1
    );
}

#[gpui::test]
fn level_up_overlay_walks_a_fighter_from_1_to_2(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    cx.simulate_keystrokes(window.into(), "=");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).levelup.is_some()),
        "the overlay opens on + in Basic"
    );
    // HP step: enter accepts the fixed gain; confirm: enter applies.
    cx.simulate_keystrokes(window.into(), "enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.levelup.is_none(), "overlay closed after confirm");
        let c = &v.doc.character;
        assert_eq!(c.classes[0].get_level(), 2);
        // CON 10 (mod 0): fixed gain is d10/2 + 1 + 0 = 6.
        assert_eq!(c.health.max, hp0 + 6);
        assert!(
            c.features
                .inner
                .iter()
                .any(|f| f.name.contains("Action Surge")),
            "level-2 grant landed"
        );
    });
    // One ctrl-z walks the whole level-up back (single undo snapshot).
    cx.simulate_keystrokes(window.into(), "ctrl-z");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 1, "undo reverts the level");
        assert_eq!(c.health.max, hp0, "undo reverts the HP");
    });
}

#[gpui::test]
fn level_up_overlay_esc_cancels_without_touching_the_sheet(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    cx.simulate_keystrokes(window.into(), "= r escape");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.levelup.is_none(), "esc closes the overlay");
        let c = &v.doc.character;
        assert_eq!(c.classes[0].get_level(), 1, "level untouched");
        assert_eq!(c.health.max, hp0, "HP untouched");
    });
    // Keyboard focus came back to the sheet: `]` moves sections.
    cx.simulate_keystrokes(window.into(), "]");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).section),
        Section::Abilities,
        "focus is back on the sheet after cancel"
    );
}

#[gpui::test]
fn level_up_overlay_prompts_subclass_at_3_and_asi_at_4(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // L1 -> L2 (HP, confirm).
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    // L2 -> L3: HP enter, subclass step accepts the first option
    // (champion, per the corpus order the engine tests rely on),
    // confirm enter.
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 3);
        assert_eq!(c.classes[0].subclass, "champion", "subclass applied");
        assert!(
            c.features
                .inner
                .iter()
                .any(|f| f.name.contains("Improved Critical")),
            "champion level-3 feature granted"
        );
    });
    // L3 -> L4: HP enter, confirm enter — the ASI level chains the
    // feat picker (ASI row first) and the sheet stays untouched
    // until the feat-or-ASI decision lands.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(
            v.doc.character.classes[0].get_level(),
            3,
            "the level is held until the ASI/feat decision"
        );
        assert_eq!(
            v.picker.as_ref().unwrap().read(cx).row_indexes()[0],
            "asi",
            "the chained picker leads with the ASI row"
        );
    });
    // Pick the ASI row: the ASI menu opens; `l` bumps STR twice.
    cx.simulate_keystrokes(window.into(), "enter l l enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 4);
        assert_eq!(c.ability_scores.str.base, 12, "STR +2 from the ASI");
    });
}

#[gpui::test]
fn level_down_past_the_archetype_unpicks_the_subclass(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            view.read(cx).doc().character.classes[0].subclass,
            "champion",
            "archetype picked at 3"
        );
    });
    // `-` peels L3: the ledger revokes the champion grants, and the
    // archetype pick must be cleared with them (the bug: a stale
    // subclass string suppressed the overlay's archetype step
    // forever after a level-down).
    cx.simulate_keystrokes(window.into(), "-");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 2);
        assert_eq!(c.classes[0].subclass, "", "the archetype pick revoked");
    });
    // L2 -> L3 again: the overlay prompts the archetype once more.
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 3);
        assert_eq!(
            c.classes[0].subclass, "champion",
            "the archetype step re-appeared"
        );
    });
}

#[gpui::test]
fn level_up_feat_pick_applies_level_and_feat_in_one_snapshot(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    // L4: the feat picker chains open; pick the first feat row
    // (row 1, under the ASI row) — picker movement is arrows,
    // printables go to the filter field.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "down enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        let c = &v.doc.character;
        assert_eq!(c.classes[0].get_level(), 4, "level applied with the feat");
        assert_eq!(
            c.ability_scores.str.base, 10,
            "no ASI bumps with feat chosen"
        );
        assert_eq!(c.feats.len(), 1, "the picked feat landed");
    });
    // One ctrl-z walks level + feat back together.
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    cx.simulate_keystrokes(window.into(), "ctrl-z");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(v.doc().character.classes[0].get_level(), 3);
        assert!(v.doc().character.feats.is_empty(), "undo took the feat too");
        assert!(v.doc().character.health.max < hp0, "undo took the HP too");
    });
}

#[gpui::test]
fn asi_menu_offers_two_points_capped_per_stat_and_applies(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // Walk to L4: the ASI level chains the feat picker open with
    // the ASI row, so the points are never silently lost.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(
            v.doc.character.classes[0].get_level(),
            3,
            "held for the decision"
        );
        assert_eq!(
            v.picker.as_ref().unwrap().read(cx).row_indexes()[0],
            "asi",
            "the ASI level offers the ASI row through the picker"
        );
    });
    // Pick the ASI row: the standalone menu opens.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).asi.is_some()));
    // Three bumps on STR: the third is refused (max +2 per stat).
    cx.simulate_keystrokes(window.into(), "l l l");
    cx.run_until_parked();
    cx.read(|cx| {
        let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
        assert_eq!(asi.deltas(), vec![(Score::Str, 2)], "PHB +2 cap");
    });
    // Splitting past the budget is refused too.
    cx.simulate_keystrokes(window.into(), "j l");
    cx.run_until_parked();
    cx.read(|cx| {
        let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
        assert_eq!(asi.deltas(), vec![(Score::Str, 2)], "budget of 2 total");
    });
    // `h` takes a bump back off the selected score (walk `k` back
    // to STR first — `j` had moved selection to DEX).
    cx.simulate_keystrokes(window.into(), "k h");
    cx.run_until_parked();
    cx.read(|cx| {
        let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
        assert_eq!(asi.deltas(), vec![(Score::Str, 1)], "h decreases");
    });
    // Reset, split 1/1, apply.
    cx.simulate_keystrokes(window.into(), "r l j l enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.asi.is_none(), "the menu closed on confirm");
        let c = &v.doc.character;
        assert_eq!(
            c.classes[0].get_level(),
            4,
            "the level applied with the ASI"
        );
        assert_eq!(c.ability_scores.str.base, 11);
        assert_eq!(c.ability_scores.dex.base, 11);
    });
}

#[gpui::test]
fn cancelling_the_chained_asi_menu_cancels_the_whole_level_up(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    // L3 -> L4: the feat picker chains; pick the ASI row.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).asi.is_some()));
    // Esc in the ASI menu cancels the ENTIRE level-up: an
    // incomplete character improvement must not land on the sheet.
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.asi.is_none(), "esc closes the ASI menu");
        assert!(
            v.pending_levelup.is_none(),
            "the pending level-up was dropped"
        );
        let c = &v.doc.character;
        assert_eq!(c.classes[0].get_level(), 3, "the level was NOT applied");
        assert_eq!(c.health.max, hp0, "HP untouched");
        assert_eq!(c.ability_scores.str.base, 10, "no bumps");
    });
}

#[gpui::test]
fn level_down_revokes_asi_bumps_from_the_ledger(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // Walk to L4 taking the ASI: +2 STR via the chained menu.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter l l enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.ability_scores.str.base, 12);
        assert_eq!(c.level_grants.len(), 3, "one entry per level entered");
    });
    // `-` down from 4: the ledger revokes exactly the L4 bumps.
    cx.simulate_keystrokes(window.into(), "-");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 3);
        assert_eq!(c.ability_scores.str.base, 10, "ASI bumps revoked");
        assert!(c.level_grants.len() == 2, "only the L4 entry was consumed");
    });
    // `-` again (L3, no ASI level): nothing else changes.
    cx.simulate_keystrokes(window.into(), "-");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 2);
        assert_eq!(c.ability_scores.str.base, 10);
    });
}

#[gpui::test]
fn level_down_revokes_an_asi_swap_feat(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // Walk to L4 taking a FEAT instead of the bumps.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "down enter");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).doc().character.feats.len()), 1);
    // `-` down from 4: the ledger's feat is revoked with the level.
    cx.simulate_keystrokes(window.into(), "-");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 3);
        assert!(c.feats.is_empty(), "the ASI-swap feat was revoked");
        assert!(c.level_grants.iter().all(|g| g.level != 4));
    });
}

#[gpui::test]
fn level_down_revokes_hp_and_granted_features(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    // L1 -> L2: Action Surge (with its charge meter) + fixed HP.
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 2);
        assert!(c.health.max > hp0);
        assert!(
            c.features
                .inner
                .iter()
                .any(|f| f.name.contains("Action Surge"))
        );
    });
    // `-`: HP and the level-2 feature come back off.
    cx.simulate_keystrokes(window.into(), "-");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes[0].get_level(), 1);
        assert_eq!(c.health.max, hp0, "the level's HP was revoked");
        assert!(
            !c.features
                .inner
                .iter()
                .any(|f| f.name.contains("Action Surge")),
            "the granted feature was revoked"
        );
        assert!(!c.meters.meters.contains_key("Action Surge (1 use)"));
    });
}

#[gpui::test]
fn the_first_class_can_never_be_removed(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // Give the sheet a multiclass directly (wizard second, with one
    // ledgered level of its own).
    view.update(cx, |v, _| {
        let mut w = v.doc.character.classes.classes[0].clone();
        w.set_class("wizard");
        w.set_level(1);
        w.subclass = String::new();
        v.doc.character.classes.classes.push(w);
        v.doc
            .character
            .level_grants
            .push(blackletter_types::sheet::LevelGrant {
                class_pos: 1,
                class_index: "wizard".into(),
                level: 1,
                hp: 6,
                feature_names: vec!["Spellcasting: Wizard".into()],
                subclass_feature_names: Vec::new(),
                deltas: Vec::new(),
                feat: None,
                superseded_features: Vec::new(),
            });
    });
    // `M` with the FIRST class selected: refused, stack intact.
    view.update(cx, |v, _| v.class_sel = 0);
    cx.simulate_keystrokes(window.into(), "M");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(
            v.doc().character.classes.classes.len(),
            2,
            "first class kept"
        );
        assert_eq!(v.doc().character.level_grants.len(), 1, "ledger untouched");
    });
    // `M` with the SECOND class selected: removed, and its ledger
    // entries drop with it.
    view.update(cx, |v, _| v.class_sel = 1);
    cx.simulate_keystrokes(window.into(), "M");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        let c = &v.doc().character;
        assert_eq!(
            c.classes.classes.len(),
            1,
            "the multiclass class was removed"
        );
        assert_eq!(c.classes.classes[0].class.to_string(), "Fighter");
        assert!(c.level_grants.iter().all(|g| g.class_pos == 0));
        assert!(c.level_grants.iter().all(|g| g.class_index != "wizard"));
    });
}

#[gpui::test]
fn cancelling_the_chained_feat_picker_cancels_the_whole_level_up(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= enter enter enter");
    cx.run_until_parked();
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    cx.simulate_keystrokes(window.into(), "= enter enter");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).picker.is_some()));
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none(), "esc closes the picker");
        assert!(
            v.pending_levelup.is_none(),
            "the pending level-up was dropped"
        );
        let c = &v.doc.character;
        assert_eq!(c.classes[0].get_level(), 3, "the level was NOT applied");
        assert_eq!(c.health.max, hp0, "HP untouched");
    });
}

#[gpui::test]
fn add_class_is_gated_by_multiclass_prerequisites(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // All-10 default sheet: wizard needs INT 13 — the pick is refused.
    cx.simulate_keystrokes(window.into(), "m");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).picker.is_some()),
        "m opens the class picker"
    );
    cx.simulate_input(window.into(), "wizard");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(v.doc.character.classes.classes.len(), 1);
        assert!(v.picker.is_none(), "picker closed after the refusal");
    });
}

#[gpui::test]
fn add_class_grants_the_reduced_multiclass_package(cx: &mut TestAppContext) {
    use blackletter_types::sheet::class::ClassType;
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    // Meet the wizard's INT 13 multiclass prerequisite.
    view.update(cx, |v, _| v.doc.character.ability_scores.int.base = 13);
    let profs0 = cx.read(|cx| view.read(cx).doc().character.proficiencies.specific.len());
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
    cx.simulate_keystrokes(window.into(), "m");
    cx.run_until_parked();
    cx.simulate_input(window.into(), "wizard");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        let c = &v.doc.character;
        assert_eq!(c.classes.classes.len(), 2);
        assert_eq!(c.classes.classes[1].class, ClassType::Wizard);
        assert_eq!(c.classes.classes[1].get_level(), 1);
        assert_eq!(c.classes.total_level(), 2);
        // Level-1 HP rule: full d6 + CON mod 0.
        assert_eq!(c.health.max, hp0 + 6);
        // PHB: a new class grants no skill proficiencies; the
        // wizard's multiclass proficiency set is empty anyway.
        assert_eq!(c.proficiencies.specific.len(), profs0);
        // SRD wizard level 1 feature lands.
        assert!(
            c.features
                .inner
                .iter()
                .any(|f| f.name == "Spellcasting: Wizard")
                && c.features.inner.iter().any(|f| f.name == "Arcane Recovery"),
            "SRD wizard level-1 features land"
        );
        // Multiclass caster level 1 -> two 1st-level slots.
        let slot = &c.meters.meters["spell_slot_1"];
        assert_eq!(slot.slot_number, 2);
    });
    // One ctrl-z reverts the whole multiclass.
    cx.simulate_keystrokes(window.into(), "ctrl-z");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.classes.classes.len(), 1);
        assert_eq!(c.health.max, hp0);
    });
}

#[gpui::test]
fn level_up_only_opens_from_the_basic_tab(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "=");
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(
            v.levelup.is_none(),
            "no level-up screen opens from another tab"
        );
        assert_eq!(
            v.doc.character.classes[0].get_level(),
            1,
            "no silent level bump outside Basic"
        );
    });
}
