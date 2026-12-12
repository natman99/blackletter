//! `build --suite` and `diff`: batch-build every spec in a directory
//! (with sibling `<stem>-expect.json` expectations when present) and
//! compare two sheets field-by-field. Together they make the corpus
//! repo's specs an engine regression suite.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use blackletter_types::build::BuildSpec;
use blackletter_types::build::execute::execute_build;
use blackletter_types::database::corpus::Corpus;

use crate::{ledger, print};

pub fn load_corpus(packs: &[PathBuf], overrides: &[PathBuf]) -> anyhow::Result<Corpus> {
    let mut corpus = Corpus::load_vendored()
        .context("loading the vendored SRD (set BLACKLETTER_SRD_DIR to override)")?;
    for p in packs {
        corpus
            .merge_dir(p)
            .with_context(|| format!("merging corpus pack {p:?}"))?;
    }
    apply_overrides(&mut corpus, overrides)?;
    Ok(corpus)
}

/// Fold house-rules files (roadmap item 3) into the corpus, in order
/// (system layer first, campaign last — same precedence as packs).
/// Returns the applied-change report for callers that display it.
pub fn apply_overrides(
    corpus: &mut Corpus,
    overrides: &[PathBuf],
) -> anyhow::Result<Vec<blackletter_types::overrides::Applied>> {
    let mut report = Vec::new();
    for p in overrides {
        let ov = blackletter_types::overrides::Overrides::load(p)
            .with_context(|| format!("reading house-rules file {p:?}"))?;
        report.extend(
            ov.apply(corpus)
                .map_err(|problems| anyhow::anyhow!(problems.join("\n")))?,
        );
    }
    Ok(report)
}

pub fn parse_spec(path: &Path) -> anyhow::Result<BuildSpec> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {path:?}"))?;
    let de = &mut serde_json::Deserializer::from_str(&text);
    serde_path_to_error::deserialize(de)
        .map_err(|e| anyhow::anyhow!("{}: {}", e.path(), e))
        .with_context(|| format!("{path:?} is not a valid BuildSpec"))
}

pub fn run(
    dir: &Path,
    packs: &[PathBuf],
    overrides: &[PathBuf],
    seed: Option<u64>,
    verbose: bool,
    write_expect: bool,
    coverage: bool,
) -> anyhow::Result<()> {
    let mut specs: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| {
            let pb = e.ok()?.path();
            (pb.extension() == Some(std::ffi::OsStr::new("json"))
                && !pb.file_name()?.to_string_lossy().ends_with("-expect.json"))
            .then_some(pb)
        })
        .collect();
    anyhow::ensure!(!specs.is_empty(), "no *.json specs in {dir:?}");
    specs.sort();
    // Expectation files must match a spec's `<stem>-expect.json` slot or
    // they are never read — a silent skip is worse than a failure (the
    // web_* family once went unchecked for weeks over a naming drift).
    let expected_names: std::collections::BTreeSet<String> = specs
        .iter()
        .map(|s| {
            let stem = s.file_stem().map(|x| x.to_string_lossy().to_string());
            format!("{}-expect.json", stem.unwrap_or_default())
        })
        .collect();
    let orphans: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| {
            let pb = e.ok()?.path();
            let name = pb.file_name()?.to_string_lossy().to_string();
            (name.ends_with("-expect.json") && !expected_names.contains(&name)).then_some(name)
        })
        .collect();
    let corpus = load_corpus(packs, overrides)?;
    let mut failures = 0;
    let mut covered: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut covered_feats: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut covered_races: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for orphan in &orphans {
        println!("FAIL orphan expectation {orphan}: no spec claims it");
        failures += 1;
    }
    for spec_path in &specs {
        let stem = spec_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| spec_path.display().to_string());
        let expect_path = spec_path.with_file_name(format!("{stem}-expect.json"));
        let outcome = (|| -> anyhow::Result<String> {
            let spec = parse_spec(spec_path)?;
            for entry in &spec.classes {
                if let Some(sc) = &entry.subclass
                    && !sc.is_empty()
                {
                    covered.insert(sc.clone());
                }
            }
            covered_races.insert(spec.race.clone());
            if let Some(sr) = &spec.subrace {
                covered_races.insert(sr.clone());
            }
            for f in &spec.feats {
                covered_feats.insert(f.clone());
            }
            for lc in &spec.progression.levels {
                if let Some(f) = &lc.feat {
                    covered_feats.insert(f.clone());
                }
            }
            let sheet = execute_build(&corpus, &spec, seed)?;
            if write_expect {
                // Bulk pin refresh (`--suite --write-expect`): rewrite
                // every expect from the current engine+pack state, in
                // one corpus load instead of N spec invocations.
                let p = spec_path.with_file_name(format!("{stem}-expect.json"));
                fs::write(
                    &p,
                    serde_json::to_string_pretty(&ledger::snapshot(&corpus, &sheet))?,
                )
                .with_context(|| format!("writing {p:?}"))?;
            } else if expect_path.is_file() {
                let text = fs::read_to_string(&expect_path)?;
                if let Err(e) = ledger::verify(&corpus, &sheet, &ledger::parse_expect(&text)?) {
                    // Save the separate `ledger` run: show WHY the
                    // pins missed right here.
                    ledger::dump(&sheet);
                    return Err(e);
                }
            }
            if verbose {
                print::dump(&sheet);
            }
            let sub = sheet
                .classes
                .classes
                .first()
                .map(|c| c.subclass.clone())
                .unwrap_or_default();
            Ok(format!(
                "HP {:<4} {}",
                sheet.health.max,
                if sub.is_empty() { "-" } else { &sub }
            ))
        })();
        match outcome {
            Ok(info) => println!("OK   {stem:<28} {info}"),
            Err(e) => {
                failures += 1;
                println!("FAIL {stem:<28} {}", format!("{e:#}").replace('\n', " | "));
            }
        }
    }
    println!("suite: {} specs, {} failed", specs.len(), failures);
    if coverage {
        // Which corpus rows does no spec exercise? Spec name fields carry
        // the corpus index they were built with.
        let mut report = |label: &str,
                          all: std::collections::BTreeSet<&str>,
                          covered: &std::collections::BTreeSet<String>| {
            let uncovered: Vec<&str> = all
                .iter()
                .copied()
                .filter(|i| covered.get(*i).is_none())
                .collect();
            println!(
                "coverage: {label} {}/{} exercised",
                all.len() - uncovered.len(),
                all.len()
            );
            for u in &uncovered {
                println!("  uncovered {label}: {u}");
            }
            if !uncovered.is_empty() {
                failures += 1;
            }
        };
        let sub_all: std::collections::BTreeSet<&str> =
            corpus.subclasses.iter().map(|s| s.index.as_str()).collect();
        report("subclass", sub_all, &covered);
        let feat_all: std::collections::BTreeSet<&str> =
            corpus.feats.iter().map(|f| f.index.as_str()).collect();
        report("feat", feat_all, &covered_feats);
        let race_all: std::collections::BTreeSet<&str> =
            corpus.races.iter().map(|r| r.index.as_str()).collect();
        report("race", race_all, &covered_races);
        let sr_all: std::collections::BTreeSet<&str> =
            corpus.subraces.iter().map(|s| s.index.as_str()).collect();
        report("subrace", sr_all, &covered_races);
    }
    if failures > 0 {
        anyhow::bail!("suite: {failures} spec(s) failed");
    }
    Ok(())
}

/// Field-by-field sheet diff (both parsed as Character first, so absent
/// optional fields normalize away). String arrays compare as multisets.
pub fn diff(a: &Path, b: &Path) -> anyhow::Result<()> {
    let va = read_sheet(a)?;
    let vb = read_sheet(b)?;
    let mut out = Vec::new();
    walk("", &va, &vb, &mut out);
    if out.is_empty() {
        println!("sheets identical");
        Ok(())
    } else {
        for d in &out {
            println!("diff: {d}");
        }
        anyhow::bail!("{} differing fields", out.len());
    }
}

fn read_sheet(p: &Path) -> anyhow::Result<serde_json::Value> {
    let text = fs::read_to_string(p).with_context(|| format!("reading {p:?}"))?;
    let de = &mut serde_json::Deserializer::from_str(&text);
    let c: blackletter_types::Character = serde_path_to_error::deserialize(de)
        .map_err(|e| anyhow::anyhow!("{}: {}", e.path(), e))
        .with_context(|| format!("{p:?} is not a character sheet"))?;
    Ok(serde_json::to_value(&c)?)
}

fn short(v: &serde_json::Value) -> String {
    let s = v.to_string();
    if s.len() > 60 {
        format!("{}…", &s[..60])
    } else {
        s
    }
}

fn all_strings(v: &serde_json::Value) -> bool {
    v.as_array()
        .is_some_and(|a| a.iter().all(|e| e.is_string()))
}

fn walk(path: &str, a: &serde_json::Value, b: &serde_json::Value, out: &mut Vec<String>) {
    use serde_json::Value as V;
    match (a, b) {
        (V::Object(x), V::Object(y)) => {
            for k in x
                .keys()
                .chain(y.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                let (l, r) = (x.get(k).unwrap_or(&V::Null), y.get(k).unwrap_or(&V::Null));
                walk(&format!("{path}.{k}"), l, r, out);
            }
        }
        (V::Array(x), V::Array(y)) if all_strings(a) && all_strings(b) => {
            let (mut x, mut y) = (x.clone(), y.clone());
            x.sort_by_key(ToString::to_string);
            y.sort_by_key(ToString::to_string);
            if x != y {
                out.push(format!("{path}: {:?} vs {:?}", short(a), short(b)));
            }
        }
        (V::Array(x), V::Array(y)) => {
            if x.len() != y.len() {
                out.push(format!("{path}: len {} vs {}", x.len(), y.len()));
            }
            for i in 0..x.len().min(y.len()) {
                walk(&format!("{path}[{i}]"), &x[i], &y[i], out);
            }
        }
        _ => {
            if a != b {
                out.push(format!("{path}: {} vs {}", short(a), short(b)));
            }
        }
    }
}
