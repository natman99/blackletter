//! `build` — end-to-end character from a BuildSpec (plan Task 6).
//! Thin CLI wrapper over `blackletter_types::build::execute`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use blackletter_types::build::execute::execute_build;

use crate::{ledger, print, suite};

/// Everything a single `build` run takes besides the spec itself.
pub struct BuildFlags<'a> {
    pub out: Option<&'a Path>,
    pub packs: &'a [PathBuf],
    pub overrides: &'a [PathBuf],
    pub seed: Option<u64>,
    pub expect: Option<&'a Path>,
    pub write_expect: bool,
    pub json_summary: bool,
}

pub fn run(spec_path: &Path, flags: &BuildFlags<'_>) -> anyhow::Result<()> {
    let BuildFlags {
        out,
        packs,
        overrides,
        seed,
        expect,
        write_expect,
        json_summary,
    } = *flags;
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
    if json_summary {
        // Machine-readable contract: stdout is EXACTLY the snapshot
        // JSON — no dump, no progress lines (those go to stderr).
        eprintln!("wrote {out_path:?}");
        println!(
            "{}",
            serde_json::to_string_pretty(&ledger::snapshot(&corpus, &character))?
        );
    } else {
        println!("wrote {out_path:?}\n");
        print::dump(&character);
    }
    if write_expect {
        let stem = spec_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| slug(&character.name));
        let p = spec_path.with_file_name(format!("{stem}-expect.json"));
        fs::write(
            &p,
            serde_json::to_string_pretty(&ledger::snapshot(&corpus, &character))?,
        )
        .with_context(|| format!("writing {p:?}"))?;
        eprintln!("wrote expect snapshot {p:?}");
    }
    if let Some(e) = expect {
        let text = fs::read_to_string(e).with_context(|| format!("reading {e:?}"))?;
        if let Err(err) = ledger::verify(&corpus, &character, &ledger::parse_expect(&text)?) {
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
