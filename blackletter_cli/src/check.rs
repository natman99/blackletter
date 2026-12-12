//! `check` — validate JSON against the typed structs (plan Task 3).
//!
//! Two modes:
//! - file/dir: parse each file into the kind's typed struct. Kind is
//!   explicit (`--as`) or inferred for character sheets.
//! - `--pack <dir>`: validate a corpus content pack — every present
//!   `5e-SRD-*.json` parses into its database row type, the pack merges
//!   over the vendored SRD, and a reference-integrity sweep reports
//!   dangling/duplicate indexes.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use blackletter_types::database::{
    background::Background,
    class::DatabaseClass,
    companion::DatabaseCompanion,
    condition::Condition,
    corpus::Corpus,
    feat::DatabaseFeat,
    feature::DatabaseFeature,
    item::Equipment,
    level::DatabaseLevel,
    monster::DatabaseMonster,
    race::{DatabaseSubrace, Race},
    spell::DatabaseSpell,
    subclass::DatabaseSubclass,
    traits::Trait as DatabaseTrait,
};
use serde::de::DeserializeOwned;

use crate::kinds::{self, Kind};

pub fn run(paths: &[PathBuf], kind: Option<Kind>, pack: bool) -> anyhow::Result<()> {
    let owned;
    let paths = if pack && paths.is_empty() {
        // `check --pack` with no paths: the SYSTEM corpus dir the app
        // itself merges (same ProjectDirs location as the GUI).
        let dir = directories::ProjectDirs::from("", "", "blackletter")
            .map(|p| p.config_dir().join("corpus"))
            .context("cannot resolve the system corpus dir; pass a path")?;
        anyhow::ensure!(
            dir.is_dir(),
            "no system corpus at {dir:?}; pass a pack dir explicitly"
        );
        owned = vec![dir];
        owned.as_slice()
    } else {
        anyhow::ensure!(!paths.is_empty(), "check: no paths given");
        paths
    };
    let mut failed = false;
    for p in paths {
        let r = if pack {
            check_pack(p)
        } else {
            check_path(p, kind)
        };
        if let Err(e) = r {
            failed = true;
            // `{e:#}` prints the whole anyhow context chain — the inner
            // serde field-path message is the payload of `check`.
            eprintln!("{e:#}");
        }
    }
    if failed {
        bail!("check: failures reported above");
    }
    Ok(())
}

fn check_path(p: &Path, kind: Option<Kind>) -> anyhow::Result<()> {
    if p.is_dir() {
        let mut files: Vec<PathBuf> = fs::read_dir(p)?
            .filter_map(|e| {
                let pb = e.ok()?.path();
                (pb.extension() == Some(std::ffi::OsStr::new("json"))).then_some(pb)
            })
            .collect();
        anyhow::ensure!(!files.is_empty(), "no *.json files in {p:?}");
        files.sort();
        for f in &files {
            check_file(f, kind)?;
        }
        Ok(())
    } else {
        check_file(p, kind)
    }
}

fn check_file(path: &Path, kind: Option<Kind>) -> anyhow::Result<()> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {path:?}"))?;
    let kind = match kind {
        Some(k) => k,
        None => {
            let v: serde_json::Value =
                serde_json::from_str(&text).with_context(|| format!("{path:?}: invalid JSON"))?;
            anyhow::ensure!(
                v.get("classes").is_some() && v.get("ability_scores").is_some(),
                "{path:?}: cannot infer the kind — looks like a character sheet? \
                 otherwise pass --as <kind>"
            );
            Kind::Character
        }
    };
    kinds::parse_json(kind, &text).with_context(|| format!("{path:?} as {kind:?}"))?;
    println!("OK: {path:?} ({kind:?})");
    Ok(())
}

// ---- pack mode ----

/// The corpus-row filenames `Corpus::load`/`merge_dir` recognize, each
/// paired with its row-type parse.
fn pack_files() -> Vec<(&'static str, fn(&Path) -> anyhow::Result<()>)> {
    vec![
        ("5e-SRD-Spells.json", parse_rows::<DatabaseSpell>),
        ("5e-SRD-Equipment.json", parse_rows::<Equipment>),
        ("5e-SRD-Feats.json", parse_rows::<DatabaseFeat>),
        ("5e-SRD-Levels.json", parse_rows::<DatabaseLevel>),
        ("5e-SRD-Features.json", parse_rows::<DatabaseFeature>),
        ("5e-SRD-Races.json", parse_rows::<Race>),
        ("5e-SRD-Subraces.json", parse_rows::<DatabaseSubrace>),
        ("5e-SRD-Classes.json", parse_rows::<DatabaseClass>),
        ("5e-SRD-Subclasses.json", parse_rows::<DatabaseSubclass>),
        ("5e-SRD-Backgrounds.json", parse_rows::<Background>),
        ("5e-SRD-Traits.json", parse_rows::<DatabaseTrait>),
        ("5e-SRD-Conditions.json", parse_rows::<Condition>),
        ("5e-SRD-Monsters.json", parse_rows::<DatabaseMonster>),
        ("5e-SRD-Companions.json", parse_rows::<DatabaseCompanion>),
    ]
}

fn parse_rows<T: DeserializeOwned>(path: &Path) -> anyhow::Result<()> {
    let text = fs::read_to_string(path)?;
    let de = &mut serde_json::Deserializer::from_str(&text);
    let rows: Vec<T> =
        serde_path_to_error::deserialize(de).map_err(|e| anyhow::anyhow!("{}: {}", e.path(), e))?;
    println!("OK: {path:?} ({} rows)", rows.len());
    Ok(())
}

fn check_pack(dir: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        dir.is_dir(),
        "check --pack expects pack directories; {dir:?} is not one"
    );
    let known: Vec<&str> = pack_files().iter().map(|(n, _)| *n).collect();
    let mut parsed = 0;
    for (name, parse) in pack_files() {
        let p = dir.join(name);
        if p.is_file() {
            parse(&p).with_context(|| format!("{p:?}"))?;
            parsed += 1;
        }
    }
    anyhow::ensure!(
        parsed > 0,
        "{dir:?}: no 5e-SRD-*.json corpus-row files found — nothing to check"
    );
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let pb = e.path();
            if pb.extension() == Some(std::ffi::OsStr::new("json"))
                && !known.contains(&pb.file_name().unwrap().to_str().unwrap_or(""))
            {
                eprintln!("note: {pb:?} is not a corpus-row filename; skipped");
            }
        }
    }

    // Merge over the SRD exactly like the app would, then sweep.
    let mut corpus = Corpus::load_vendored().context("loading the vendored SRD")?;
    corpus
        .merge_dir(dir)
        .with_context(|| format!("merging pack {dir:?} over the SRD"))?;
    let findings = integrity_sweep(&corpus);
    if findings.is_empty() {
        println!("OK: pack {dir:?} merges clean; no dangling or duplicate indexes");
        Ok(())
    } else {
        for f in &findings {
            eprintln!("finding: {f}");
        }
        bail!("pack {dir:?}: {} integrity findings", findings.len());
    }
}

/// Reference/duplicate integrity over the merged corpus. Scoped to the
/// tables the SRD actually vendors (proficiency references point at the
/// un-vendored Proficiencies table, so they are deliberately NOT swept).
fn integrity_sweep(c: &Corpus) -> Vec<String> {
    let mut out = Vec::new();

    fn dups<T>(table: &str, rows: &[T], index: fn(&T) -> &str, out: &mut Vec<String>) {
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for r in rows {
            if !seen.insert(index(r)) {
                out.push(format!("duplicate {} index: {}", table, index(r)));
            }
        }
    }
    dups("spell", &c.spells, |e| &e.index, &mut out);
    dups("item", &c.items, |e| &e.index, &mut out);
    dups("feat", &c.feats, |e| &e.index, &mut out);
    dups("feature", &c.features, |e| &e.index, &mut out);
    dups("race", &c.races, |e| &e.index, &mut out);
    dups("subrace", &c.subraces, |e| &e.index, &mut out);
    dups("class", &c.classes, |e| &e.index, &mut out);
    dups("subclass", &c.subclasses, |e| &e.index, &mut out);
    dups("background", &c.backgrounds, |e| &e.index, &mut out);
    dups("trait", &c.traits, |e| &e.index, &mut out);
    dups("condition", &c.conditions, |e| &e.index, &mut out);

    let has_trait = |i: &str| c.traits.iter().any(|t| t.index == i);
    let has_subrace = |i: &str| c.subraces.iter().any(|s| s.index == i);
    let has_race = |i: &str| c.races.iter().any(|r| r.index == i);
    let has_class = |i: &str| c.classes.iter().any(|cl| cl.index == i);
    let has_feature = |i: &str| c.features.iter().any(|f| f.index == i);

    for r in &c.races {
        for t in &r.traits {
            if !has_trait(&t.index) {
                out.push(format!(
                    "race {} references missing trait: {}",
                    r.index, t.index
                ));
            }
        }
        for s in &r.subraces {
            if !has_subrace(&s.index) {
                out.push(format!(
                    "race {} references missing subrace: {}",
                    r.index, s.index
                ));
            }
        }
    }
    // Prefix lint: the corpus index keys on BARE indexes, so a pack row
    // with `classes/x` / `subclasses/x` is silently invisible to the
    // resolver. Name it loudly instead.
    let prefixed = |i: &str| i.contains('/');
    for s in &c.subclasses {
        if prefixed(&s.class.index) {
            out.push(format!(
                "subclass {}: class.index {:?} contains '/' — resolver keys on the \
                 bare index, so this row is invisible; use {:?}",
                s.index,
                s.class.index,
                s.class.index.rsplit('/').next().unwrap_or("")
            ));
        } else if !has_class(&s.class.index) {
            out.push(format!(
                "subclass {} references missing class: {} — it can never be offered",
                s.index, s.class.index
            ));
        }
        // Expanded-spell lint: every spell on a subclass's expanded list
        // must resolve by index, or the grant hard-errors at build time.
        for e in &s.spells {
            if !c.spells.iter().any(|sp| sp.index == e.spell.index) {
                let by_name = c
                    .spells
                    .iter()
                    .find(|sp| {
                        sp.name.eq_ignore_ascii_case(&e.spell.name)
                            || (!e.spell.name.is_empty()
                                && !sp.name.is_empty()
                                && sp
                                    .index
                                    .replace('-', " ")
                                    .eq_ignore_ascii_case(&e.spell.name))
                    })
                    .map(|sp| format!(" (closest: {})", sp.index));
                out.push(format!(
                    "subclass {} expanded spell {:?} does not resolve in the corpus{}",
                    s.index,
                    e.spell.index,
                    by_name.unwrap_or_default()
                ));
            }
        }
    }
    for f in &c.features {
        if let Some(cl) = &f.class
            && prefixed(&cl.index)
        {
            out.push(format!(
                "feature {}: class.index {:?} contains '/' — invisible to the resolver",
                f.index, cl.index
            ));
        }
        if let Some(sc) = &f.subclass
            && prefixed(&sc.index)
        {
            out.push(format!(
                "feature {}: subclass.index {:?} contains '/' — invisible to the resolver",
                f.index, sc.index
            ));
        }
    }
    for l in &c.levels {
        if prefixed(&l.class.index) {
            out.push(format!(
                "level {}: class.index {:?} contains '/' — invisible to the resolver",
                l.index, l.class.index
            ));
        }
        if let Some(s) = &l.subclass
            && prefixed(&s.index)
        {
            out.push(format!(
                "level {}: subclass.index {:?} contains '/' — invisible to the resolver",
                l.index, s.index
            ));
        }
    }
    for s in &c.subraces {
        if !has_race(&s.race.index) {
            out.push(format!(
                "subrace {} references missing race: {}",
                s.index, s.race.index
            ));
        }
        for t in &s.racial_traits {
            if !has_trait(&t.index) {
                out.push(format!(
                    "subrace {} references missing trait: {}",
                    s.index, t.index
                ));
            }
        }
    }
    for cl in &c.classes {
        for s in &cl.subclasses {
            if !has_subrace_or_subclass(&c.subclasses, &s.index) {
                out.push(format!(
                    "class {} references missing subclass: {}",
                    cl.index, s.index
                ));
            }
        }
    }
    for l in &c.levels {
        if !has_class(&l.class.index) {
            out.push(format!(
                "level {} references missing class: {}",
                l.index, l.class.index
            ));
        }
        if let Some(s) = &l.subclass
            && !has_subrace_or_subclass(&c.subclasses, &s.index)
        {
            out.push(format!(
                "level {} references missing subclass: {}",
                l.index, s.index
            ));
        }
        for f in &l.features {
            if !has_feature(&f.index) {
                out.push(format!(
                    "level {} references missing feature: {}",
                    l.index, f.index
                ));
            }
        }
    }
    out
}

fn has_subrace_or_subclass(
    subclasses: &[blackletter_types::database::subclass::DatabaseSubclass],
    index: &str,
) -> bool {
    subclasses.iter().any(|s| s.index == index)
}
