//! `build` — end-to-end character from a BuildSpec (plan Task 6).
//! Thin CLI wrapper over `blackletter_types::build::execute`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use blackletter_types::build::execute::execute_build;

use crate::{ledger, print, suite};

pub fn run(
    spec_path: &Path,
    out: Option<&Path>,
    packs: &[PathBuf],
    overrides: &[PathBuf],
    seed: Option<u64>,
    expect: Option<&Path>,
) -> anyhow::Result<()> {
    let spec = suite::parse_spec(spec_path)?;
    let corpus = suite::load_corpus(packs, overrides)?;

    let mut character =
        execute_build(&corpus, &spec, seed).map_err(|e| anyhow::anyhow!("build failed: {e:#}"))?;
    // The sheet carries its own recipe (workshop plan): the Planner
    // branches from the spec the build consumed.
    character.spec = Some(spec);

    let out_path = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(format!("{}.json", slug(&character.name))));
    fs::write(&out_path, serde_json::to_string_pretty(&character)?)
        .with_context(|| format!("writing {out_path:?}"))?;
    println!("wrote {out_path:?}\n");
    print::dump(&character);
    if let Some(e) = expect {
        let text = fs::read_to_string(e).with_context(|| format!("reading {e:?}"))?;
        if let Err(err) = ledger::verify(&character, &ledger::parse_expect(&text)?) {
            ledger::dump(&character);
            return Err(err);
        }
    }
    Ok(())
}

fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().next().unwrap()
            } else {
                '-'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}
