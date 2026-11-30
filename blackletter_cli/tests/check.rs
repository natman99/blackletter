//! Integration tests for `check` — drive the real binary.

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_blackletter_cli"))
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = cli().args(args).output().expect("cli runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn template(kind: &str) -> Value {
    let (code, stdout, stderr) = run(&["template", kind]);
    assert_eq!(code, 0, "{stderr}");
    serde_json::from_str(&stdout).expect("template is valid JSON")
}

#[test]
fn spell_template_round_trips_through_check() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("spell.json");
    std::fs::write(&file, serde_json::to_vec(&template("spell")).unwrap()).unwrap();
    let (code, stdout, stderr) = run(&["check", "--as", "spell", file.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("OK"), "{stdout}");
}

#[test]
fn bad_field_value_reports_the_field_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut spell = template("spell");
    spell["level"] = json!("nope");
    let file = dir.path().join("spell.json");
    std::fs::write(&file, serde_json::to_vec(&spell).unwrap()).unwrap();
    let (code, _, stderr) = run(&["check", "--as", "spell", file.to_str().unwrap()]);
    assert_eq!(code, 1, "bad level must fail");
    assert!(stderr.contains("level"), "stderr names the field: {stderr}");
}

#[test]
fn character_sheets_are_inferred_without_as() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sheet.json");
    std::fs::write(&file, serde_json::to_vec(&template("character")).unwrap()).unwrap();
    let (code, stdout, stderr) = run(&["check", file.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("Character"), "{stdout}");
}

#[test]
fn vendored_srd_pack_is_clean() {
    let srd = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let (code, stdout, stderr) = run(&["check", "--pack", srd.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}\n{stdout}");
}

#[test]
fn vendored_srd_class_levels_have_monotonic_asi_columns() {
    // plan_level_up derives the per-level ASI delta by subtracting the
    // previous row's CUMULATIVE ability_score_bonuses; the 5e-database
    // rogue rows shipped scrambled values (L11: 2 after L10: 3) that
    // panicked the level-up planner. PHB ASI levels per class must
    // produce a non-decreasing column.
    let srd = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let levels: Value =
        serde_json::from_str(&std::fs::read_to_string(srd.join("5e-SRD-Levels.json")).unwrap())
            .unwrap();
    let mut by_class: std::collections::BTreeMap<String, Vec<(u64, i64)>> =
        std::collections::BTreeMap::new();
    for row in levels.as_array().unwrap() {
        if row["subclass"].is_null() {
            by_class
                .entry(row["class"]["index"].as_str().unwrap().to_string())
                .or_default()
                .push((
                    row["level"].as_u64().unwrap(),
                    row["ability_score_bonuses"].as_i64().unwrap(),
                ));
        }
    }
    for (class, mut rows) in by_class {
        rows.sort();
        for w in rows.windows(2) {
            assert!(
                w[1].1 >= w[0].1,
                "{class}: ability_score_bonuses dropped from level {} ({}) to level {} ({})",
                w[0].0,
                w[0].1,
                w[1].0,
                w[1].1
            );
        }
    }
}

#[test]
fn pack_with_dangling_trait_reference_is_flagged() {
    let srd = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let races: Value =
        serde_json::from_str(&std::fs::read_to_string(srd.join("5e-SRD-Races.json")).unwrap())
            .unwrap();
    let mut elf = races
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["index"] == json!("elf"))
        .cloned()
        .expect("elf row in SRD");
    elf["traits"]
        .as_array_mut()
        .unwrap()
        .push(json!({"index": "bogus-trait", "name": "Bogus", "url": ""}));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("5e-SRD-Races.json"),
        serde_json::to_vec(&vec![elf]).unwrap(),
    )
    .unwrap();
    let (code, _, stderr) = run(&["check", "--pack", dir.path().to_str().unwrap()]);
    assert_eq!(code, 1, "dangling trait must fail");
    assert!(
        stderr.contains("bogus-trait"),
        "finding names the dangling index: {stderr}"
    );
}

#[test]
fn pack_with_unparseable_rows_fails_with_a_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("5e-SRD-Feats.json"),
        r#"[{"index": "lucky", "name": 42}]"#,
    )
    .unwrap();
    let (code, _, stderr) = run(&["check", "--pack", dir.path().to_str().unwrap()]);
    assert_eq!(code, 1, "bad row type must fail");
    assert!(stderr.contains("name"), "error names the field: {stderr}");
}
