//! One-shot sheet repair for Aldric Underwood (2026-11-29): fill spell
//! descriptions/concentration/ritual flags from the on-disk corpus
//! (vendored SRD + the system pack), add the Font of Magic feature with
//! the sorcery-point meter, add the base Metamagic feature, and backfill
//! Custom(desc) prose on grants the corpus knows. Idempotent.
//!
//! Run: `cargo run -p blackletter --example fix_aldric -- <sheet.json> <pack-dir>`
//! (one-shot probe: reads paths outside the repo, deliberately untracked).

use std::path::PathBuf;

use blackletter_types::{
    Character,
    feature::{Effect, Feature},
    meter::{Meter, RestoreTime},
    sheet::source::Source,
};

fn join(desc: &[String]) -> String {
    desc.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let sheet = PathBuf::from(
        args.next()
            .expect("usage: fix_aldric <sheet.json> <pack-dir>"),
    );
    let pack = PathBuf::from(
        args.next()
            .expect("usage: fix_aldric <sheet.json> <pack-dir>"),
    );

    let mut corpus = blackletter_types::database::corpus::Corpus::load_vendored()?;
    corpus.merge_dir(&pack)?;

    let text = std::fs::read_to_string(&sheet)?;
    let mut c: Character = serde_json::from_str(&text)?;

    // ---- spells: descriptions + concentration/ritual from the corpus ----
    for sp in c.spells.spells.values_mut() {
        match corpus
            .spells
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(&sp.name))
        {
            Some(db) => {
                sp.desc = join(&db.desc);
                sp.concentration = db.concentration;
                sp.ritual = db.ritual;
                println!(
                    "spell {:<28} desc {} chars, conc {}",
                    sp.name,
                    sp.desc.len(),
                    sp.concentration
                );
            }
            None => println!("spell {:<28} NOT IN CORPUS — left as-is", sp.name),
        }
    }

    // ---- Font of Magic: prose + the sorcery-point meter ----
    let sorc_level = c
        .classes
        .classes
        .iter()
        .filter(|cl| cl.class == blackletter_types::class::ClassType::Sorcerer)
        .map(|cl| cl.get_level() as u32)
        .sum::<u32>()
        .max(1);
    let meter = c
        .meters
        .meters
        .get("sorcery_point")
        .cloned()
        .unwrap_or_else(|| {
            let m = Meter::new(
                "sorcery_point".to_string(),
                sorc_level,
                RestoreTime {
                    short_rest: false,
                    long_rest: true,
                },
            );
            c.meters.meters.insert("sorcery_point".into(), m.clone());
            m
        });
    if !c.features.inner.iter().any(|f| f.name == "Font of Magic") {
        let desc = corpus
            .features
            .iter()
            .find(|d| d.name == "Font of Magic")
            .map(|d| join(&d.desc))
            .unwrap_or_default();
        let mut effects = Vec::new();
        if !desc.is_empty() {
            effects.push(Effect::Custom(desc));
        }
        effects.push(Effect::Meter(meter.clone()));
        c.features.inner.push(Feature {
            roll_triggers: Vec::new(),
            name: "Font of Magic".into(),
            source: Some(Source::Single("SRD".into())),
            effects,
        });
        println!("added Font of Magic (meter {})", meter.slot_number);
    } else {
        println!("Font of Magic already present");
    }

    // ---- base Metamagic feature (the options are separate grants) ----
    if !c.features.inner.iter().any(|f| f.name == "Metamagic") {
        let desc = corpus
            .features
            .iter()
            .find(|d| {
                d.name == "Metamagic" && d.class.as_ref().is_some_and(|c| c.name == "Sorcerer")
            })
            .map(|d| join(&d.desc))
            .unwrap_or_default();
        c.features.inner.push(Feature {
            roll_triggers: Vec::new(),
            name: "Metamagic".into(),
            source: Some(Source::Single("SRD".into())),
            effects: if desc.is_empty() {
                Vec::new()
            } else {
                vec![Effect::Custom(desc)]
            },
        });
        println!("added Metamagic");
    } else {
        println!("Metamagic already present");
    }

    // ---- backfill prose on existing grants the corpus knows ----
    for f in &mut c.features.inner {
        if f.effects.iter().any(|e| matches!(e, Effect::Custom(_))) {
            continue;
        }
        if let Some(db) = corpus.features.iter().find(|d| d.name == f.name) {
            let desc = join(&db.desc);
            if !desc.is_empty() {
                f.effects.insert(0, Effect::Custom(desc));
                println!("described grant {}", f.name);
            }
        }
    }

    // ---- save (backup once) ----
    let bak = sheet.with_extension("json.bak-pre-spellfill");
    if !bak.exists() {
        std::fs::copy(&sheet, &bak)?;
        println!("backup: {}", bak.display());
    }
    std::fs::write(&sheet, serde_json::to_string_pretty(&c)?)?;
    println!("wrote {}", sheet.display());
    Ok(())
}
