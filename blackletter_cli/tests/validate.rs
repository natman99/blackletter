//! Batch validation: one run surfaces EVERY spec problem, not just
//! the first (the executor used to bail fail-fast, so fixing one error
//! only revealed the next on the following run).

use std::process::Command;

fn blackletter_cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_blackletter_cli"))
}

const BROKEN: &str = r#"{
  "name": "Broken",
  "race": "halfling",
  "classes": [{"class": "wizard", "levels": 4, "subclass": "necromancy"}],
  "background": "acolyte",
  "scores": {"str": 8, "dex": 12, "con": 14, "int": 16, "wis": 13, "cha": 10},
  "choices": {
    "skills": ["athletics", "history"],
    "equipment": ["bagpipes"],
    "features": ["nonexistent-feature"]
  },
  "feats": ["polearm-master"],
  "spells": {
    "cantrips": ["fire bolt", "light", "mage hand"],
    "known": ["magic missile", "shield", "detect magic", "identify",
              "burning hands", "charm person", "feather fall", "ray of enfeeblement",
              "misty step", "mirror image", "fireball", "web", "fly", "counterspell",
              "power word kill"]
  },
  "progression": {"hp": "fixed"}
}"#;

#[test]
fn one_run_lists_every_spec_problem() {
    let dir = tempfile::tempdir().unwrap();
    let spec = dir.path().join("broken.json");
    std::fs::write(&spec, BROKEN).unwrap();

    let out = blackletter_cli()
        .args(["build", spec.to_str().unwrap(), "--out", "/dev/null"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);

    // Count claims at least as many problems as the distinct errors.
    let claim = err
        .split("problem(s)")
        .next()
        .and_then(|s| {
            s.rfind('(')
                .map(|i| s[i + 1..].trim().parse::<usize>().ok())
        })
        .flatten();
    assert!(
        claim.is_some_and(|n| n >= 5),
        "expected a problem count, got:\n{err}"
    );

    // Each independent defect is named in the same run.
    for want in [
        "necromancy",          // subclass not offered / unknown to SRD corpus
        "polearm-master",      // feat not in corpus
        "expects 4 cantrip",   // cantrip total short by one
        "bagpipes",            // equipment pick matches no prompt
        "nonexistent-feature", // named feature unknown
        "ASI",                 // level 4 grants an ASI the spec never allocates
    ] {
        assert!(err.contains(want), "missing {want:?} in:\n{err}");
    }
}
