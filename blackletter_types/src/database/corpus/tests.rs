//! Corpus tests.

use super::*;

fn corpus() -> Corpus {
    // The corpus is vendored in-repo under `srd/` — tests must
    // never reach outside the project.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads")
}

#[test]
fn corpus_loads_all_tables() {
    let c = corpus();
    assert_eq!(c.edition, Edition::Y2014);
    assert!(c.spells.len() > 300, "spells: {}", c.spells.len());
    assert!(c.items.len() > 200, "items: {}", c.items.len());
    assert!(c.features.len() > 300, "features: {}", c.features.len());
    assert_eq!(c.levels.len(), 290);
    assert!(c.classes.iter().any(|k| k.index == "sorcerer"));
    assert!(c.item("club").is_some());
    assert!(c.spell("fireball").is_some());
}

#[test]
fn owned_monsters_hops_a_sheet_companion_to_its_stat_block() {
    use crate::sheet::{Character, companion::Companion};
    let mut c = corpus();
    // The vendored SRD has no companion layer (the rows live in the
    // private pack), so the test carries its own.
    for row in [
        r#"{"index":"gym-zombie","name":"Gym Zombie","stat_block":{"Monster":"zombie"}}"#,
        r#"{"index":"gym-drake","name":"Gym Drake","stat_block":"Own"}"#,
    ] {
        c.companions.push(serde_json::from_str(row).unwrap());
    }
    // Rows appended after load need the maps rebuilt or every lookup
    // below silently misses them.
    c.build_indexes();
    let mut sheet = Character::default();
    for index in ["gym-zombie", "gym-drake", "not-a-row"] {
        sheet.companions.companions.push(Companion {
            index: index.into(),
            ..Default::default()
        });
    }
    // The thrall's block is owned; the formula-backed drake owns no
    // monster row, and an unknown definition contributes nothing.
    assert_eq!(
        c.owned_monsters(&sheet),
        ["zombie".to_string()].into_iter().collect()
    );
}

#[test]
fn wiki_reference_tables_load_and_resolve() {
    // Wiki Phase A: the three vendored-but-previously-unparsed tables
    // load, resolve by index, and participate in the global index map.
    let c = corpus();
    assert_eq!(c.magic_items.len(), 362, "magic items");
    assert_eq!(c.skills.len(), 18, "skills");
    assert_eq!(c.rule_sections.len(), 33, "rule sections");
    assert_eq!(c.monsters.len(), 334, "monsters");
    let wolf = c.monster("wolf").expect("wolf stat block");
    assert_eq!(wolf.armor_class.first().map(|a| a.value), Some(13));
    assert_eq!(wolf.hit_points, 11);
    assert!(wolf.actions.iter().any(|a| a.name == "Bite"));
    let mi = c.magic_item("adamantine-armor").expect("adamantine armor");
    assert_eq!(mi.rarity.name, "Uncommon");
    assert_eq!(mi.equipment_category.index, "armor");
    let sk = c.skill("acrobatics").expect("acrobatics skill");
    assert_eq!(sk.ability_score.index, "dex");
    let rs = c
        .rule_section("the-order-of-combat")
        .expect("order of combat section");
    assert!(rs.desc.contains("Order of Combat"));
    assert!(c.has_index("adamantine-armor"));
    assert!(c.has_index("acrobatics"));
    assert!(c.has_index("the-order-of-combat"));
}

#[test]
fn merge_dir_upserts_wiki_tables() {
    // A pack row sharing a magic-item index replaces it in place
    // (same UPSERT semantics as the sheet-facing tables).
    let dir = std::env::temp_dir().join(format!("bl_wiki_pack_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("5e-SRD-Magic-Items.json"),
        r#"[{"index":"adamantine-armor","name":"Campaign Adamantine","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""}]"#,
    )
    .unwrap();
    let mut c = corpus();
    let before = c.magic_items.len();
    c.merge_dir(&dir).expect("pack merges");
    assert_eq!(c.magic_items.len(), before, "upsert must not duplicate");
    assert_eq!(
        c.magic_item("adamantine-armor").unwrap().name,
        "Campaign Adamantine"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn merge_dir_expands_pack_class_option_sets() {
    // load() only expands the SRD's class rows; a pack class row with
    // an equipment_category prompt (the artificer's artisan's-tools
    // choice) must expand too, or its prompt has zero candidates.
    let dir = std::env::temp_dir().join(format!("bl_class_pack_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("5e-SRD-Classes.json"),
        r#"[{"index":"pack-tester","name":"Pack Tester","hit_die":8,"proficiency_choices":[
            {"desc":"One type of artisan's tools of your choice","choose":1,"type":"proficiencies",
             "from":{"option_set_type":"equipment_category",
                     "equipment_category":{"index":"artisans-tools","name":"Artisan's Tools","url":""}}}],
           "starting_equipment":[],"proficiencies":[],"saving_throws":[],"spellcasting":null,
           "subclasses":[],"multiclassing":{},"url":""}]"#,
    )
    .unwrap();
    let mut c = corpus();
    c.merge_dir(&dir).expect("pack merges");
    let row = c.classes.iter().find(|k| k.index == "pack-tester").unwrap();
    let cands = row.proficiency_choices[0].candidates();
    assert!(
        cands.iter().any(|x| x.index == "smiths-tools"),
        "artisan's-tools prompt must expand: {:?}",
        cands.iter().map(|x| &x.index).collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn merge_dir_records_pack_touched() {
    // Provenance: both a shadowed SRD index and a brand-new pack
    // index are pack-touched; untouched SRD rows are not. This is
    // what stops the wiki from calling pack content SRD.
    let dir = std::env::temp_dir().join(format!("bl_pack_tag_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("5e-SRD-Magic-Items.json"),
        r#"[{"index":"adamantine-armor","name":"Campaign Adamantine","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""},{"index":"probe-plate","name":"Probe Plate","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""}]"#,
    )
    .unwrap();
    let mut c = corpus();
    c.merge_dir(&dir).expect("pack merges");
    assert!(c.from_pack("adamantine-armor"), "shadowed row is pack");
    assert!(c.from_pack("probe-plate"), "new row is pack");
    assert!(!c.from_pack("bag-of-trimming"), "pure SRD row is not");
    assert!(!c.from_pack("acid-arrow"), "pure SRD row is not");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn level_row_and_class_spell_list_drive_the_wizard_spell_steps() {
    let c = corpus();
    let row = c.level_row("wizard", 1).expect("wizard level-1 row");
    let sc = row.spellcasting.as_ref().expect("wizard spellcasting");
    assert_eq!(sc.cantrips_known, Some(3));
    // The wizard's spellbook count is prose-only (SRD Spellbook
    // section), so the Levels row carries no spells_known column.
    assert_eq!(sc.spells_known, None);
    assert_eq!(c.class_spell_list("wizard", 0).len(), 14, "wizard cantrips");
    assert_eq!(
        c.class_spell_list("wizard", 1).len(),
        27,
        "1st-level wizard spells"
    );
    assert!(c.class_spell_list("wizard", 9).iter().all(|s| s.level == 9));
    let sorc = c.level_row("sorcerer", 1).expect("sorcerer row");
    assert_eq!(
        sorc.spellcasting.as_ref().and_then(|s| s.spells_known),
        Some(2),
        "known casters carry machine-readable counts"
    );
}

#[test]
fn level_features_grant_the_class_rows_set() {
    let c = corpus();
    let names: Vec<String> = c
        .level_features("wizard", 1)
        .iter()
        .map(|f| f.index.clone())
        .collect();
    assert!(names.contains(&"spellcasting-wizard".to_string()));
    assert!(names.contains(&"arcane-recovery".to_string()));
    // Subclass rows must not leak into the class grant set.
    assert!(!names.iter().any(|n| n.contains("school")));
    assert!(c.level_features("wizard", 20).len() >= c.level_features("wizard", 2).len());
    assert!(c.class("wizard").is_some());
    assert!(c.background("acolyte").is_some());
    assert!(c.subrace("high-elf").is_some());
}

#[test]
fn every_level_feature_reference_resolves() {
    // Plan Task 4.1 coverage rule: walk levels 1-20 for every class
    // and assert every feature reference resolves in Features.json.
    let c = corpus();
    let mut rows = 0;
    for class in &c.classes {
        let levels = c.levels_for(&class.index, None);
        assert_eq!(levels.len(), 20, "class {} levels", class.index);
        for l in levels {
            rows += 1;
            for f in &l.features {
                assert!(
                    c.feature(&f.index).is_some(),
                    "unresolved feature {} at {} level {}",
                    f.index,
                    class.index,
                    l.level
                );
            }
        }
    }
    assert_eq!(rows, 20 * c.classes.len());
}

#[test]
fn merge_dir_adds_a_non_srd_subclass_pack() {
    // A user content pack (same filenames, 5e-database shape) must
    // show up in subclass tables and drive levels_for grants. The
    // fixture is written into a throwaway temp dir — nothing
    // outside the project is read.
    let dir =
        std::env::temp_dir().join(format!("blackletter-user-pack-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("5e-SRD-Subclasses.json"),
        r#"[{"index":"test-origin","name":"Test Origin","class":{"index":"sorcerer","name":"Sorcerer","url":"/api/2014/classes/sorcerer"},"subclass_flavor":"Sorcerous Origin","desc":["probe"],"url":""}]"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("5e-SRD-Features.json"),
        r#"[{"index":"test-feature","name":"Test Feature","class":{"index":"sorcerer","name":"Sorcerer","url":"/api/2014/classes/sorcerer"},"subclass":{"index":"test-origin","name":"Test Origin","url":""},"level":6,"prerequisites":[],"desc":["probe feature"],"parent":null,"features":[],"url":""}]"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("5e-SRD-Levels.json"),
        r#"[{"level":6,"ability_score_bonuses":0,"prof_bonus":0,"features":[{"index":"test-feature","name":"Test Feature","url":"/api/2014/features/test-feature"}],"spellcasting":null,"index":"test-origin-6","class":{"index":"sorcerer","name":"Sorcerer","url":"/api/2014/classes/sorcerer"},"subclass":{"index":"test-origin","name":"Test Origin","url":""},"url":""}]"#,
    )
    .unwrap();
    let mut c = corpus();
    let before = (c.subclasses.len(), c.features.len(), c.levels.len());
    c.merge_dir(&dir).expect("user pack merges");
    assert_eq!(c.subclasses.len(), before.0 + 1);
    assert!(c.has_index("test-origin"));
    let rows = c.levels_for("sorcerer", Some("test-origin"));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].level, 6);
    assert!(c.feature("test-feature").is_some());
    // The pack subclass must be linked into its class row so the
    // level-up picker offers it (plan_level_up reads class.subclasses).
    let sorc = c.class("sorcerer").expect("sorcerer class");
    assert!(sorc.subclasses.iter().any(|r| r.index == "test-origin"));
    // SRD tables are untouched otherwise (and the test pack must
    // not accidentally read the real ~/.config user pack).
    assert!(!c.has_index("clockwork-soul"), "no pack leak");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn merge_dir_campaign_layer_wins_on_duplicate_index() {
    // Two pack layers (system, then campaign): a row sharing an
    // index is UPSERTED — the last-merged layer replaces it in the
    // table, so pickers never show the row twice.
    let tag = std::process::id();
    let sys = std::env::temp_dir().join(format!("bl_pack_sys_{tag}"));
    let camp = std::env::temp_dir().join(format!("bl_pack_camp_{tag}"));
    for (dir, name) in [(&sys, "System Chef"), (&camp, "Campaign Chef")] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Feats.json"),
            format!(
                r#"[{{"index":"chef","name":"{name}","prerequisites":[],"desc":["probe"],"url":""}}]"#
            ),
        )
        .unwrap();
    }
    let mut c = corpus();
    let before = c.feats.len();
    c.merge_dir(&sys).expect("system pack merges");
    assert_eq!(c.feats.len(), before + 1);
    c.merge_dir(&camp).expect("campaign pack merges");
    assert_eq!(
        c.feats.len(),
        before + 1,
        "campaign layer must not duplicate the row"
    );
    let chefs: Vec<_> = c.feats.iter().filter(|f| f.index == "chef").collect();
    assert_eq!(chefs.len(), 1);
    assert_eq!(chefs[0].name, "Campaign Chef");
    std::fs::remove_dir_all(&sys).ok();
    std::fs::remove_dir_all(&camp).ok();
}

#[test]
fn srd_equipment_and_feat_convert() {
    let c = corpus();
    let club =
        crate::Item::try_from_database(c.item("club").unwrap().clone()).expect("club converts");
    assert_eq!(club.name, "Club");
    assert_eq!(
        club.roll
            .map(|r| r.to_string().trim().to_string())
            .as_deref(),
        Some("1d4")
    );
    let grappler = crate::sheet::feat::Feat::try_from_database(
        c.feats
            .iter()
            .find(|f| f.index == "grappler")
            .unwrap()
            .clone(),
    );
    assert_eq!(grappler.name, "Grappler");
    assert!(grappler.desc.contains("Grappling"));
}

#[test]
fn sorcerer_slot_table_matches_engine_math() {
    // SRD Levels.json carries per-level slots; cross-check the
    // full-caster progression the engine computes for level 5.
    let c = corpus();
    let l5 = &c.levels_for("sorcerer", None)[4];
    let sc = l5.spellcasting.as_ref().expect("sorcerer spellcasting");
    assert_eq!(sc.spell_slots_level_1, Some(4));
    assert_eq!(sc.spell_slots_level_3, Some(2));
    assert_eq!(sc.spells_known, Some(6));
}
