//! Wizard tests.

use super::*;

fn test_corpus() -> Arc<Corpus> {
    use blackletter_types::database::reference::Edition;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
}

/// A race whose bonuses are a CHOICE (half-elf in the SRD; variant
/// human in the pack) must get an ability-bonus step: without it the
/// draft never fills `ability_bonuses` and `build_character` refuses
/// to create the sheet ("offers 2 ability bonus choice(s)").
#[gpui::test]
fn a_choice_bonus_race_gets_an_ability_bonuses_step(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "H a l e enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "h a l f - e enter");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("wizard open");
    assert_eq!(
        wiz.read_with(cx, |w, _| w.step()),
        Step::AbilityBonuses,
        "half-elf's chosen +1s get their own step after race"
    );
    // Enter with nothing selected holds the step.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.step()),
        Step::AbilityBonuses,
        "the step gates on the pick count"
    );
    // Toggle two scores: STR, then j to DEX.
    cx.simulate_keystrokes(window.into(), "space j space");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.ability_bonuses.clone()),
        vec!["str".to_string(), "dex".to_string()],
    );
    // A third toggle is refused (choose 2).
    cx.simulate_keystrokes(window.into(), "j space");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.ability_bonuses.len()),
        2,
        "choose 2 means choose 2"
    );
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Class);

    // Finish the walk: class, background, array, prompts, spells.
    cx.simulate_keystrokes(window.into(), "w i z enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "a c o enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "right down right down right down right down right down right enter",
    );
    cx.run_until_parked();
    // Half-elf adds a Skill Versatility prompt after the class's own
    // prompts: three equipment (1 each), wizard skills (2), versatility (2).
    cx.simulate_keystrokes(
        window.into(),
        "space enter space enter space enter space j space enter space j space enter space enter",
    );
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "f i r e enter l i g h t enter m a g e enter m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter enter enter",
    );
    cx.run_until_parked();
    assert!(
        root.read_with(cx, |r, _| r.wizard().is_none()),
        "the half-elf creates: the chosen bonuses reached the draft"
    );
}

/// TCE "Customizing Your Origin": `c` on the bonus step switches to
/// a free allocation of the race's increase pool (prefilled with the
/// race's own mapping); the allocation validates and reaches the
/// created sheet.
#[gpui::test]
fn custom_origin_mode_reassigns_the_bonus_step(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    use blackletter_types::sheet::feature::AbilityScoreBonus;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "H a l e enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "h a l f - e enter");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("wizard open");
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::AbilityBonuses);
    // `c` enters custom mode prefilled with the race's own mapping:
    // Cha +2 (fixed) plus the two chosen slots on Str and Dex.
    cx.simulate_keystrokes(window.into(), "c");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.custom_origin_bonuses.clone()),
        vec![
            AbilityScoreBonus {
                score: Score::Cha,
                bonus: 2
            },
            AbilityScoreBonus {
                score: Score::Str,
                bonus: 1
            },
            AbilityScoreBonus {
                score: Score::Dex,
                bonus: 1
            },
        ],
        "custom mode prefills the default mapping"
    );
    // Move the Str +1 to Wis: cycle Str off (+1→+2→off), walk to
    // Wis, toggle +1.
    cx.simulate_keystrokes(window.into(), "space space j j j j space");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.custom_origin_bonuses.clone()),
        vec![
            AbilityScoreBonus {
                score: Score::Cha,
                bonus: 2
            },
            AbilityScoreBonus {
                score: Score::Dex,
                bonus: 1
            },
            AbilityScoreBonus {
                score: Score::Wis,
                bonus: 1
            },
        ],
    );
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Class);

    // Finish the walk (same prompt chain as the choice-bonus test).
    cx.simulate_keystrokes(window.into(), "w i z enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "a c o enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "right down right down right down right down right down right enter",
    );
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "space enter space enter space enter space j space enter space j space enter space enter",
    );
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "f i r e enter l i g h t enter m a g e enter m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter enter enter",
    );
    cx.run_until_parked();
    assert!(
        root.read_with(cx, |r, _| r.wizard().is_none()),
        "the custom-origin half-elf creates"
    );
}

/// Drives the wizard exactly like the live check: open via
/// ctrl-shift-n, pick through the pickers with `enter`, then press
/// `right` on the scores step. This is the regression test for the
/// picker-close focus drop and the shadowed right-arrow binding.
#[gpui::test]
fn the_full_picker_flow_leaves_the_scores_step_responsive(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();

    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    // Typo + backspace: FIELD_CTX backspace must reach the field
    // (live bug: the wizard never handled FieldBackspace).
    cx.simulate_keystrokes(window.into(), "T e s t y z backspace enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "e l f enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter"); // first elf subrace
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter"); // fixed racial bonuses
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "w i z enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "a c o enter");
    cx.run_until_parked();

    let root = window.root(cx).unwrap();
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("wizard open");
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.name.clone()),
        "Testy",
        "backspace deleted the typo'd z"
    );
    let step = wiz.read_with(cx, |w, _| w.step());
    assert_eq!(step, Step::Scores, "flow reached the scores step");

    // The live bug: after the last picker closed, arrow keys died.
    cx.simulate_keystrokes(window.into(), "right");
    cx.run_until_parked();
    let s0 = wiz.read_with(cx, |w, _| w.draft.scores[0]);
    assert!(s0.is_some(), "right arrow assigned STR ({s0:?})");
    cx.simulate_keystrokes(window.into(), "left");
    cx.run_until_parked();
    let s0b = wiz.read_with(cx, |w, _| w.draft.scores[0]);
    assert_ne!(s0, s0b, "left arrow cycled {s0:?} -> {s0b:?}");
    // Regression (live check): right after an assignment must change
    // the value, not cycle a duplicated pool entry onto itself.
    cx.simulate_keystrokes(window.into(), "right right");
    cx.run_until_parked();
    let s0c = wiz.read_with(cx, |w, _| w.draft.scores[0]);
    assert_ne!(s0b, s0c, "right cycled again {s0b:?} -> {s0c:?}");
    // Backspace clears an assigned score (live check: no way to undo).
    cx.simulate_keystrokes(window.into(), "backspace");
    cx.run_until_parked();
    let s0d = wiz.read_with(cx, |w, _| w.draft.scores[0]);
    assert_eq!(s0d, None, "backspace cleared STR ({s0d:?})");
    cx.simulate_keystrokes(window.into(), "down right");
    cx.run_until_parked();
    let s1 = wiz.read_with(cx, |w, _| w.draft.scores[1]);
    assert!(s1.is_some(), "down+right assigned DEX ({s1:?})");

    // Assign the remaining scores (hjkl works the same as arrows)
    // and advance into the first starting-choices step.
    cx.simulate_keystrokes(
        window.into(),
        // STR was cleared by the backspace above: re-assign DEX's
        // neighbors, walk back up, and fill STR last.
        "l h down l down l down l down l up up up up up l enter",
    );
    cx.run_until_parked();
    let step = wiz.read_with(cx, |w, _| w.step());
    assert_eq!(step, Step::Choice(0), "entered the first choice step");

    // Enter with nothing selected must NOT advance (the confusing
    // live case: no feedback about why enter did nothing).
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.step()),
        Step::Choice(0),
        "insufficient selection holds the step"
    );
    // j moves the candidate cursor, space toggles, enter advances.
    cx.simulate_keystrokes(window.into(), "j space");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.sel), 1, "j moved the selection");
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Choice(1));
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.choices[0].clone()),
        vec![1],
        "space toggled candidate 1"
    );

    // Remaining equipment prompts (1 each), then the skill choice
    // (2 of 5).
    cx.simulate_keystrokes(window.into(), "space enter space enter");
    cx.run_until_parked();
    // Skill choice: Acolyte already grants Insight and Religion,
    // so those rows are crossed off and refuse to toggle.
    cx.simulate_keystrokes(window.into(), "j j space");
    cx.run_until_parked();
    assert!(
        wiz.read_with(cx, |w, _| w.draft.choices[3].is_empty()),
        "background-granted Insight must not be pickable"
    );
    cx.simulate_keystrokes(window.into(), "k k space j space enter");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.choices[3].clone()),
        vec![0, 1],
        "Arcana + History picked instead"
    );
    // The acolyte's holy-symbol choice (background equipment
    // prompt, slot 4): take the amulet.
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Choice(4));
    cx.simulate_keystrokes(window.into(), "space enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_none()),
        "the spells step opens on the slot overview, picker closed"
    );

    // Enter on the highlighted (first empty) slot opens the picker;
    // each pick auto-advances to the next empty slot.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_some()),
        "enter on an empty slot opened its picker"
    );
    cx.simulate_keystrokes(window.into(), "f i r e enter l i g h t enter m a g e enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.draft.cantrips.len()), 3);
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_some()),
        "auto-advance carried into the 1st-level slots"
    );

    // Spellbook slots (six 1st-level spells) finish the chain.
    cx.simulate_keystrokes(
        window.into(),
        "m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter",
    );
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.draft.known.len()), 6);
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_none()),
        "the chain returns to the overview when no slot is empty"
    );
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);

    // Enter on a full overview continues; Confirm creates.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Confirm);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let gone = root.read_with(cx, |r, _| r.wizard().is_none());
    assert!(gone, "wizard closed after confirm");
}

/// Shared prefix: open the wizard and walk to the spells step
/// (wizard class: 3 cantrip slots + six 1st-level slots, overview
/// showing, picker closed).
fn wizard_to_spells(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::WindowHandle<crate::root::RootView>,
    gpui::Entity<crate::root::RootView>,
    gpui::Entity<WizardView>,
) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "T e s t enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "e l f enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter"); // first elf subrace
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter"); // fixed racial bonuses
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "w i z enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "a c o enter");
    cx.run_until_parked();
    // Scores: assign the whole array quickly (right cycles a value in).
    cx.simulate_keystrokes(
        window.into(),
        "right down right down right down right down right down right enter",
    );
    cx.run_until_parked();
    // Class option prompts: space toggles, enter advances (the
    // wizard's skill prompt wants two toggles). The acolyte adds a
    // final holy-symbol equipment prompt.
    cx.simulate_keystrokes(
        window.into(),
        "space enter space enter space enter space j space enter space enter",
    );
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("wizard open");
    (window, root, wiz)
}

#[gpui::test]
fn walking_back_into_the_spells_step_edits_slots_never_overfills(cx: &mut gpui::TestAppContext) {
    let (window, _root, wiz) = wizard_to_spells(cx);
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_none()),
        "the step defaults to the closed-picker overview"
    );
    // Fill every slot through the auto-advancing chain.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "f i r e enter l i g h t enter m a g e enter m a g i c enter s h i e l d enter d e t e c t enter b u r n i n g enter c h a r m enter f e a t h e r enter",
    );
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.draft.cantrips.len()), 3);
    assert_eq!(wiz.read_with(cx, |w, _| w.draft.known.len()), 6);
    // Enter on the full overview advances to Confirm; [ walks back
    // into the overview (cursor lands on slot 1).
    cx.simulate_keystrokes(window.into(), "enter [");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
    assert_eq!(wiz.read_with(cx, |w, _| w.sel), 0);
    // Space on a FILLED slot re-picks it: the old bug appended a
    // 4th cantrip and locked confirm (cantrips (4/3)). Now the
    // slot is replaced and the count stays exact. (Enter on a full
    // overview advances instead — space is the edit key.)
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert!(wiz.read_with(cx, |w, _| w.picker.is_some()));
    cx.simulate_keystrokes(window.into(), "p r e s t enter");
    cx.run_until_parked();
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.cantrips.len()),
        3,
        "the cantrip count stayed at the prompt's need"
    );
    assert!(
        wiz.read_with(cx, |w, _| w
            .draft
            .cantrips
            .iter()
            .any(|i| i == "prestidigitation")),
        "slot 1 was replaced with the new pick"
    );
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_none()),
        "an edit returns to the overview"
    );
    // Confirm still creates.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Confirm);
}

#[gpui::test]
fn the_slot_overview_chains_pickers_and_esc_returns_to_it(cx: &mut gpui::TestAppContext) {
    let (window, _root, wiz) = wizard_to_spells(cx);
    // Enter opens slot 1's picker; one pick auto-advances to slot 2.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_some()),
        "slot 1 picker open"
    );
    cx.simulate_keystrokes(window.into(), "f i r e enter");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.draft.cantrips.len()), 1);
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_some()),
        "the picker advanced to the next empty slot"
    );
    assert_eq!(
        wiz.read_with(cx, |w, _| w.sel),
        1,
        "cursor followed the chain"
    );
    // Esc at any point returns to the overview with the counts.
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_none()),
        "esc closed the picker"
    );
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.cantrips.len()),
        1,
        "the pick stuck"
    );
    // Enter reopens on the highlighted (still-empty) slot.
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_some()),
        "enter reopened the picker"
    );
}

#[gpui::test]
fn the_spell_slot_list_scrolls_in_a_short_window(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    // 9 wizard slots + 2 group headers cannot fit 160px of rows.
    let window = cx.open_window(gpui::size(gpui::px(900.), gpui::px(240.)), |_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "T enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "e l f enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "w i z enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "a c o enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "right down right down right down right down right down right enter",
    );
    cx.run_until_parked();
    cx.simulate_keystrokes(
        window.into(),
        "space enter space enter space enter space j space enter space enter",
    );
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("wizard open");
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Spells);
    // Walk the cursor to the last slot: the viewport must follow.
    cx.simulate_keystrokes(window.into(), "j j j j j j j j");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.sel), 8, "cursor reached slot 9");
    assert!(
        wiz.read_with(cx, |w, _| w.scroll_offset_y()) < 0.,
        "the slot list scrolled to keep the selection in view"
    );
}

#[gpui::test]
fn escape_on_the_name_step_cancels_the_wizard(cx: &mut gpui::TestAppContext) {
    // Live complaint: esc did nothing on the first step — the name
    // field's FieldCancel swallowed it. The field IS the step, so
    // escape must leave the wizard.
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    assert!(
        root.read_with(cx, |r, _| r.wizard().is_none()),
        "escape on the name step cancelled the wizard"
    );
}

#[gpui::test]
fn escape_cancels_the_wizard_from_a_spell_step(cx: &mut gpui::TestAppContext) {
    let (window, root, wiz) = wizard_to_spells(cx);
    assert_eq!(
        wiz.read_with(cx, |w, _| w.step()),
        Step::Spells,
        "prefix reached the spells overview"
    );
    // Overview (picker closed): esc cancels the wizard outright.
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    assert!(
        root.read_with(cx, |r, _| r.wizard().is_none()),
        "second escape cancelled the wizard"
    );
}

/// Live bug (2026-11-24): after closing the wizard early the keyboard
/// was dead until a mouse click. gpui clears window focus when the
/// focused entity is dropped, so the root must reclaim it before the
/// wizard is released. As a workshop TAB, esc discards the draft and
/// the tab falls back to its empty state; the keyboard must still
/// reach the other tabs from there.
#[gpui::test]
fn discarding_the_draft_keeps_the_keyboard_alive(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    // Name step: escape is the field's cancel, not the wizard's.
    // Walk to the race step (picker open), then escape closes the
    // picker, escape cancels the wizard.
    cx.simulate_keystrokes(window.into(), "T enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "escape escape");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    assert!(
        root.read_with(cx, |r, _| r.wizard().is_none()),
        "the draft was discarded"
    );
    assert_eq!(
        root.read_with(cx, |r, _| r.mode()),
        crate::root::Mode::Workshop,
        "the workshop tab stays open (empty state)"
    );
    // The keyboard must work with no mouse click: ctrl-1 switches
    // to the sheet, `]` advances its section.
    cx.simulate_keystrokes(window.into(), "ctrl-1 ]");
    cx.run_until_parked();
    let sheet = root
        .read_with(cx, |r, _| r.sheet_view().cloned())
        .expect("sheet view built by the tab switch");
    assert_ne!(
        sheet.read_with(cx, |s, _| s.section()),
        crate::sheet_view::Section::Basic,
        "`]` reached the sheet after the draft was discarded"
    );
}

/// Live bug (2026-12-04): the wizard was a render-hijack over every
/// tab, so switching to Wiki/Dungeon while it was open focused a
/// view that was not in the tree — the keyboard died and could not
/// even switch tabs back. As a pane the wizard follows the tab
/// system: leaving keeps the draft, re-entry refocuses it, and the
/// keyboard works everywhere in between.
#[gpui::test]
fn leaving_the_workshop_tab_keeps_the_draft_and_the_keyboard(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    assert_eq!(
        root.read_with(cx, |r, _| r.mode()),
        crate::root::Mode::Workshop,
        "ctrl-shift-n lands in the workshop tab"
    );
    // Start a draft (name committed), then roam: wiki, back to
    // workshop. The race picker is open; esc closes it first.
    cx.simulate_keystrokes(window.into(), "T enter escape");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "ctrl-3");
    cx.run_until_parked();
    assert_eq!(root.read_with(cx, |r, _| r.mode()), crate::root::Mode::Wiki);
    // The keyboard survived the switch: ctrl-4 returns to the tab.
    cx.simulate_keystrokes(window.into(), "ctrl-4");
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.mode()),
        crate::root::Mode::Workshop
    );
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("the draft survived the tab switch");
    assert_eq!(
        wiz.read_with(cx, |w, _| w.draft.name.clone()),
        "T",
        "the draft survived unrendered"
    );
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Race);
    // Re-entry handed the wizard the keyboard: enter reopens the
    // race picker (no mouse click).
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(
        wiz.read_with(cx, |w, _| w.picker.is_some()),
        "the wizard has the keyboard again after re-entry"
    );
}

/// Scroll ruling (2026-11-24): wizard row lists scroll in short
/// windows and j/k keep the selection in view, like the sheet.
#[gpui::test]
fn the_wizard_row_list_scrolls_in_a_short_window(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(wizard_keys());
        Autosave::init(cx);
    });
    let window = cx.open_window(gpui::size(gpui::px(900.), gpui::px(160.)), |_, cx| {
        crate::root::RootView::new(
            cx,
            Session::default(),
            None,
            Some(test_corpus()),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "T enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "e l f enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter"); // first elf subrace
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter"); // fixed racial bonuses
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "w i z enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "a c o enter");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    let wiz = root
        .read_with(cx, |r, _| r.wizard().cloned())
        .expect("wizard open");
    assert_eq!(wiz.read_with(cx, |w, _| w.step()), Step::Scores);
    cx.simulate_keystrokes(window.into(), "j j j j j");
    cx.run_until_parked();
    assert_eq!(wiz.read_with(cx, |w, _| w.sel), 5);
    assert!(
        wiz.read_with(cx, |w, _| w.scroll_offset_y()) < 0.,
        "the score rows scrolled to keep the selection in view"
    );
}
