//! `house-rules` + `--overrides` end-to-end through the real binary
//! (roadmap item 3).

use std::path::PathBuf;
use std::process::Command;

fn blackletter_cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_blackletter_cli"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "blackletter_house_rules_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const RULES: &str = r#"[
  {"kind": "spell", "index": "fireball", "field": "level",
   "value": 4, "source": "Endara GM ruling, session 2024-06-12"}
]"#;

#[test]
fn house_rules_lists_old_new_and_the_citation() {
    let dir = temp_dir("list");
    let file = dir.join("house-rules.json");
    std::fs::write(&file, RULES).unwrap();

    let out = blackletter_cli()
        .args(["house-rules", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("fireball (spell): level 3 -> 4"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Endara GM ruling, session 2024-06-12"),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn house_rules_fails_naming_close_candidates() {
    let dir = temp_dir("bad");
    let file = dir.join("house-rules.json");
    std::fs::write(
        &file,
        r#"[{"kind":"spell","index":"fireballl","field":"level","value":4,"source":"x"}]"#,
    )
    .unwrap();

    let out = blackletter_cli()
        .args(["house-rules", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("close candidates"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn overrides_move_a_spell_across_level_groups() {
    let dir = temp_dir("spells");
    let file = dir.join("house-rules.json");
    std::fs::write(&file, RULES).unwrap();

    // Ruled: fireball is a 4th-level spell now — gone from the level-3
    // list, present in the level-4 list.
    let out = blackletter_cli()
        .args(["spells", "wizard", "--level", "3", "--overrides"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("fireball"), "{stdout}");

    let out = blackletter_cli()
        .args(["spells", "wizard", "--level", "4", "--overrides"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("fireball"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}
