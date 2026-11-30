//! `build` — end-to-end character from a BuildSpec (plan Task 6).
//! Thin CLI wrapper over `blackletter_types::build::execute`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, anyhow};
use blackletter_types::build::BuildSpec;
use blackletter_types::build::execute::execute_build;
use blackletter_types::database::corpus::Corpus;

use crate::print;

pub fn run(
    spec_path: &Path,
    out: Option<&Path>,
    packs: &[PathBuf],
    seed: Option<u64>,
) -> anyhow::Result<()> {
    let text = fs::read_to_string(spec_path).with_context(|| format!("reading {spec_path:?}"))?;
    let de = &mut serde_json::Deserializer::from_str(&text);
    let spec: BuildSpec = serde_path_to_error::deserialize(de)
        .map_err(|e| anyhow!("{}: {}", e.path(), e))
        .with_context(|| format!("{spec_path:?} is not a valid BuildSpec"))?;

    let mut corpus = Corpus::load_vendored()
        .context("loading the vendored SRD (set BLACKLETTER_SRD_DIR to override)")?;
    for p in packs {
        corpus
            .merge_dir(p)
            .with_context(|| format!("merging corpus pack {p:?}"))?;
    }

    let character =
        execute_build(&corpus, &spec, seed).map_err(|e| anyhow!("build failed: {e:#}"))?;

    let out_path = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(format!("{}.json", slug(&character.name))));
    fs::write(&out_path, serde_json::to_string_pretty(&character)?)
        .with_context(|| format!("writing {out_path:?}"))?;
    println!("wrote {out_path:?}\n");
    print::dump(&character);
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
