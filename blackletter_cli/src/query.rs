//! Corpus query commands: answer the questions the resolver errors make
//! you ask anyway — "is this spell anywhere, and who gets it", "what's
//! on the bard list", "what skills can this class pick".

use blackletter_types::database::corpus::Corpus;

fn contains(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.to_lowercase())
}

/// Wiki query: the GUI's DSL answered headlessly, over the SRD plus
/// any packs. Text rows by default; `--json` for agents.
pub fn wiki(
    c: &Corpus,
    text: &str,
    json: bool,
    campaign: Option<&blackletter_types::campaign::CampaignIndex>,
) -> anyhow::Result<()> {
    use blackletter_types::library::Library;
    use blackletter_types::wiki::{WikiIndex, apply, parse_dsl};
    let lib = Library::default();
    let index = WikiIndex::build(c, &lib, campaign);
    let filter = parse_dsl(text).map_err(|e| anyhow::anyhow!("query: {}", e.message))?;
    if filter.lens.is_some() {
        anyhow::bail!("owned:/eligible: need an open character sheet — GUI-only lens");
    }
    let hits = apply(&index, &filter, None);
    if json {
        let rows: Vec<_> = hits
            .iter()
            .map(|&i| {
                let r = index.row(i);
                serde_json::json!({
                    "kind": r.id.kind.label(),
                    "index": r.id.index,
                    "name": r.entry.name(),
                    "summary": r.entry.summary(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        for &i in &hits {
            let r = index.row(i);
            println!(
                "{:<10} {:<30} {}",
                r.id.kind.label(),
                r.id.index,
                r.entry.summary()
            );
        }
        eprintln!("{} matches", hits.len());
    }
    Ok(())
}

/// B3: print one campaign note's body. TARGET is `<kind>:<note path>`
/// as listed by `wiki query --vault`; the kind must be a campaign kind
/// (Item is shared between the corpus and the vault).
pub fn wiki_show(
    ci: &blackletter_types::campaign::CampaignIndex,
    target: &str,
) -> anyhow::Result<()> {
    use blackletter_types::wiki::WikiKind;
    let (kind_s, path) = target.split_once(':').ok_or_else(|| {
        anyhow::anyhow!("show wants <kind>:<note path>, e.g. character:Endara/Wash.md")
    })?;
    let Some(kind) = WikiKind::from_key(kind_s) else {
        anyhow::bail!("unknown kind {kind_s:?} in {target:?}");
    };
    if !kind.is_campaign() && kind != WikiKind::Item {
        anyhow::bail!(
            "show reads campaign notes; {kind:?} rows come from the corpus — use `wiki query`"
        );
    }
    let Some(note) = ci.note_at(path) else {
        anyhow::bail!("no campaign note {path:?} in this vault");
    };
    let Some(body) = ci.body(note) else {
        anyhow::bail!("note body unreadable: {path}");
    };
    print!("{body}");
    Ok(())
}

pub fn lookup(c: &Corpus, term: &str) {
    for line in lookup_lines(c, term) {
        println!("{line}");
    }
}

/// The lookup rows as text lines — shared by the CLI print and the MCP
/// `lookup` tool.
pub fn lookup_lines(c: &Corpus, term: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut note = |h: String| out.push(h);
    for s in &c.spells {
        if contains(&s.index, term) || contains(&s.name, term) {
            let cls: Vec<&str> = s.classes.iter().map(|c| c.index.as_str()).collect();
            note(format!(
                "spell      {:<28} L{:<2} [{}]",
                s.index,
                s.level,
                cls.join(",")
            ));
        }
    }
    for f in &c.features {
        if contains(&f.index, term) || contains(&f.name, term) {
            let owner = f
                .subclass
                .as_ref()
                .map(|s| s.index.clone())
                .or_else(|| f.class.as_ref().map(|c| c.index.clone()))
                .unwrap_or_default();
            note(format!(
                "feature    {:<28} L{:<2} {}",
                f.index, f.level, owner
            ));
        }
    }
    for f in &c.feats {
        if contains(&f.index, term) || contains(&f.name, term) {
            note(format!("feat       {:<28} {}", f.index, f.name));
        }
    }
    for s in &c.subclasses {
        if contains(&s.index, term) || contains(&s.name, term) {
            note(format!(
                "subclass   {:<28} class {} ({})",
                s.index, s.class.index, s.subclass_flavor
            ));
        }
    }
    for cl in &c.classes {
        if contains(&cl.index, term) || contains(&cl.name, term) {
            note(format!(
                "class      {:<28} d{} {} subclass(es)",
                cl.index,
                cl.hit_die,
                cl.subclasses.len()
            ));
        }
    }
    for r in &c.races {
        if contains(&r.index, term) || contains(&r.name, term) {
            note(format!("race       {:<28} {}", r.index, r.name));
        }
    }
    for s in &c.subraces {
        if contains(&s.index, term) || contains(&s.name, term) {
            note(format!("subrace    {:<28} race {}", s.index, s.race.index));
        }
    }
    for b in &c.backgrounds {
        if contains(&b.index, term) || contains(&b.name, term) {
            note(format!("background {:<28} {}", b.index, b.name));
        }
    }
    for e in &c.items {
        if contains(&e.index, term) || contains(&e.name, term) {
            note(format!("equipment  {:<28} {}", e.index, e.name));
        }
    }
    if out.is_empty() {
        out.push(format!("no corpus rows match {term:?}"));
    }
    out
}

pub fn spells(
    c: &Corpus,
    class: &str,
    max_level: Option<i64>,
    exclude: &[String],
) -> anyhow::Result<()> {
    print!("{}", spells_text(c, class, max_level, exclude)?);
    Ok(())
}

/// The class spell list as text — shared by the CLI print and the MCP
/// `spells` tool.
pub fn spells_text(
    c: &Corpus,
    class: &str,
    max_level: Option<i64>,
    exclude: &[String],
) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    anyhow::ensure!(c.class(class).is_some(), "corpus has no class {class:?}");
    let top = max_level.unwrap_or(9).min(9);
    let excluded = |s: &blackletter_types::database::spell::DatabaseSpell| {
        exclude
            .iter()
            .any(|x| contains(&s.index, x) || contains(&s.name, x))
    };
    let mut out = String::new();
    for lvl in 0..=top {
        let mut list: Vec<_> = c
            .class_spell_list(class, lvl)
            .into_iter()
            .filter(|s| !excluded(s))
            .collect();
        list.sort_by(|a, b| a.index.cmp(&b.index));
        if list.is_empty() {
            continue;
        }
        writeln!(out, "--- {class} level {lvl} ---")?;
        for s in list {
            let flags = match (s.concentration, s.ritual) {
                (true, true) => " (con, ritual)",
                (true, false) => " (con)",
                (false, true) => " (ritual)",
                _ => "",
            };
            writeln!(out, "  {:<30} {}{flags}", s.index, s.name)?;
        }
    }
    Ok(out)
}

pub fn skills(c: &Corpus, class: &str) -> anyhow::Result<()> {
    print!("{}", skills_text(c, class)?);
    Ok(())
}

/// The class proficiency prompts as text — shared by the CLI print and
/// the MCP `skills` tool.
pub fn skills_text(c: &Corpus, class: &str) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    let cl = c
        .class(class)
        .ok_or_else(|| anyhow::anyhow!("corpus has no class {class:?}"))?;
    let mut out = String::new();
    for ch in &cl.proficiency_choices {
        writeln!(out, "--- {} (choose {}) ---", ch.desc, ch.choose)?;
        for cand in ch.candidates() {
            writeln!(out, "  {}", cand.index)?;
        }
    }
    if !cl.proficiencies.is_empty() {
        writeln!(out, "--- fixed proficiencies ---")?;
        for p in &cl.proficiencies {
            writeln!(out, "  {}", p.index)?;
        }
    }
    Ok(out)
}
