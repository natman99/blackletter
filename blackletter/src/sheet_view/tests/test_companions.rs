//! Sheet view tests: the companions slice.

use super::*;

/// The companion steppers are a pair, and the choice keys walk both
/// ways: `-` wounds, `=` heals, `t`/`T` cycle the caster's runtime
/// choice forward and back, `u`/`z` spend and restore the
/// companion's own charge.
#[gpui::test]
fn companion_keys_wound_heal_and_cycle_both_ways(cx: &mut TestAppContext) {
    use blackletter_types::database::companion::{
        ActionKind, DatabaseCompanion, StatTerm, SummonRule,
    };
    use blackletter_types::database::reference::Reference;
    use blackletter_types::sheet::companion::Companion;
    use blackletter_types::sheet::meter::Meter;

    let mut corpus = test_corpus_owned();
    corpus.companions.push(DatabaseCompanion {
        index: "gym-spirit".into(),
        name: "Gym Spirit".into(),
        class: Reference {
            index: "wizard".into(),
            name: "Wizard".into(),
            url: String::new(),
        },
        level: 1,
        size: "Tiny".into(),
        creature_type: "beast".into(),
        spirit_choice: true,
        ac: vec![StatTerm::Flat(11)],
        hp: vec![StatTerm::Flat(10)],
        summon: Some(SummonRule {
            action: ActionKind::Bonus,
            range_ft: 30,
            meter: Some("Summon Spirit".into()),
            ..Default::default()
        }),
        meters: vec![Meter::new("Summon Spirit".into(), 1, Default::default())],
        ..Default::default()
    });
    corpus.build_indexes();
    let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
    let view = sheet(cx, &root);
    view.update(cx, |v, _cx| {
        v.doc.edit(|c| {
            let mut k = Companion {
                index: "gym-spirit".into(),
                name: "Gym Spirit".into(),
                owner_class: "wizard".into(),
                summoned: true,
                ..Default::default()
            };
            k.meters.meters.insert(
                "Summon Spirit".into(),
                Meter::new("Summon Spirit".into(), 1, Default::default()),
            );
            c.companions.companions.push(k);
        });
        v.section = Section::Companions;
        v.sel = 0;
    });
    let state = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let k = &view.read(cx).doc().character.companions.companions[0];
            (
                k.damage_taken,
                k.spirit_type.clone(),
                k.meters.meters["Summon Spirit"].spent,
            )
        })
    };
    assert_eq!(state(cx), (0, None, 0), "fresh row");
    cx.simulate_keystrokes(window.into(), "- -");
    cx.run_until_parked();
    assert_eq!(state(cx).0, 2, "`-` wounds");
    cx.simulate_keystrokes(window.into(), "=");
    cx.run_until_parked();
    assert_eq!(state(cx), (1, None, 0), "`=` heals");
    cx.simulate_keystrokes(window.into(), "t");
    cx.run_until_parked();
    assert_eq!(state(cx).1.as_deref(), Some("Celestial"), "`t` steps up");
    cx.simulate_keystrokes(window.into(), "shift-t shift-t");
    cx.run_until_parked();
    assert_eq!(
        state(cx).1.as_deref(),
        Some("Fiend"),
        "`T` walks the list backwards"
    );
    cx.simulate_keystrokes(window.into(), "u");
    cx.run_until_parked();
    assert_eq!(state(cx).2, 1, "`u` spends the charge");
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
    assert_eq!(state(cx).2, 0, "`z` restores it");
}

/// g / G reshape a spell-granted minion through the forms open to
/// this caster, in both directions.
#[gpui::test]
fn g_and_shift_g_cycle_the_summoned_form(cx: &mut TestAppContext) {
    use blackletter_types::database::companion::{DatabaseCompanion, StatTerm};
    use blackletter_types::database::reference::Reference;
    use blackletter_types::sheet::class::{Class, Level};
    use blackletter_types::sheet::companion::Companion;

    let mut corpus = test_corpus_owned();
    for (ix, nm) in [("gym-form-a", "Form A"), ("gym-form-b", "Form B")] {
        corpus.companions.push(DatabaseCompanion {
            index: ix.into(),
            name: nm.into(),
            class: Reference {
                index: "wizard".into(),
                name: "Wizard".into(),
                url: String::new(),
            },
            level: 1,
            spell: Some("find-familiar".into()),
            size: "Tiny".into(),
            creature_type: "beast".into(),
            ac: vec![StatTerm::Flat(11)],
            hp: vec![StatTerm::Flat(10)],
            ..Default::default()
        });
    }
    corpus.build_indexes();
    let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
    let view = sheet(cx, &root);
    view.update(cx, |v, _cx| {
        v.doc.edit(|c| {
            c.classes.classes.push(Class::new(Level(1), "wizard"));
            c.sync_spell_slots();
            c.companions.companions.push(Companion {
                index: "gym-form-a".into(),
                name: "Form A".into(),
                owner_class: "wizard".into(),
                spell: Some("find-familiar".into()),
                summoned: true,
                ..Default::default()
            });
        });
        v.section = Section::Companions;
        v.sel = 0;
    });
    let held = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            view.read(cx).doc().character.companions.companions[0]
                .index
                .clone()
        })
    };
    cx.simulate_keystrokes(window.into(), "g");
    cx.run_until_parked();
    assert_eq!(held(cx), "gym-form-b", "`g` adopts the next form");
    cx.simulate_keystrokes(window.into(), "shift-g");
    cx.run_until_parked();
    assert_eq!(held(cx), "gym-form-a", "`G` walks back");
}

/// `w` on a companion row lands on the monster block the sheet is
/// standing in, not on the companion row's display name.
#[gpui::test]
fn w_on_a_companion_row_opens_its_monster_block(cx: &mut TestAppContext) {
    use blackletter_types::database::companion::{DatabaseCompanion, StatBlock, StatTerm};
    use blackletter_types::database::reference::Reference;
    use blackletter_types::sheet::companion::Companion;

    let mut corpus = test_corpus_owned();
    corpus.companions.push(DatabaseCompanion {
        index: "gym-zombie".into(),
        name: "Gym Zombie".into(),
        class: Reference {
            index: "wizard".into(),
            name: "Wizard".into(),
            url: String::new(),
        },
        level: 3,
        spell: Some("animate-dead".into()),
        stat_block: StatBlock::Monster("zombie".into()),
        ac: vec![StatTerm::Flat(8)],
        hp: vec![StatTerm::Flat(22)],
        ..Default::default()
    });
    corpus.build_indexes();
    let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
    let view = sheet(cx, &root);
    view.update(cx, |v, _cx| {
        v.doc.edit(|c| {
            c.companions.companions.push(Companion {
                index: "gym-zombie".into(),
                name: "Gym Zombie".into(),
                owner_class: "wizard".into(),
                spell: Some("animate-dead".into()),
                summoned: true,
                ..Default::default()
            });
        });
        v.section = Section::Companions;
        v.sel = 0;
    });
    cx.simulate_keystrokes(window.into(), "w");
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(root.read(cx).mode(), Mode::Wiki);
        let wiki = root.read(cx).wiki().expect("wiki built").read(cx);
        assert_eq!(
            wiki.selected_entry(),
            Some((WikiKind::Monster, "zombie".into())),
            "the SRD Zombie block, not \"Gym Zombie\""
        );
    });
}
