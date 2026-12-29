//! Wiki index tests.

use super::*;
use crate::database::reference::Edition;
use std::path::Path;

fn fixture() -> (Corpus, Library) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    (
        Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"),
        Library::default(),
    )
}

#[test]
fn index_covers_every_kind() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    let counts = ix.kind_counts();
    assert_eq!(counts[&WikiKind::Spell], 319);
    assert_eq!(counts[&WikiKind::MagicItem], 362);
    assert_eq!(counts[&WikiKind::Skill], 18);
    assert_eq!(counts[&WikiKind::RuleSection], 33);
    assert_eq!(counts[&WikiKind::Condition], 15);
    assert_eq!(counts[&WikiKind::Feature], 407);
    assert!(ix.find(WikiKind::Spell, "fireball").is_some());
    assert!(ix.find(WikiKind::MagicItem, "adamantine-armor").is_some());
}

#[test]
fn subclass_feature_lineage_walks_class_and_kit() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    // Draconic Resilience: Class > Sorcerer > Draconic kit
    // (segments outermost-first, the breadcrumb's reading order).
    let i = ix.find(WikiKind::Feature, "draconic-resilience").unwrap();
    let segs = ix.lineage(i);
    assert_eq!(segs.len(), 2, "class tier + kit tier: {segs:?}");
    assert_eq!(segs[0].label, "Sorcerer");
    assert_eq!(segs[0].entry.as_ref().unwrap().0, WikiKind::Class);
    assert_eq!(segs[1].label, "Draconic");
    assert_eq!(segs[1].entry.as_ref().unwrap().1, "draconic");
    // The kit tier lists the whole Draconic kit in level order:
    // Dragon Ancestor (1), Draconic Resilience (1), Elemental
    // Affinity (6), Dragon Wings (14), Draconic Presence (18).
    let kit = &segs[1].siblings;
    let names: Vec<&str> = kit
        .iter()
        .map(|r| ix.row(ix.find(r.0, &r.1).unwrap()).entry.name())
        .collect();
    assert_eq!(
        names,
        vec![
            "Draconic Resilience",
            "Dragon Ancestor",
            "Elemental Affinity",
            "Dragon Wings",
            "Draconic Presence"
        ]
    );
}

#[test]
fn nested_feature_lineages_under_its_parent() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    // Dragon Ancestor (red - fire) nests under the Dragon Ancestor
    // feature, which nests under the Draconic kit, under Sorcerer.
    let i = ix
        .find(WikiKind::Feature, "dragon-ancestor-red---fire-damage")
        .unwrap();
    let segs = ix.lineage(i);
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert_eq!(segs[0].label, "Sorcerer");
    assert_eq!(segs[1].label, "Draconic");
    assert_eq!(segs[2].label, "Dragon Ancestor");
    assert_eq!(segs[2].entry.as_ref().unwrap().1, "dragon-ancestor");
    // The parent tier's siblings are the color variants themselves.
    assert!(segs[2].siblings.len() >= 10);
}

#[test]
fn base_class_feature_gets_a_level_bucket() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    // Wizard level 1: Spellcasting + Arcane Recovery share a Lv 1
    // bucket under Class > Wizard.
    let i = ix.find(WikiKind::Feature, "arcane-recovery").unwrap();
    let segs = ix.lineage(i);
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert_eq!(segs[0].label, "Wizard");
    assert_eq!(segs[1].label, "Lv 1");
    assert!(segs[1].entry.is_none(), "a level bucket is not a row");
    let names: Vec<&str> = segs[1]
        .siblings
        .iter()
        .map(|r| ix.row(ix.find(r.0, &r.1).unwrap()).entry.name())
        .collect();
    assert_eq!(names, vec!["Arcane Recovery", "Spellcasting: Wizard"]);
    // A singleton level (Spell Mastery at 18) gets no bucket —
    // a one-item tier is noise.
    let sm = ix.find(WikiKind::Feature, "spell-mastery").unwrap();
    let segs = ix.lineage(sm);
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].label, "Wizard");
}

#[test]
fn spell_and_subclass_lineage_tiers() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    // Fireball: Evocation > Lv 3.
    let i = ix.find(WikiKind::Spell, "fireball").unwrap();
    let segs = ix.lineage(i);
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert_eq!(segs[0].label, "Evocation");
    assert_eq!(segs[1].label, "Lv 3");
    // The Lv-3 tier stays inside the school: every sibling is an
    // evocation spell at level 3.
    for r in &segs[1].siblings {
        let row = ix.row(ix.find(r.0, &r.1).unwrap());
        assert_eq!(row.facets.spell.as_ref().unwrap().school, "evocation");
        assert_eq!(row.facets.spell.as_ref().unwrap().level, 3);
    }
    assert!(
        segs[1]
            .siblings
            .contains(&(WikiKind::Spell, "fireball".to_string()))
    );
    // Subclass: Draconic's tier is Sorcerer. The SRD carries only
    // one sorcerer subclass, so the tier still names the class but
    // its chevron list holds just the one sibling.
    let sc = ix.find(WikiKind::Subclass, "draconic").unwrap();
    let segs = ix.lineage(sc);
    assert_eq!(segs.len(), 1, "{segs:?}");
    assert_eq!(segs[0].label, "Sorcerer");
    assert_eq!(segs[0].entry.as_ref().unwrap().1, "sorcerer");
    assert_eq!(
        segs[0].siblings,
        vec![(WikiKind::Subclass, "draconic".to_string())]
    );
}

#[test]
fn owned_rows_carry_lineage() {
    let (c, l) = fixture();
    let owned = WikiIndex::build(&c, &l, None).into_owned();
    let i = owned
        .find(WikiKind::Feature, "draconic-resilience")
        .unwrap();
    let segs = &owned.row(i).lineage;
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0].label, "Sorcerer");
    assert_eq!(segs[1].label, "Draconic");
}

/// Monster rows are wiki entries the moment the corpus carries
/// them, so a companion on the sheet can point at its block.
#[test]
fn monster_rows_are_wiki_entries() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    let ri = ix
        .find(WikiKind::Monster, "zombie")
        .expect("zombie indexed");
    let row = ix.row(ri);
    assert_eq!(row.entry.name(), "Zombie");
    // Pins read off the SRD row, not from memory: a Dex-based block
    // prints bare, the passive is the row's own printed value, and
    // CR 0.25 prints as the book's 1/4.
    let detail = row.entry.detail().join("\n");
    for pin in [
        "Medium undead \u{b7} neutral evil",
        "AC 8 \u{b7} 22 hp (3d8+9)",
        "Speed 20 ft.",
        "Immune poison",
        "Condition immune Poisoned",
        "darkvision 60 ft.",
        "passive Perception 8",
        "Challenge 1/4 (50 XP)",
        "Undead Fortitude",
        "Slam",
    ] {
        assert!(detail.contains(pin), "missing {pin:?} in:\n{detail}");
    }
    assert_eq!(
        row.entry.summary(),
        "Medium undead \u{b7} AC 8 \u{b7} 22 hp \u{b7} CR 1/4"
    );
    assert!(matches!(
        find_entry(&c, &l, WikiKind::Monster, "zombie"),
        Some(WikiEntry::Monster(_))
    ));

    // A multi-mode flyer names its modes, and a Dex-based block
    // still prints bare: the SRD imp is AC 13, walk 20 / fly 40.
    let imp = ix.row(ix.find(WikiKind::Monster, "imp").expect("imp indexed"));
    let imp_detail = imp.entry.detail().join("\n");
    for pin in [
        "Tiny fiend (devil) · lawful evil",
        "AC 13 · 10 hp (3d4+3)",
        // BTreeMap order: the row's modes print sorted.
        "fly 40 ft., walk 20 ft.",
        "Immune fire, poison",
        "darkvision 120 ft.",
        "Languages Infernal, Common",
        "Challenge 1 (200 XP)",
    ] {
        assert!(
            imp_detail.contains(pin),
            "missing {pin:?} in:\n{imp_detail}"
        );
    }
}

#[test]
fn spell_links_land_on_classes_and_conditions() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    let fb = ix.row(ix.find(WikiKind::Spell, "fireball").unwrap());
    assert!(
        fb.links_out
            .contains(&(WikiKind::Class, "wizard".to_string()))
    );
    // Backlink: the wizard class page lists fireball among its spells.
    let back = ix.backlinks(&(WikiKind::Class, "wizard".to_string()));
    assert!(back.contains(&(ix.find(WikiKind::Spell, "fireball").unwrap() as u32)));
    // Condition prose scan: `light` mentions blinded/dazzled prose —
    // verify against the actual SRD text, not memory.
    let light = ix.row(ix.find(WikiKind::Spell, "light").unwrap());
    let light_text = light.entry.detail().join(" ").to_ascii_lowercase();
    if light_text.contains("blinded") {
        assert!(
            light
                .links_out
                .contains(&(WikiKind::Condition, "blinded".to_string()))
        );
    }
}

#[test]
fn feature_and_race_links_resolve() {
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    let f = ix.row(ix.find(WikiKind::Feature, "action-surge-1-use").unwrap());
    assert!(
        f.links_out
            .contains(&(WikiKind::Class, "fighter".to_string()))
    );
    let elf = ix.row(ix.find(WikiKind::Race, "elf").unwrap());
    assert!(elf.links_out.iter().any(|(k, _)| *k == WikiKind::Subrace));
    // Every link target resolves to a real row.
    for r in ix.rows() {
        for t in &r.links_out {
            assert!(
                ix.find(t.0, &t.1).is_some(),
                "dangling link {:?} from {}",
                t,
                r.entry.name()
            );
        }
    }
}

#[test]
fn lenses_gate_on_the_open_character() {
    use super::super::filter::apply;
    // eligible:me on a 5th-level wizard: wizard-list spells through
    // 3rd slots in; cleric-only and 9th-level out. owned:me: only
    // what's actually in the spellbook.
    let (c, l) = fixture();
    let ix = WikiIndex::build(&c, &l, None);
    let mut wiz = crate::sheet::Character::default();
    wiz.classes.classes.push(crate::sheet::class::Class::new(
        crate::sheet::class::Level(5),
        "wizard",
    ));
    for n in 1..=3 {
        wiz.meters.meters.insert(
            format!("spell_slot_{n}"),
            crate::sheet::meter::Meter::new(
                format!("spell_slot_{n}"),
                4,
                crate::sheet::meter::RestoreTime::default(),
            ),
        );
    }
    wiz.spells.spells.insert(
        "Acid Arrow".into(),
        crate::sheet::spells::Spell {
            name: "Acid Arrow".into(),
            level: 2,
            ..Default::default()
        },
    );
    let name_of = |i: usize| ix.row(i).entry.name().to_string();
    let mut f = super::super::filter::WikiFilter {
        kinds: vec![WikiKind::Spell],
        lens: Some(super::super::lens::Lens::Eligible),
        ..Default::default()
    };
    let hits: Vec<String> = apply(
        &ix,
        &f,
        Some(super::super::lens::SheetContext {
            c: &wiz,
            lens: super::super::lens::SheetLens::default(),
        }),
    )
    .iter()
    .map(|&i| name_of(i))
    .collect();
    assert!(
        hits.contains(&"Fireball".to_string()),
        "3rd-level wizard spell"
    );
    assert!(!hits.contains(&"Cure Wounds".to_string()), "cleric list");
    assert!(!hits.contains(&"Wish".to_string()), "9th level, no slots");
    f.lens = Some(super::super::lens::Lens::Owned);
    let hits: Vec<String> = apply(
        &ix,
        &f,
        Some(super::super::lens::SheetContext {
            c: &wiz,
            lens: super::super::lens::SheetLens::default(),
        }),
    )
    .iter()
    .map(|&i| name_of(i))
    .collect();
    assert_eq!(hits, vec!["Acid Arrow".to_string()]);
    // A lens with no character in hand matches nothing (the caller
    // explains why; the filter never guesses).
    assert!(apply(&ix, &f, None).is_empty());
}

#[test]
fn pack_rows_are_tagged_pack() {
    // A merged pack row must not wear the SRD badge; the SRD rows
    // around it must not wear the pack badge.
    let (mut c, l) = fixture();
    let dir = std::env::temp_dir().join(format!("bl_wiki_tag_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("5e-SRD-Magic-Items.json"),
        r#"[{"index":"adamantine-armor","name":"Campaign Adamantine","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""}]"#,
    )
    .unwrap();
    c.merge_dir(&dir).expect("pack merges");
    let ix = WikiIndex::build(&c, &l, None);
    let pack = ix
        .find(WikiKind::MagicItem, "adamantine-armor")
        .expect("row");
    assert_eq!(
        ix.row(pack).id.layer,
        super::super::entry::SourceLayer::Pack
    );
    let srd = ix.find(WikiKind::Spell, "acid-arrow").expect("srd row");
    assert_eq!(ix.row(srd).id.layer, super::super::entry::SourceLayer::Srd);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn visibility_tags_stamp_rows_and_gate_the_filter() {
    use super::super::filter::apply;
    // VTT plan Phase 0: a pack sidecar marks a row DM-only; the
    // Player Window stance (visibility:public) must not see it,
    // while the default (DM cockpit) sees everything.
    let (mut c, l) = fixture();
    let dir = std::env::temp_dir().join(format!("bl_wiki_vis_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("visibility.json"),
        r#"[{"index":"acid-arrow","visibility":"dm-only"}]"#,
    )
    .unwrap();
    c.merge_dir(&dir).expect("sidecar merges");
    let ix = WikiIndex::build(&c, &l, None);
    let row = ix.find(WikiKind::Spell, "acid-arrow").expect("row");
    assert_eq!(
        ix.row(row).visibility,
        crate::wiki::entry::Visibility::DmOnly
    );
    let other = ix.find(WikiKind::Spell, "fireball").expect("other row");
    assert_eq!(
        ix.row(other).visibility,
        crate::wiki::entry::Visibility::Public
    );

    // The DSL key drives the gate.
    let f = super::super::dsl::parse_dsl("kind:spell visibility:public").unwrap();
    let hits: Vec<String> = apply(&ix, &f, None)
        .iter()
        .map(|&i| ix.row(i).entry.name().to_string())
        .collect();
    assert!(!hits.contains(&"Acid Arrow".to_string()), "DM-only hidden");
    assert!(hits.contains(&"Fireball".to_string()), "public visible");

    // Default filter (no max_visibility) = DM cockpit: sees all.
    let f_all = super::super::dsl::parse_dsl("kind:spell").unwrap();
    let hits_all: Vec<String> = apply(&ix, &f_all, None)
        .iter()
        .map(|&i| ix.row(i).entry.name().to_string())
        .collect();
    assert!(hits_all.contains(&"Acid Arrow".to_string()));

    // Print round-trip for the new key.
    assert!(super::super::dsl::print_filter(&f).contains("visibility:public"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn library_rows_join_with_custom_prefix() {
    let (c, mut l) = fixture();
    l.spells.insert(
        "Probe Bolt".into(),
        crate::sheet::spells::Spell {
            name: "Probe Bolt".into(),
            level: 2,
            ..Default::default()
        },
    );
    let ix = WikiIndex::build(&c, &l, None);
    let id = ix.find(WikiKind::Spell, "custom:Probe Bolt");
    assert!(id.is_some());
    assert_eq!(
        ix.row(id.unwrap()).id.layer,
        super::super::entry::SourceLayer::Custom
    );
}

#[test]
#[ignore]
fn bench_build_and_query() {
    use super::super::filter::apply_owned;
    use super::super::{OwnedIndex, WikiFilter};
    use std::time::Instant;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let corpus =
        crate::database::corpus::Corpus::load(&dir, crate::database::reference::Edition::Y2014)
            .unwrap();
    let lib = crate::library::Library::default();
    let t = Instant::now();
    let ix = WikiIndex::build(&corpus, &lib, None);
    let n = ix.rows().len();
    eprintln!("build: {:?} for {n} rows", t.elapsed());
    let owned: OwnedIndex = ix.into_owned();
    let f = WikiFilter::default();
    let t = Instant::now();
    for _ in 0..50 {
        let hits = apply_owned(&owned, &f, None);
        std::hint::black_box(hits.len());
    }
    eprintln!("apply default x50: {:?}", t.elapsed());
    let mut f2 = WikiFilter::default();
    f2.text = vec!["fire".into(), "ba".into()];
    let t = Instant::now();
    for _ in 0..50 {
        let hits = apply_owned(&owned, &f2, None);
        std::hint::black_box(hits.len());
    }
    eprintln!("apply text x50: {:?}", t.elapsed());
}
