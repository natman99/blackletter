//! MCP server tests.

use super::*;

fn tools() -> RulesTools {
    RulesTools::new(&[], &[], None, None, None, None).expect("the vendored SRD loads")
}

#[test]
fn campaign_tools_are_listed_and_polite_without_a_vault() {
    let names: Vec<String> = RulesTools::tool_router()
        .list_all()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(names.iter().any(|n| n == "campaign_query"), "{names:?}");
    assert!(names.iter().any(|n| n == "campaign_show"), "{names:?}");
    let t = tools();
    assert_eq!(
        t.campaign_query_value("wash").unwrap()["campaign"],
        "no vault configured"
    );
    assert_eq!(
        t.campaign_show_value("Endara/Wash.md").unwrap()["campaign"],
        "no vault configured"
    );
}

fn wizard_spec(level: u64) -> Value {
    let mut known: Vec<String> = [
        "magic-missile",
        "shield",
        "detect-magic",
        "burning-hands",
        "charm-person",
        "feather-fall",
    ]
    .map(String::from)
    .to_vec();
    let mut cantrips: Vec<String> = ["fire-bolt", "light", "mage-hand"]
        .map(String::from)
        .to_vec();
    let mut progression = json!({"levels": []});
    if level >= 5 {
        known.extend(
            [
                "acid-arrow",
                "alarm",
                "blur",
                "find-familiar",
                "invisibility",
                "levitate",
                "expeditious-retreat",
                "mirror-image",
                "misty-step",
                "web",
            ]
            .map(String::from),
        );
        cantrips.push("mending".to_string());
        progression = json!({"levels": [{"level": 4, "asi": {"int": 2}}]});
    }
    json!({
        "name": "Testey",
        "race": "elf",
        "subrace": "high-elf",
        "classes": [{"class": "wizard", "levels": level, "subclass": "evocation"}],
        "background": "acolyte",
        "scores": {"str": 8, "dex": 14, "con": 15, "int": 16, "wis": 12, "cha": 10},
        "choices": {
            "skills": ["arcana", "history"],
            "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
        },
        "spells": {"cantrips": cantrips, "known": known},
        "progression": progression
    })
}

#[test]
fn workshop_build_carries_its_spec_and_diffs_cleanly() {
    let t = tools();
    let a = t.build_character_value(&wizard_spec(1), Some(7)).unwrap();
    assert_eq!(a["name"], "Testey");
    assert!(a["spec"].is_object(), "the sheet carries its recipe");
    let b = t.build_character_value(&wizard_spec(5), Some(7)).unwrap();
    let d = t.diff_sheets_value(&a, &b).unwrap();
    let rows = d.as_array().unwrap();
    assert!(rows.iter().any(|r| r["field"] == "level"), "{d}");
    // Reconstructing a spec-less sheet reproduces the build.
    let mut bare = a.clone();
    bare["spec"] = json!(null);
    let c: Character = serde_json::from_value(bare).unwrap();
    let rec =
        blackletter_types::build::execute::spec_from_sheet(&t.corpus, &c).expect("reconstructable");
    let a2 = t
        .build_character_value(&serde_json::to_value(&rec).unwrap(), Some(7))
        .unwrap();
    let d2 = t.diff_sheets_value(&a, &a2).unwrap();
    assert!(d2.as_array().unwrap().is_empty(), "rebuild matches: {d2}");
}

#[test]
fn save_character_guards_existing_paths_and_malformed_json() {
    let t = tools();
    let dir = std::env::temp_dir().join(format!("bl_mcp_save_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let built = t.build_character_value(&wizard_spec(1), Some(7)).unwrap();
    let path = dir.join("testey.json");
    let saved = t
        .save_character_value(path.to_str().unwrap(), &built, false)
        .unwrap();
    assert_eq!(saved["name"], "Testey");
    // Conflict guard: existing path refused without overwrite:true.
    let e = t
        .save_character_value(path.to_str().unwrap(), &built, false)
        .unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    t.save_character_value(path.to_str().unwrap(), &built, true)
        .expect("explicit overwrite allowed");
    // Malformed JSON never touches disk.
    let bad = dir.join("bad.json");
    assert!(
        t.save_character_value(bad.to_str().unwrap(), &json!({"nope": 1}), false)
            .is_err()
    );
    assert!(!bad.exists(), "re-validated before written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_vtt_log_resource_lists_reads_and_weights_stars() {
    // Plan §Phase 4b-1: --vtt-log unlocks vtt://session/log;
    // without it the server lists nothing (polite, like the
    // vault tools). The read goes through the recap (WAL replay
    // -> ledger text, starred rows leading). Value-level helpers
    // carry the logic (the repo's convention); the trait
    // handlers are thin wrappers over them.
    let dir = std::env::temp_dir().join(format!("bl_mcp_vttlog_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("table-events.db");
    {
        let conn = blackletter_wal::open(&path).unwrap();
        let tok = blackletter_protocol::ids::TokenId::new_v4();
        let dmg = blackletter_wal::append(
            &conn,
            &blackletter_protocol::commands::ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: blackletter_protocol::commands::CommandPayload::ApplySheetDelta {
                    token: tok,
                    delta: blackletter_protocol::deltas::SheetDelta::AdjustHp {
                        amount: -7,
                        temp: 0,
                    },
                },
            },
        )
        .unwrap();
        blackletter_wal::append(
            &conn,
            &blackletter_protocol::commands::ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: blackletter_protocol::commands::CommandPayload::StarEntry { seq: dmg },
            },
        )
        .unwrap();
    }
    let t = RulesTools::new(&[], &[], None, None, None, Some(path.clone()))
        .expect("server with --vtt-log");

    // get_info advertises BOTH capabilities (the macro's builder
    // only knows tools; the override adds resources).
    let info = t.get_info();
    assert!(
        info.capabilities.resources.is_some(),
        "resources advertised"
    );
    assert!(info.capabilities.tools.is_some(), "tools still advertised");

    // The advertised list names the plan's URI.
    let listed = t.vtt_log_resources();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].uri, VTT_LOG_URI);

    // The read: recap text with the ledger line and the star.
    let text = t.vtt_log_recap_value().unwrap();
    assert!(
        text.contains("damage -7"),
        "the ledger line renders: {text}"
    );
    assert!(text.contains('\u{2605}'), "the bookmark leads: {text}");

    // Without --vtt-log: nothing advertised, the read refuses.
    let bare = RulesTools::new(&[], &[], None, None, None, None).unwrap();
    assert!(
        bare.vtt_log_resources().is_empty(),
        "no --vtt-log, no resources"
    );
    let err = bare.vtt_log_recap_value().unwrap_err();
    assert!(err.contains("--vtt-log"), "{err}");

    // A log path that vanished since startup: a clean error, not
    // a panic (the recap's own guard).
    std::fs::remove_dir_all(&dir).ok();
    let err = t.vtt_log_recap_value().unwrap_err();
    assert!(err.contains("no event log"), "{err}");
}

#[test]
fn campaign_query_and_show_answer_from_a_fixture_vault() {
    let dir = std::env::temp_dir().join(format!("bl_mcp_vault_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    blackletter_types::campaign::fixture::create_fixture_vault(&dir).expect("fixture vault");
    let t = RulesTools::new(&[], &[], None, Some(dir.clone()), None, None)
        .expect("server with --vault");
    let v = t.campaign_query_value("wash").unwrap();
    let rows = v["rows"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["path"] == "Endara/Wash.md" && r["kind"] == "character"),
        "{v}"
    );
    let d = t.campaign_show_value("Endara/Wash.md").unwrap();
    assert_eq!(d["path"], "Endara/Wash.md");
    assert!(d["body"].as_str().unwrap().contains("Wash Ranger"), "{d}");
    let e = t.campaign_show_value("Endara/nope.md").unwrap_err();
    assert!(e.contains("nope.md"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A house-rules file in the per-test temp dir.
fn override_file(tag: &str, json: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bl_mcp_overrides_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("house-rules.json");
    std::fs::write(&path, json).unwrap();
    path
}

#[test]
fn wiki_query_answers_ranked_rows() {
    let t = tools();
    let v = t
        .wiki_query_value("kind:spell class:wizard level:1", None)
        .unwrap();
    assert!(v["total"].as_u64().unwrap() >= 5);
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), v["returned"].as_u64().unwrap() as usize);
    assert!(rows.iter().all(|r| r["kind"] == "spell"));
}

#[test]
fn wiki_query_needs_an_attached_sheet_for_its_lenses() {
    // The lens is no longer GUI-only: with `--sheet` attached,
    // `owned:yes` answers headlessly. With no sheet, it says which
    // flag to pass rather than guessing.
    let t = tools();
    let e = t.wiki_query_value("owned:yes", None).unwrap_err();
    assert!(e.contains("--sheet"), "{e}");
}

#[test]
fn wiki_query_names_valid_keys_on_a_bad_filter() {
    let t = tools();
    let e = t.wiki_query_value("colour:red", None).unwrap_err();
    assert!(e.contains("kind:"), "{e}");
}

#[test]
fn wiki_show_returns_detail_and_names_close_candidates() {
    let t = tools();
    let v = t.wiki_query_value("fire bolt", None).unwrap();
    let idx = v["rows"][0]["index"].as_str().unwrap().to_string();
    let d = t.wiki_show_value("spell", &idx).unwrap();
    assert_eq!(d["kind"], "spell");
    assert!(!d["detail"].as_array().unwrap().is_empty());
    let e = t.wiki_show_value("spell", "fireballl").unwrap_err();
    assert!(e.contains("close candidates"), "{e}");
}

#[test]
fn spells_skills_and_lookup_answer_text() {
    let t = tools();
    let s = query::spells_text(&t.corpus, "wizard", Some(1), &[], None).unwrap();
    assert!(s.contains("--- wizard level 0 ---"), "{s}");
    let sk = query::skills_text(&t.corpus, "wizard").unwrap();
    assert!(sk.contains("choose"), "{sk}");
    let l = query::lookup_lines(&t.corpus, "firebolt");
    assert!(l[0].starts_with("no corpus rows"), "{l:?}");
    let l = query::lookup_lines(&t.corpus, "fire bolt");
    assert!(l.iter().any(|x| x.starts_with("spell")), "{l:?}");
}

#[test]
fn cast_sequence_enforces_the_action_economy() {
    let t = tools();
    // Bonus-action spell + leveled spell: the classic illegal pair.
    let v = t
        .cast_sequence_value(&["healing word".into(), "fireball".into()], &[], &[])
        .unwrap();
    assert_eq!(v["legal"], false, "{v}");
    // Bonus-action spell + cantrip: legal.
    let v = t
        .cast_sequence_value(&["healing word".into(), "fire bolt".into()], &[], &[])
        .unwrap();
    assert_eq!(v["legal"], true, "{v}");
    // Reaction + action: legal, with the trigger note.
    let v = t
        .cast_sequence_value(&["shield".into(), "fireball".into()], &[], &[])
        .unwrap();
    assert_eq!(v["legal"], true, "{v}");
    assert!(
        v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("reaction")),
        "{v}"
    );
    // Two reactions, two actions, and a long cast sharing the turn:
    // all illegal.
    for pair in [
        ["feather fall".to_string(), "shield".to_string()],
        ["fireball".to_string(), "fireball".to_string()],
        ["identify".to_string(), "fire bolt".to_string()],
    ] {
        let v = t.cast_sequence_value(&pair, &[], &[]).unwrap();
        assert_eq!(v["legal"], false, "{pair:?} -> {v}");
    }
}

#[test]
fn cast_sequence_tracks_the_concentration_chain() {
    let t = tools();
    let v = t
        .cast_sequence_value(&["hypnotic pattern".into(), "web".into()], &[], &[])
        .unwrap();
    assert_eq!(v["concentration_after"], "Web");
    assert!(
        v["notes"].as_array().unwrap().iter().any(|n| n
            .as_str()
            .unwrap()
            .contains("ends concentration on Hypnotic Pattern")),
        "{v}"
    );
    // A non-concentration cast never ends the chain.
    let v = t
        .cast_sequence_value(&["hypnotic pattern".into(), "shield".into()], &[], &[])
        .unwrap();
    assert_eq!(v["concentration_after"], "Hypnotic Pattern");
}

/// Minion rows for the turn-legality tests: three command economies in
/// one corpus — a thrall whose command is a bonus action, a drake
/// summoned with an action, and a familiar that needs no action to keep
/// leashed. The pack's real rows carry the same rules; these are the
/// minimal shape so the test doesn't depend on a pack.
fn with_minion_rows(t: &mut RulesTools) {
    let mut corpus = (*t.corpus).clone();
    for row in [
        r#"{"index":"gym-zombie","name":"Gym Zombie","spell":"animate-dead","max_count":4,"command":{"BonusActionCommand":{"range_ft":60}}}"#,
        r#"{"index":"gym-drake","name":"Gym Drake","command":"LeashAfterOwner","summon":{"action":"Action","range_ft":30,"meter":"Summon Drake"}}"#,
        r#"{"index":"gym-im","name":"Gym Imp","command":"OwnInitiative","cannot_attack":true}"#,
    ] {
        corpus.companions.push(serde_json::from_str(row).unwrap());
    }
    // Rows appended after load stay invisible to every index-backed
    // lookup until the maps are rebuilt.
    corpus.build_indexes();
    t.corpus = Arc::new(corpus);
}

#[test]
fn a_minion_command_costs_the_bonus_action() {
    let mut t = tools();
    with_minion_rows(&mut t);
    // Animate dead's command is a bonus action, so it collides with a
    // bonus-action spell.
    let v = t
        .cast_sequence_value(&["healing word".into()], &["gym-zombie".into()], &[])
        .unwrap();
    assert_eq!(v["legal"], false, "{v}");
    assert!(
        v["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("bonus-action demands")),
        "{v}"
    );
    // One bonus action commands a whole horde, but two DIFFERENT
    // minions each demanding one is two bonus actions.
    let v = t
        .cast_sequence_value(&[], &["gym-zombie".into(), "gym-drake".into()], &[])
        .unwrap();
    assert_eq!(v["legal"], false, "{v}");
}

#[test]
fn a_command_is_not_a_casting() {
    let mut t = tools();
    with_minion_rows(&mut t);
    // The bonus-action SPELL rule restricts spells after a bonus-action
    // SPELL. A command is not a casting, so a leveled spell plus a
    // thrall command is a legal turn.
    let v = t
        .cast_sequence_value(&["fireball".into()], &["gym-zombie".into()], &[])
        .unwrap();
    assert_eq!(v["legal"], true, "{v}");
    assert!(
        v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("not a casting")),
        "{v}"
    );
}

#[test]
fn summoning_a_minion_costs_the_action_its_row_says() {
    let mut t = tools();
    with_minion_rows(&mut t);
    // The drake's summon is an action, so it competes with an action spell.
    let v = t
        .cast_sequence_value(&["fireball".into()], &[], &["gym-drake".into()])
        .unwrap();
    assert_eq!(v["legal"], false, "{v}");
    // Alone it is legal, and the free summon rides the meter.
    let v = t
        .cast_sequence_value(&[], &[], &["gym-drake".into()])
        .unwrap();
    assert_eq!(v["legal"], true, "{v}");
    assert!(
        v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("Summon Drake")),
        "{v}"
    );
}

#[test]
fn a_minion_on_its_own_initiative_costs_the_owner_nothing() {
    let mut t = tools();
    with_minion_rows(&mut t);
    let v = t
        .cast_sequence_value(&["fireball".into()], &["gym-im".into()], &[])
        .unwrap();
    assert_eq!(v["legal"], true, "{v}");
    assert!(
        v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("own initiative")),
        "{v}"
    );
}

#[test]
fn a_minion_name_resolves_fuzzily_and_says_so_when_it_cannot() {
    let mut t = tools();
    with_minion_rows(&mut t);
    // The same resolution ladder as spells: a partial name is enough
    // when only one row contains it.
    let v = t
        .cast_sequence_value(&[], &["gym-zombi".into()], &[])
        .unwrap();
    assert_eq!(v["commands"][0]["name"], "Gym Zombie", "{v}");
    // And a name that matches nothing names the near misses rather
    // than silently picking one.
    let e = t
        .cast_sequence_value(&[], &["gym-golem".into()], &[])
        .unwrap_err();
    assert!(e.contains("gym-zombie") && e.contains("gym-drake"), "{e}");
}

#[test]
fn concentration_check_is_pure_rule_over_corpus_data() {
    let t = tools();
    let v = t
        .concentration_check_value("hypnotic pattern", "counterspell")
        .unwrap();
    assert_eq!(v["breaks"], false, "{v}");
    let v = t
        .concentration_check_value("hypnotic pattern", "web")
        .unwrap();
    assert_eq!(v["breaks"], true, "{v}");
    let e = t
        .concentration_check_value("hypnotic patern", "web")
        .unwrap_err();
    assert!(e.contains("close candidates"), "{e}");
}

#[test]
fn slot_table_covers_every_progression() {
    let t = tools();
    let v = t.slot_table_value("wizard", 5).unwrap();
    assert_eq!(v["progression"], "full");
    assert_eq!(v["slots"][0]["count"], 4);
    assert_eq!(v["slots"][2]["slot_level"], 3);
    let v = t.slot_table_value("paladin", 5).unwrap();
    assert_eq!(v["caster_level"], 3);
    let v = t.slot_table_value("warlock", 3).unwrap();
    assert_eq!(v["pact_magic"]["slots"], 2);
    assert_eq!(v["pact_magic"]["slot_level"], 2);
    let v = t.slot_table_value("barbarian", 3).unwrap();
    assert_eq!(v["progression"], "none");
    assert!(t.slot_table_value("bard", 0).is_ok()); // clamps to 1
    assert!(t.slot_table_value("wizardd", 5).is_err());
}

/// A level-5 evoker built through the real executor, written to a
/// temp sheet for the state-shaped tools.
fn wizard_sheet(prepare: bool) -> tempfile::NamedTempFile {
    let spec = serde_json::json!({
        "name": "Test Wizard",
        "race": "human",
        "classes": [{"class": "wizard", "levels": 5, "subclass": "evocation"}],
        "background": "acolyte",
        "scores": {"str": 8, "dex": 14, "con": 14, "int": 16, "wis": 12, "cha": 10},
        "choices": {
            "skills": ["arcana", "history"],
            "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
        },
        "progression": {"levels": [{"level": 4, "asi": {"int": 2}}]},
        "spells": {
            "cantrips": ["fire-bolt", "light", "mage-hand", "acid splash"],
            "known": [
                "detect-magic", "mage-armor", "magic-missile", "shield", "sleep",
                "thunderwave", "hypnotic-pattern", "web", "fireball", "counterspell",
                "blight", "dimension-door", "cloudkill", "wall-of-force"
            ]
        }
    });
    let spec: blackletter_types::build::BuildSpec = serde_json::from_value(spec).unwrap();
    let corpus = suite::load_corpus(&[], &[]).unwrap();
    let mut c = blackletter_types::build::execute::execute_build(&corpus, &spec, Some(42))
        .expect("the wizard spec builds");
    // A fresh wizard's book is unprepared (faithful SRD semantics —
    // can_cast says so); the caller decides whether to simulate the
    // day's preparation.
    if prepare {
        for sp in c.spells.spells.values_mut() {
            sp.prepared = true;
        }
    }
    let mut f = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut f, &serde_json::to_vec(&c).unwrap()).unwrap();
    f
}

#[test]
fn can_cast_refuses_an_unprepared_book_and_names_the_rule() {
    let sheet = wizard_sheet(false);
    let t = RulesTools::new(&[], &[], Some(sheet.path().to_path_buf()), None, None, None).unwrap();
    let v = t.can_cast_value("fireball").unwrap();
    assert_eq!(v["can"], false, "{v}");
    assert!(
        v["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.as_str().unwrap().contains("not prepared")),
        "{v}"
    );
}

#[test]
fn can_cast_and_slot_status_answer_about_the_sheet() {
    let sheet = wizard_sheet(true);
    let t = RulesTools::new(&[], &[], Some(sheet.path().to_path_buf()), None, None, None).unwrap();
    let v = t.slot_status_value().unwrap();
    assert_eq!(v["caster_level"], 5);
    let l3 = v["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["meter"] == "spell_slot_3")
        .unwrap();
    assert_eq!(l3["remaining"], 2, "{v}");
    let v = t.can_cast_value("fireball").unwrap();
    assert_eq!(v["can"], true, "{v}");
    assert_eq!(v["castable_levels"], serde_json::json!([3]));
    let v = t.can_cast_value("Fire Bolt").unwrap();
    assert_eq!(v["can"], true, "{v}");
    assert_eq!(v["castable_levels"], serde_json::json!([0]));
    let v = t.can_cast_value("wish").unwrap();
    assert_eq!(v["can"], false);
    assert!(
        v["reasons"][0]
            .as_str()
            .unwrap()
            .contains("not on the sheet"),
        "{v}"
    );
}

#[test]
fn can_cast_notices_spent_slots_and_active_concentration() {
    let sheet = wizard_sheet(true);
    // Spend both 3rd-level slots and start concentrating on Hypnotic
    // Pattern — the sheet file is the state, exactly as the GUI leaves it.
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(sheet.path()).unwrap()).unwrap();
    doc["meters"]["meters"]["spell_slot_3"]["spent"] = serde_json::json!(2);
    doc["concentrating"] = serde_json::json!({"spell_name": "Hypnotic Pattern", "save_dc": 14});
    std::fs::write(sheet.path(), serde_json::to_string(&doc).unwrap()).unwrap();
    let t = RulesTools::new(&[], &[], Some(sheet.path().to_path_buf()), None, None, None).unwrap();
    let v = t.can_cast_value("fireball").unwrap();
    assert_eq!(v["can"], false, "{v}");
    assert!(
        v["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.as_str().unwrap().contains("no slots left")),
        "{v}"
    );
    let v = t.can_cast_value("web").unwrap();
    assert_eq!(v["can"], true, "{v}"); // 2nd-level slot is open
    assert!(
        v["notes"].as_array().unwrap().iter().any(|n| n
            .as_str()
            .unwrap()
            .contains("ends concentration on Hypnotic Pattern")),
        "{v}"
    );
    // Counterspell is 3rd level — spent slots block it — but as a
    // non-concentration cast it carries no concentration note.
    let v = t.can_cast_value("counterspell").unwrap();
    assert_eq!(v["can"], false, "{v}");
    assert!(
        v["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.as_str().unwrap().contains("no slots left")),
        "{v}"
    );
    assert!(v["notes"].as_array().unwrap().is_empty(), "{v}");
}

#[test]
fn house_rules_tool_and_wiki_show_carry_the_citation() {
    let f = override_file(
        "list",
        r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"GM ruling 2024-06-12"}]"#,
    );
    let t = RulesTools::new(&[], &[f], None, None, None, None).unwrap();
    let v = t.house_rules_value();
    assert_eq!(v["count"], 1);
    assert_eq!(v["rules"][0]["index"], "fireball");
    assert_eq!(v["rules"][0]["rules"][0]["field"], "level");
    assert_eq!(v["rules"][0]["rules"][0]["source"], "GM ruling 2024-06-12");
    let d = t.wiki_show_value("spell", "fireball").unwrap();
    assert_eq!(d["house_rules"][0]["value"], "4");
    // The ruled value is what the entry itself shows.
    assert!(
        d["detail"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("4")),
        "{d}"
    );
}

#[test]
fn cast_sequence_respects_a_ruled_casting_time() {
    // Baseline: fireball (action) + shield (reaction) is a legal
    // turn. Rule fireball's casting time to a bonus action and the
    // bonus-action-spell rule bites: shield is no longer a cantrip.
    let t = tools();
    let base = t
        .cast_sequence_value(&["fireball".into(), "shield".into()], &[], &[])
        .unwrap();
    assert_eq!(base["legal"], true, "{base}");
    let f = override_file(
        "cast",
        r#"[{"kind":"spell","index":"fireball","field":"casting_time","value":"1 bonus action","source":"GM ruling"}]"#,
    );
    let t = RulesTools::new(&[], &[f], None, None, None, None).unwrap();
    let v = t
        .cast_sequence_value(&["fireball".into(), "shield".into()], &[], &[])
        .unwrap();
    assert_eq!(v["legal"], false, "{v}");
    assert!(
        v["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("bonus-action spell rule")),
        "{v}"
    );
    // The ruling itself is surfaced with its citation.
    assert!(
        v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("house rule on fireball")),
        "{v}"
    );
}

#[test]
fn concentration_check_follows_a_ruling() {
    let t = tools();
    let base = t.concentration_check_value("bless", "fireball").unwrap();
    assert_eq!(base["breaks"], false);
    let f = override_file(
        "conc",
        r#"[{"kind":"spell","index":"fireball","field":"concentration","value":true,"source":"house rule"}]"#,
    );
    let t = RulesTools::new(&[], &[f], None, None, None, None).unwrap();
    let v = t.concentration_check_value("bless", "fireball").unwrap();
    assert_eq!(v["breaks"], true);
    assert!(
        v["house_rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("house rule on fireball")),
        "{v}"
    );
}

fn spell_json(name: &str, level: i64) -> Value {
    // Agents build `data` from `blackletter_cli schema spell`; the
    // test starts from the type's Default and overrides, same shape.
    let mut v = serde_json::to_value(blackletter_types::sheet::spells::Spell::default())
        .expect("spell serializes");
    v["name"] = json!(name);
    v["level"] = json!(level);
    v["desc"] = json!("Custom test spell.");
    v
}

#[test]
fn library_write_tools_roundtrip_and_wiki_visibility() {
    let dir = std::env::temp_dir().join(format!("bl_mcp_lib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.json");
    let t = RulesTools::new(&[], &[], None, None, Some(path.clone()), None)
        .expect("server with --library");

    // Add: a minimal custom spell lands and is echoed with its index.
    let v = t
        .library_add_value("spell", spell_json("Fireball of Doom", 4))
        .expect("add ok");
    assert_eq!(v["index"], "custom:Fireball of Doom");
    assert!(path.exists(), "the library file was written");

    // Duplicate add refuses and names library_update.
    let err = t
        .library_add_value("spell", spell_json("Fireball of Doom", 4))
        .expect_err("duplicate refused");
    assert!(err.contains("library_update"), "{err}");

    // The wiki sees it as a custom row immediately.
    let hits = t
        .wiki_query_value(r#"kind:spell "fireball of doom""#, None)
        .expect("query");
    assert_eq!(hits["total"], 1, "{hits}");
    assert_eq!(hits["rows"][0]["index"], "custom:Fireball of Doom");

    // Update: replace with a rename; the old key is gone.
    let v = t
        .library_update_value("spell", "Fireball of Doom", spell_json("Doomfire", 5))
        .expect("update ok");
    assert_eq!(v["index"], "custom:Doomfire");
    let hits = t
        .wiki_query_value(r#"kind:spell "doomfire""#, None)
        .expect("query");
    assert_eq!(hits["total"], 1, "{hits}");
    assert!(
        hits["rows"][0]["summary"]
            .as_str()
            .unwrap()
            .contains("Level 5"),
        "{hits}"
    );

    // Unknown update/remove names refuse.
    assert!(
        t.library_update_value("spell", "Nope", spell_json("Nope", 1))
            .is_err()
    );
    assert!(t.library_remove_value("spell", "Nope").is_err());

    // Remove: gone from wiki and from disk.
    t.library_remove_value("spell", "Doomfire")
        .expect("remove ok");
    let hits = t
        .wiki_query_value(r#"kind:spell "doomfire""#, None)
        .expect("query");
    assert_eq!(hits["total"], 0);
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(on_disk["spells"].get("Doomfire").is_none());

    // Bad JSON names the parse failure; bad kind names the kinds.
    let err = t
        .library_add_value("spell", json!({"level": 4}))
        .expect_err("missing fields");
    assert!(err.contains("failed to parse"), "{err}");
    let err = t
        .library_add_value("potion", json!({}))
        .expect_err("bad kind");
    assert!(err.contains("unknown kind"), "{err}");

    // External edit (the GUI saving the same file) shows up on the
    // next read — the server re-reads when the file changes.
    let mut lib = blackletter_types::library::Library::default();
    lib.spells.insert(
        "Externally Added".into(),
        blackletter_types::sheet::spells::Spell {
            name: "Externally Added".into(),
            level: 1,
            ..Default::default()
        },
    );
    lib.save(&path).unwrap();
    let hits = t
        .wiki_query_value(r#"kind:spell "externally added""#, None)
        .expect("query");
    assert_eq!(hits["total"], 1, "external save picked up");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn library_write_tools_are_polite_without_a_library() {
    let t = RulesTools::new(&[], &[], None, None, None, None).expect("server without --library");
    for r in [
        t.library_add_value("spell", json!({"name": "X"})),
        t.library_update_value("spell", "X", json!({"name": "X"})),
        t.library_remove_value("spell", "X"),
    ] {
        let err = r.expect_err("writes refuse without --library");
        assert!(err.contains("--library"), "{err}");
    }
}
