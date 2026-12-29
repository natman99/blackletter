//! Sheet view tests: the spells slice.

use super::*;

#[gpui::test]
fn spells_section_casts_and_toggles_prepared(cx: &mut TestAppContext) {
    use blackletter_types::{
        class::{Class, Level},
        spells::Spell,
    };
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            c.classes.classes.push(Class::new(Level(1), "wizard"));
            c.ability_scores.wis.base = 16;
            c.ability_modifier = Score::Wis;
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            let sp = Spell {
                name: "shield".into(),
                level: 1,
                concentration: true,
                ..Spell::default()
            };
            c.spells.spells.insert("shield".into(), sp);
        });
    });
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    // Slot meters live in the LEVEL 1 header now, not in rows: spend
    // both through the document so the cast below must fail.
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            if let Some(m) = c.meters.meters.get_mut("spell_slot_1") {
                m.spent = 2;
            }
        });
    });
    cx.run_until_parked();
    // Row 0 is the shield spell row; cast with no slots left.
    cx.simulate_keystrokes(window.into(), "t");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).doc().character.concentrating.is_none()),
        "a failed cast must not start concentration"
    );
    // Restore the pips, then cast: shield concentrates at DC 13.
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            if let Some(m) = c.meters.meters.get_mut("spell_slot_1") {
                m.spent = 0;
            }
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "t");
    cx.run_until_parked();
    let snap = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (
            c.meters.meters["spell_slot_1"].spent,
            c.concentrating.as_ref().map(|k| k.spell_name.clone()),
            c.concentrating.as_ref().map(|k| k.save_dc),
        )
    });
    assert_eq!(snap.0, 1, "casting spends a slot");
    assert_eq!(snap.1.as_deref(), Some("shield"));
    assert_eq!(snap.2, Some(13), "8 + PB 2 + WIS 3");
    // Prepared toggle on the spell row (wizard = PreparedWithSpellbook).
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).doc().character.spells.spells["shield"].prepared),
        "space toggles prepared for prepared casters"
    );
}

#[gpui::test]
fn z_restores_the_slot_drained_by_the_last_cast(cx: &mut TestAppContext) {
    use blackletter_types::sheet::meter::Meter;
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    // Seed the state a cast leaves behind: one spent slot + the
    // remembered meter name.
    view.update(cx, |v, _cx| {
        v.doc.edit(|c| {
            c.meters.meters.insert(
                "spell_slot_1".into(),
                Meter {
                    name: "spell_slot_1".into(),
                    slot_number: 1,
                    spent: 1,
                    ..Default::default()
                },
            );
        });
        v.last_cast_slot = Some("spell_slot_1".into());
    });
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.meters.meters["spell_slot_1"].spent, 0);
    });
    // A second z has nothing to undo but must not panic.
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
}

#[gpui::test]
fn z_in_spells_restores_the_cursors_level_slot(cx: &mut TestAppContext) {
    use blackletter_types::sheet::meter::Meter;
    use blackletter_types::sheet::spells::Spell;
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    // A level-1 spell on the sheet, one spent L1 slot, and a
    // remembered L2 meter: z on the L1 row must restore L1 (the
    // cursor's section), not the remembered L2 (user bug
    // 2026-12-13: z restored the LAST cast regardless of section).
    view.update(cx, |v, _cx| {
        v.doc.edit(|c| {
            let sp = Spell {
                name: "Magic Missile".into(),
                level: 1,
                ..Default::default()
            };
            c.spells.spells.insert("Magic Missile".into(), sp);
            c.meters.meters.insert(
                "spell_slot_1".into(),
                Meter {
                    name: "spell_slot_1".into(),
                    slot_number: 1,
                    spent: 1,
                    ..Default::default()
                },
            );
            c.meters.meters.insert(
                "spell_slot_2".into(),
                Meter {
                    name: "spell_slot_2".into(),
                    slot_number: 1,
                    spent: 1,
                    ..Default::default()
                },
            );
        });
        v.last_cast_slot = Some("spell_slot_2".into());
    });
    // Walk to the Spells section (Basic..Spells = 4 gates).
    cx.simulate_keystrokes(window.into(), "] ] ] ]");
    cx.run_until_parked();
    // Cursor on the first spell row (row 0 is the L1 spell).
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
    cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        assert_eq!(c.meters.meters["spell_slot_1"].spent, 0, "L1 restored");
        assert_eq!(c.meters.meters["spell_slot_2"].spent, 1, "L2 untouched");
    });
}

#[gpui::test]
fn shift_r_swaps_a_clockwork_table_spell(cx: &mut TestAppContext) {
    // Blessing of the Clockwork in the sheet: `R` on an expanded-
    // table spell opens a picker of legal same-level replacements,
    // trades the spells, and RECORDS the swap so later retroactive
    // table grants (level-up) never resurrect the traded-away one.
    // The pack fixture lives in a throwaway temp dir the test owns.
    let dir =
        std::env::temp_dir().join(format!("blackletter-swap-pack-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("5e-SRD-Subclasses.json"),
        r#"[{"index":"clockwork-soul","name":"Clockwork Soul","class":{"index":"warlock","name":"Warlock","url":"/api/2014/classes/warlock"},"subclass_flavor":"Otherworldly Patron","desc":["probe"],"spells":[{"prerequisites":[{"index":"level-1","name":"Level 1","type":"level"}],"spell":{"index":"burning-hands","name":"Burning Hands","url":""}},{"prerequisites":[{"index":"level-1","name":"Level 1","type":"level"}],"spell":{"index":"command","name":"Command","url":""}}],"url":""}]"#,
    )
    .unwrap();
    let mut raw = test_corpus_owned();
    raw.merge_dir(&dir).expect("swap pack merges");
    std::fs::remove_dir_all(&dir).ok();
    let corpus = Arc::new(raw);
    let (window, root) = open_sheet_with(cx, Some(corpus.clone()));
    let view = sheet(cx, &root);
    // Seat the character as a Clockwork Soul warlock with the table
    // spells granted (the level-up flow's own grant call).
    view.update(cx, |v, _| {
        v.doc.edit(move |c| {
            c.classes.classes[0].set_class("warlock");
            c.classes.classes[0].set_level(2);
            c.classes.classes[0].subclass = "clockwork-soul".into();
            let _ = c.grant_subclass_spells(&corpus, "clockwork-soul", 2);
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    let row = cx.read(|cx| {
        view.read(cx)
            .spell_rows()
            .iter()
            .position(|(n, _)| n == "Burning Hands")
            .expect("table spell on the sheet")
    });
    view.update(cx, |v, _| v.sel = row);
    cx.simulate_keystrokes(window.into(), "shift-r");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).picker.is_some()),
        "R opens the replacement picker on a table spell"
    );
    let rows = cx.read(|cx| {
        view.read(cx)
            .picker
            .as_ref()
            .unwrap()
            .read(cx)
            .row_indexes()
    });
    assert!(
        rows.iter().any(|r| r == "expeditious-retreat"),
        "legal L1 transmutation wizard-list spell offered: {rows:?}"
    );
    assert!(
        !rows.iter().any(|r| r == "command"),
        "already-learned spells stay out of the replacement list"
    );
    assert!(
        !rows.iter().any(|r| r == "fireball"),
        "wrong-level spells stay out"
    );
    cx.simulate_input(window.into(), "expeditious");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let (spells, swaps) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (
            c.spells.spells.keys().cloned().collect::<Vec<_>>(),
            c.expanded_swaps.clone(),
        )
    });
    assert!(
        spells.iter().any(|s| s == "Expeditious Retreat"),
        "replacement learned: {spells:?}"
    );
    assert!(
        !spells.iter().any(|s| s == "Burning Hands"),
        "table spell traded away: {spells:?}"
    );
    assert_eq!(
        swaps,
        vec![blackletter_types::sheet::ExpandedSwap {
            from: "Burning Hands".into(),
            to: "expeditious-retreat".into(),
        }],
        "the swap is recorded on the sheet"
    );
}

#[gpui::test]
fn d_removes_a_known_spell(cx: &mut TestAppContext) {
    use blackletter_types::spells::Spell;
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            c.spells.spells.insert(
                "shield".into(),
                Spell {
                    name: "shield".into(),
                    level: 1,
                    ..Default::default()
                },
            );
        });
    });
    cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
    cx.run_until_parked();
    // No slot meters on this sheet (no casting class), so row 0 is
    // the spell row. One D arms, the second removes.
    cx.simulate_keystrokes(window.into(), "shift-d");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view
            .read(cx)
            .doc()
            .character
            .spells
            .spells
            .contains_key("shield")),
        "one D only arms"
    );
    cx.simulate_keystrokes(window.into(), "shift-d");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).doc().character.spells.spells.is_empty()),
        "the second D removes the spell"
    );
    cx.simulate_keystrokes(window.into(), "ctrl-z");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view
            .read(cx)
            .doc()
            .character
            .spells
            .spells
            .contains_key("shield")),
        "undo restores it"
    );
}
