//! Monster workshop tests.

use super::*;
use gpui::TestAppContext;

fn corpus() -> Arc<Corpus> {
    Arc::new(Corpus::load_vendored().expect("vendored SRD"))
}

fn view(cx: &mut TestAppContext) -> gpui::WindowHandle<MonsterWorkshopView> {
    cx.update(|cx| {
        cx.bind_keys(monster_workshop_keys());
        cx.bind_keys(crate::picker::picker_keys());
    });
    let window = cx.add_window({
        let corpus = corpus();
        move |_, cx| MonsterWorkshopView::new(corpus.clone(), cx)
    });
    let entity = window.root(cx).unwrap();
    window.update(cx, |v, _, _| v.set_entity(entity)).unwrap();
    // Drafts go to a per-test temp file, never the real config dir.
    let drafts = std::env::temp_dir().join(format!(
        "blackletter-drafts-{}-{}",
        std::process::id(),
        std::thread::current()
            .name()
            .unwrap_or("test")
            .rsplit("::")
            .next()
            .unwrap_or("test")
    ));
    let _ = std::fs::remove_file(&drafts);
    window
        .update(cx, |v, _, _| v.set_drafts_path(drafts))
        .unwrap();
    window
        .update(cx, |v, window, cx| window.focus(&v.focus_handle(cx), cx))
        .unwrap();
    window
}

#[gpui::test]
fn view_starts_with_a_template_and_telemetry(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, _| {
        assert_eq!(v.spec.name, "Brute");
        assert!(v.report.computed_cr > 0.0);
    })
    .unwrap();
}

#[gpui::test]
fn empty_defense_lists_read_none_with_a_ghost_hint(cx: &mut TestAppContext) {
    let view = view(cx);
    // The Brute template starts with no defenses at all: every
    // add row must read "none" (empty) and carry its example
    // format as ghost text, never as the editable value.
    view.update(cx, |v, _, _| {
        let rows = v.rows();
        let add = |label: &str| {
            rows.iter()
                .find(|r| r.label == label)
                .unwrap_or_else(|| panic!("no {label} row"))
        };
        for label in ["+ resist", "+ immune", "+ vuln", "+ cond-imm", "+ save"] {
            let row = add(label);
            assert!(row.hint, "{label} is an add row");
            assert!(row.empty, "{label} reads none on an empty list");
            assert!(!row.ghost.is_empty(), "{label} carries a ghost hint");
            assert!(row.value.is_empty(), "{label} value stays out of the field");
        }
        // A filled list clears the "none".
        v.spec.defenses.resistances.push(
            blackletter_types::workshop::monster::DamageDefense::Type(DamageType::Poison),
        );
        let row = v
            .rows()
            .into_iter()
            .find(|r| r.label == "+ resist")
            .unwrap();
        assert!(!row.empty, "a non-empty list does not read none");
    })
    .unwrap();
}

#[gpui::test]
fn editing_hp_moves_the_computed_cr(cx: &mut TestAppContext) {
    let view = view(cx);
    let before = view.read_with(cx, |v, _| v.report.computed_cr).unwrap();
    view.update(cx, |v, _, cx| {
        assert!(v.apply_edit(&EditTarget::HpDice, "20d10+60", cx));
    })
    .unwrap();
    let after = view.read_with(cx, |v, _| v.report.computed_cr).unwrap();
    // The blend halves the defensive log move; ~1 CR is the right
    // order for quadrupling HP, and it must be clearly positive.
    assert!(after > before + 0.5, "{before} -> {after}");
}

#[gpui::test]
fn a_bad_edit_is_refused_and_leaves_the_spec_alone(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        assert!(!v.apply_edit(&EditTarget::HpDice, "tough hide", cx));
        assert_eq!(dice_text(&v.spec.hp_dice), "10d10+30");
    })
    .unwrap();
}

#[gpui::test]
fn cloning_an_srd_row_loads_the_imported_spec(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        v.apply_clone("aboleth", cx);
        assert_eq!(v.spec.name, "Aboleth");
        assert_eq!(v.spec.target_cr, 10.0);
    })
    .unwrap();
}

#[gpui::test]
fn export_writes_a_row_the_corpus_type_parses(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("blackletter-export-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        v.set_campaign_root(Some(dir.clone()));
        assert!(v.apply_edit(&EditTarget::Name, "Test Golem", cx));
        v.export(cx);
    })
    .unwrap();
    let path = dir.join("corpus/5e-SRD-Monsters.json");
    let text = std::fs::read_to_string(&path).expect("exported file");
    let rows: Vec<blackletter_types::database::monster::DatabaseMonster> =
        serde_json::from_str(&text).expect("rows parse as the corpus type");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Test Golem");
    // The exported row must survive the importer round-trip.
    let spec = spec_from_monster(&rows[0]);
    assert_eq!(spec.name, "Test Golem");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn templates_are_all_legal_and_grade_differently(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        let mut crs = Vec::new();
        for name in ["Brute", "Skirmisher", "Controller", "Boss"] {
            v.load_spec(template(name, |_| false), cx);
            crs.push(v.report.computed_cr);
        }
        // Each template grades differently (they are different
        // blocks, not one block renamed).
        assert!(crs.windows(2).all(|w| w[0] != w[1]), "{crs:?}");
    })
    .unwrap();
}

#[gpui::test]
fn switching_templates_preserves_modified_blocks_and_names_duplicates(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        // Modify the open Brute, then switch to a second Brute.
        assert!(v.apply_edit(&EditTarget::Ac, "19", cx));
        let second = v.new_template("Brute");
        assert_eq!(second.name, "Brute 2", "duplicate names get a number");
        v.load_spec(second, cx);
        assert_eq!(v.drafts().len(), 1);
        assert_eq!(v.drafts()[0].ac, 19, "the modified block is pending");
        // An UNMODIFIED switch drops nothing.
        let third = v.new_template("Brute");
        assert_eq!(third.name, "Brute 3");
        v.load_spec(third, cx);
        assert_eq!(v.drafts().len(), 1);
    })
    .unwrap();
}

#[gpui::test]
fn skill_proficiencies_round_trip_through_the_editor(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        v.apply_skill_choice("Perception", cx);
        assert_eq!(
            v.spec.defenses.skill_proficiencies,
            vec!["Perception".to_string()]
        );
        // The exported row carries the SRD proficiency shape.
        let row = workshop_export_row(v.spec());
        let profs = row["proficiencies"].as_array().unwrap();
        assert!(
            profs
                .iter()
                .any(|p| p["proficiency"]["index"] == "skill-perception")
        );
    })
    .unwrap();
}

#[gpui::test]
fn h_l_walk_ability_cells_and_edit_them_in_one_flow(cx: &mut TestAppContext) {
    let view = view(cx);
    // Position the cursor on the abilities row.
    view.update(cx, |v, _, _| {
        v.sel = v
            .rows()
            .iter()
            .position(|r| !r.ability_cells.is_empty())
            .unwrap();
    })
    .unwrap();
    // Dispatch h/l as ACTIONS through the focused window: this
    // exercises the keybinding -> on_action wiring, not just the
    // method (a missing handler fails here, as it did once).
    view.update(cx, |_, window, cx| {
        window.dispatch_action(Box::new(MonsterCellRight), cx);
    })
    .unwrap();
    view.update(cx, |v, _, _| assert_eq!(v.cell_sel, 1))
        .unwrap();
    // enter opens THAT cell's field with only the number.
    view.update(cx, |_, window, cx| {
        window.dispatch_action(Box::new(FieldSubmit), cx);
    })
    .unwrap();
    view.update(cx, |v, _, _| {
        assert_eq!(v.field.text(), v.spec().abilities.dex.base.to_string());
    })
    .unwrap();
    // Type a new score, then l: the edit commits and the NEXT
    // cell opens in one keystroke.
    view.update(cx, |v, _, cx| {
        v.field_mut().select_all();
        v.field_mut().insert("17");
        cx.notify();
    })
    .unwrap();
    view.update(cx, |_, window, cx| {
        window.dispatch_action(Box::new(MonsterCellRight), cx);
    })
    .unwrap();
    view.update(cx, |v, _, _| {
        assert_eq!(v.spec().abilities.dex.base, 17, "the edit committed");
        assert_eq!(v.cell_sel, 2);
        assert_eq!(v.field.text(), "14");
    })
    .unwrap();
    view.update(cx, |_, window, cx| {
        window.dispatch_action(Box::new(MonsterCellLeft), cx);
    })
    .unwrap();
    view.update(cx, |v, _, cx| {
        assert_eq!(v.cell_sel, 1);
        v.commit_edit(cx);
        assert_eq!(v.spec().abilities.dex.base, 17);
    })
    .unwrap();
}

#[gpui::test]
fn ability_cells_edit_one_score_at_a_time(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        // Each cell parses ONLY its number (the name and modifier
        // are ghost text, never part of the field).
        assert!(v.apply_edit(&EditTarget::Ability(0), "16", cx));
        assert_eq!(v.spec().abilities.str.base, 16);
        assert!(v.apply_edit(&EditTarget::Ability(5), "8", cx));
        assert_eq!(v.spec().abilities.cha.base, 8);
        // Ghost text or junk in the field is refused.
        assert!(!v.apply_edit(&EditTarget::Ability(0), "str 16 +3", cx));
        assert!(!v.apply_edit(&EditTarget::Ability(0), "42", cx));
        // The speeds row re-reads every mode; unlisted modes clear.
        assert!(v.apply_edit(&EditTarget::SpeedsRow, "walk 30 fly 60", cx));
        assert_eq!(v.spec().speeds.fly, Some(60));
        assert_eq!(v.spec().speeds.climb, None);
        assert!(!v.apply_edit(&EditTarget::SpeedsRow, "walk thirty", cx));
    })
    .unwrap();
}

#[gpui::test]
fn hp_display_rounds_instead_of_truncating(cx: &mut TestAppContext) {
    assert_eq!(hp_display(27.5), "28");
    assert_eq!(hp_display(27.4), "27");
}

#[gpui::test]
fn fmt_cr_caps_at_one_decimal(cx: &mut TestAppContext) {
    assert_eq!(fmt_cr(1.0551223), "1.1");
    assert_eq!(fmt_cr(3.0), "3");
    assert_eq!(fmt_cr(0.125), "0.1");
}

#[gpui::test]
fn trait_picker_choice_adds_a_priced_trait(cx: &mut TestAppContext) {
    let view = view(cx);
    view.update(cx, |v, _, cx| {
        let before = v.spec.traits.len();
        v.apply_trait_choice("Pack Tactics", cx);
        assert_eq!(v.spec.traits.len(), before + 1);
        assert!(
            v.spec
                .traits
                .last()
                .unwrap()
                .effects
                .iter()
                .any(|e| matches!(e, TraitEffect::AdvantageOnAttacks))
        );
    })
    .unwrap();
}
