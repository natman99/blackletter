//! `build` + `print` end-to-end through the real binary.

use std::process::Command;

fn blackletter_cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_blackletter_cli"))
}

const ZARA: &str = r#"{
  "name": "Zara",
  "race": "elf",
  "subrace": "high elf",
  "classes": [{"class": "wizard", "levels": 5, "subclass": "evocation"}],
  "background": "acolyte",
  "scores": {"str": 8, "dex": 12, "con": 14, "int": 16, "wis": 13, "cha": 10},
  "choices": {
    "skills": ["arcana", "history"],
    "languages": ["elven", "infernal", "celestial"],
    "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
  },
  "spells": {
    "cantrips": ["fire bolt", "light", "mage hand", "prestidigitation"],
    "known": ["magic missile", "shield", "detect magic", "identify", "burning hands",
              "charm person", "feather fall", "ray of enfeeblement", "misty step",
              "mirror image", "fireball", "web", "fly", "counterspell"]
  },
  "progression": {"hp": "fixed", "levels": [{"level": 4, "feat": "grappler"}]}
}"#;

#[test]
fn a_full_spec_builds_prints_and_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let spec = dir.path().join("zara.json");
    let sheet = dir.path().join("zara-sheet.json");
    std::fs::write(&spec, ZARA).unwrap();

    let out = blackletter_cli()
        .args([
            "build",
            spec.to_str().unwrap(),
            "--out",
            sheet.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Zara — level 5 High Elf"));
    assert!(stdout.contains("Wizard 5 (Evocation)"));
    assert!(stdout.contains("HP 32"));
    assert!(stdout.contains("spell_slot_3: 2/2"));
    assert!(stdout.contains("Fireball"));

    // The written sheet is a plain Character: `print` re-reads it.
    let out = blackletter_cli()
        .args(["print", sheet.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Zara — level 5"));
    assert!(text.contains("feats: Grappler"));

    // And it passes `check` as a character.
    let out = blackletter_cli()
        .args(["check", "--as", "character", sheet.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn an_unresolvable_reference_fails_loudly_with_options() {
    let dir = tempfile::tempdir().unwrap();
    let spec = dir.path().join("bad.json");
    std::fs::write(&spec, ZARA.replace("\"fireball\"", "\"fireball of doom\"")).unwrap();
    let out = blackletter_cli()
        .args(["build", spec.to_str().unwrap(), "--out", "/tmp/never.json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("fireball of doom"), "stderr: {err}");
    // The error must name close candidates so an agent can fix the spec.
    assert!(err.contains("Fireball"), "stderr: {err}");
}
