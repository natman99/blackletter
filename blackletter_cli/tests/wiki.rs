//! B3 (campaign plan): `wiki query --vault` merges the campaign-notes
//! layer into the index, and `wiki show <kind>:<path>` prints a note
//! body. The fixture vault is built in a tempdir — never an external
//! path.

use std::process::Command;

fn run(args: &[&str]) -> (String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_blackletter_cli"))
        .args(args)
        .output()
        .expect("run the CLI");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn wiki_query_and_show_read_the_campaign_layer() {
    let dir = tempfile::tempdir().expect("tempdir");
    blackletter_types::campaign::fixture::create_fixture_vault(dir.path()).expect("fixture vault");
    let vault = dir.path().to_str().unwrap();

    let (out, err) = run(&["wiki", "query", "kind:character", "--vault", vault]);
    assert!(err.is_empty() || err.contains("matches"), "{err}");
    assert!(out.contains("Endara/Wash.md"), "query lists Wash: {out}");
    assert!(
        out.contains("Endara/Characters/Aldric Underwood.md"),
        "both character notes list: {out}"
    );

    let (out, err) = run(&["wiki", "show", "character:Endara/Wash.md", "--vault", vault]);
    assert!(
        out.contains("Wash Ranger"),
        "show prints the body: {out} / {err}"
    );
    assert!(
        !out.contains("tags: [character]"),
        "frontmatter stripped: {out}"
    );

    // A path the vault doesn't index is an honest error.
    let (_, err) = run(&["wiki", "show", "character:Endara/Nope.md", "--vault", vault]);
    assert!(err.contains("Nope.md"), "missing note names it: {err}");
}

#[test]
fn wiki_query_without_a_vault_stays_srd_only() {
    let (out, _) = run(&["wiki", "query", "kind:character"]);
    assert!(
        !out.contains("Endara/Wash.md"),
        "no vault, no campaign rows: {out}"
    );
}
