//! Executor tests: the spells slice.

use super::*;

#[test]
fn evoker_wizard_level_five_builds_end_to_end() {
    let c = execute_build(&test_corpus(), &spec(EVOKER), None).expect("builds");
    assert_eq!(c.name, "Elaria");
    assert_eq!(c.classes.classes[0].get_level(), 5);
    assert_eq!(c.classes.classes[0].subclass, "evocation");
    // HP: 6+2 at L1, then fixed 3+1+2 per level.
    assert_eq!(c.health.max, 27, "hp {}", c.health.max); // CON 12 => +1
    assert_eq!(c.skills.proficiency_bonus, 3);
    // Level-5 full-caster slots: 4/3/2, no 4th+.
    assert!(c.meters.meters.contains_key("spell_slot_3"));
    assert!(!c.meters.meters.contains_key("spell_slot_4"));
    // Subclass features landed.
    assert!(
        c.has_grant("Sculpt Spells"),
        "grants: {:?}",
        c.features.inner.iter().map(|f| &f.name).collect::<Vec<_>>()
    );
    // Feat at 4 (SRD feats table only carries Grappler — the one
    // feat the 2014 SRD corpus actually has).
    assert!(c.has_grant("Grappler"));
    // Provenance: one ledger entry per level entered.
    assert_eq!(c.level_grants.len(), 4);
    assert!(
        c.level_grants
            .iter()
            .any(|g| g.level == 4 && g.feat.as_deref() == Some("Grappler"))
    );
    // Spells: 4 cantrips + 14 known.
    assert_eq!(
        c.spells.spells.len(),
        18,
        "spells: {:?}",
        c.spells.spells.keys()
    );
    assert!(
        !c.spells.spells["Fireball"].prepared,
        "wizard spellbook entries stay unprepared"
    );
    // Race languages landed on the sheet.
    assert!(c.languages.languages.contains(&Language::Elvish));
}

#[test]
fn modeled_replacement_swaps_and_survives_the_round_trip() {
    // A Clockwork-Soul-shaped subclass: clone the Fiend's real
    // expanded table onto a name the grants table models, so the
    // positive swap path (validate -> apply -> record -> reconstruct)
    // runs end to end without shipping homebrew in the SRD pack.
    let mut corpus = Corpus::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
        crate::database::reference::Edition::Y2014,
    )
    .expect("vendored corpus loads");
    let mut sub = corpus
        .subclasses
        .iter()
        .find(|x| x.index == "fiend")
        .expect("fiend")
        .clone();
    sub.index = "clockwork-soul".into();
    sub.name = "Clockwork Soul".into();
    corpus.subclasses.push(sub);
    if let Some(warlock) = corpus.classes.iter_mut().find(|x| x.index == "warlock") {
        warlock
            .subclasses
            .push(crate::database::reference::Reference {
                index: "clockwork-soul".into(),
                name: "Clockwork Soul".into(),
                url: String::new(),
            });
    }
    // The subclass prompt reads Levels rows: clone the Fiend's rows
    // under the new subclass key so the option resolves at level 1.
    let fiend_rows: Vec<_> = corpus
        .levels
        .iter()
        .filter(|l| l.subclass.as_ref().is_some_and(|r| r.index == "fiend"))
        .cloned()
        .collect();
    for mut row in fiend_rows {
        if let Some(r) = row.subclass.as_mut() {
            r.index = "clockwork-soul".into();
            r.name = "Clockwork Soul".into();
        }
        corpus.levels.push(row);
    }
    corpus.build_indexes();
    let corpus = Arc::new(corpus);
    let s = spec(
        r#"{
        "name": "Gearheart",
        "race": "human",
        "background": "acolyte",
        "classes": [{"class": "warlock", "levels": 2, "subclass": "clockwork-soul"}],
        "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 16},
        "choices": {
            "skills": ["arcana", "deception"],
            "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
        },
        "spells": {
            "cantrips": ["eldritch-blast", "minor-illusion"],
            "known": ["charm-person", "hellish-rebuke", "unseen-servant"],
            "replacements": [{"from": "burning-hands", "to": "expeditious-retreat"}]
        },
        "progression": {"hp": "fixed", "levels": [{"level": 2, "features": ["eldritch invocation: agonizing blast"]}]}
    }"#,
    );
    let c = execute_build(&corpus, &s, None).expect("builds");
    let names = c.spells.spells.keys().cloned().collect::<Vec<_>>();
    assert!(
        c.spells.spells.contains_key("Expeditious Retreat"),
        "replacement learned: {names:?}"
    );
    assert!(
        !c.spells.spells.contains_key("Burning Hands"),
        "table spell swapped out: {names:?}"
    );
    assert_eq!(
        c.expanded_swaps,
        vec![crate::sheet::ExpandedSwap {
            from: "Burning Hands".into(),
            to: "expeditious-retreat".into(),
        }],
        "the swap is recorded on the sheet"
    );
    // Reconstruction carries the swap back into the spec, and the
    // replacement spell is NOT double-counted as a known pick.
    let rec = spec_from_sheet(&corpus, &c).expect("reconstructs");
    assert_eq!(rec.spells.replacements.len(), 1);
    assert_eq!(rec.spells.replacements[0].to, "expeditious-retreat");
    assert!(
        !rec.spells
            .known
            .iter()
            .any(|k| k.eq_ignore_ascii_case("expeditious-retreat")
                || k.eq_ignore_ascii_case("expeditious retreat")),
        "known: {:?}",
        rec.spells.known
    );
    let sheet2 = execute_build(&corpus, &rec, Some(7)).expect("rebuilds");
    let d = crate::sheet::diff::diff_characters(&c, &sheet2);
    assert!(d.is_empty(), "rebuild matches: {d:?}");
}

#[test]
fn expanded_table_spells_are_eligible_known_picks() {
    // XGE p.74: an expanded list's spells "count as warlock spells
    // for you". Command is on the Fiend table but NOT the SRD
    // warlock list — it must still be a legal known pick.
    let s = spec(
        r#"{
        "name": "Tablepick",
        "race": "human",
        "background": "acolyte",
        "classes": [{"class": "warlock", "levels": 2, "subclass": "fiend"}],
        "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 16},
        "choices": {
            "skills": ["arcana", "deception"],
            "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
        },
        "spells": {
            "cantrips": ["eldritch-blast", "minor-illusion"],
            "known": ["charm-person", "command", "unseen-servant"]
        },
        "progression": {"hp": "fixed", "levels": [{"level": 2, "features": ["eldritch invocation: agonizing blast"]}]}
    }"#,
    );
    let c = execute_build(&test_corpus(), &s, None).expect("builds");
    assert!(
        c.spells.spells.contains_key("Command"),
        "{:?}",
        c.spells.spells.keys()
    );
}

#[test]
fn arcanum_from_expanded_table_builds() {
    // Genie's wish at 9th is the poster case (TCE), and no SRD
    // expanded table carries a 6th+ spell — so clone the Fiend's
    // rows under a Genie-shaped subclass whose table grants wish,
    // exactly like the clockwork-soul clone test above.
    let mut corpus = Corpus::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
        crate::database::reference::Edition::Y2014,
    )
    .expect("vendored corpus loads");
    let mut sub = corpus
        .subclasses
        .iter()
        .find(|x| x.index == "fiend")
        .expect("fiend")
        .clone();
    sub.index = "the-genie".into();
    sub.name = "The Genie".into();
    sub.spells = vec![crate::database::subclass::DatabaseSubclassSpell {
        prerequisites: vec![
            crate::database::subclass::DatabaseSubclassSpellPrerequisite {
                index: "warlock-9".into(),
                prereq_type: "level".into(),
                name: "Warlock 9".into(),
                url: String::new(),
            },
        ],
        spell: crate::database::reference::Reference {
            index: "wish".into(),
            name: "Wish".into(),
            url: String::new(),
        },
    }];
    corpus.subclasses.push(sub);
    if let Some(warlock) = corpus.classes.iter_mut().find(|x| x.index == "warlock") {
        warlock
            .subclasses
            .push(crate::database::reference::Reference {
                index: "the-genie".into(),
                name: "The Genie".into(),
                url: String::new(),
            });
    }
    let fiend_rows: Vec<_> = corpus
        .levels
        .iter()
        .filter(|l| l.subclass.as_ref().is_some_and(|r| r.index == "fiend"))
        .cloned()
        .collect();
    for mut row in fiend_rows {
        if let Some(r) = row.subclass.as_mut() {
            r.index = "the-genie".into();
            r.name = "The Genie".into();
        }
        corpus.levels.push(row);
    }
    corpus.build_indexes();
    let corpus = Arc::new(corpus);
    let l9: Vec<String> = corpus
        .class_spell_list_with_expanded("warlock", Some("the-genie"), 9)
        .into_iter()
        .map(|s| s.index.clone())
        .collect();
    assert!(l9.contains(&"wish".to_string()), "helper: {l9:?}");
    assert!(
        !corpus
            .class_spell_list("warlock", 9)
            .iter()
            .any(|s| s.index == "wish"),
        "wish is table-only for this warlock"
    );
    let s = spec(
        r#"{
        "name": "Arcafire",
        "race": "human",
        "background": "acolyte",
        "classes": [{"class": "warlock", "levels": 17, "subclass": "the-genie"}],
        "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 18},
        "choices": {
            "skills": ["arcana", "deception"],
            "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
        },
        "spells": {
            "cantrips": ["eldritch-blast", "minor-illusion", "mage-hand", "prestidigitation"],
            "known": ["charm-person", "chill-touch", "enthrall", "hellish-rebuke", "misty-step",
                      "ray-of-enfeeblement", "suggestion", "shatter", "unseen-servant",
                      "expeditious-retreat", "invisibility", "hold-person", "hypnotic-pattern",
                      "counterspell"],
            "mystic_arcanum": ["eyebite", "plane-shift", "glibness", "wish"]
        },
        "progression": {"hp": "fixed", "levels": [
            {"level": 2, "features": ["eldritch invocation: agonizing blast", "eldritch invocation: eldritch sight"]},
            {"level": 4, "asi": {"cha": 1, "con": 1}},
            {"level": 5, "features": ["eldritch invocation: thirsting blade"]},
            {"level": 7, "features": ["eldritch invocation: eyes of the rune keeper"]},
            {"level": 8, "asi": {"con": 2}},
            {"level": 9, "features": ["eldritch invocation: fiendish vigor"]},
            {"level": 11, "features": ["eldritch invocation: mask of many faces"]},
            {"level": 12, "asi": {"con": 2}},
            {"level": 15, "features": ["eldritch invocation: devil's sight"]},
            {"level": 16, "asi": {"dex": 1, "wis": 1}}
        ]}
    }"#,
    );
    let c = execute_build(&corpus, &s, None).expect("builds");
    assert!(
        c.spells.spells.contains_key("Wish"),
        "{:?}",
        c.spells.spells.keys()
    );
    assert!(c.meters.meters.contains_key("mystic_arcanum_wish"));
}

#[test]
fn bad_arcanum_reports_in_validation_not_mid_executor() {
    // The whole point of mirroring the arcanum checks in
    // validate_spec: a bad pick surfaces with the other spec
    // problems in ONE pass instead of aborting the executor.
    let s = spec(
        r#"{
        "name": "Misarc",
        "race": "human",
        "background": "acolyte",
        "classes": [{"class": "warlock", "levels": 11, "subclass": "fiend"}],
        "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 17},
        "choices": {
            "skills": ["arcana", "deception"],
            "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
        },
        "spells": {
            "cantrips": ["eldritch-blast", "minor-illusion", "mage-hand", "prestidigitation"],
            "known": ["armor-of-agathys", "charm-person", "hex", "shatter", "unseen-servant",
                      "expeditious-retreat", "invisibility", "hold-person", "hypnotic-pattern",
                      "counterspell", "dispel-magic"],
            "mystic_arcanum": ["forcecage"]
        },
        "progression": {"hp": "fixed", "levels": [
            {"level": 2, "features": ["eldritch invocation: agonizing blast", "eldritch invocation: eldritch sight"]},
            {"level": 4, "asi": {"cha": 1, "con": 1}},
            {"level": 5, "features": ["eldritch invocation: thirsting blade"]},
            {"level": 7, "features": ["eldritch invocation: eyes of the rune keeper"]},
            {"level": 8, "asi": {"con": 2}},
            {"level": 9, "features": ["eldritch invocation: fiendish vigor"]},
            {"level": 11, "features": ["eldritch invocation: mask of many faces"]}
        ]}
    }"#,
    );
    let errs = crate::build::validate::validate_spec(&test_corpus(), &s);
    assert!(
        errs.iter()
            .any(|e| e.contains("Mystic Arcanum pick 0 must be a level-6 spell")),
        "{errs:?}"
    );
}

#[test]
fn replacements_refuse_subclasses_without_a_modeled_rule() {
    // The Fiend's expanded table is real (SRD), but its "swap a
    // table spell when you gain a level" prose has no grant entry —
    // the executor must refuse rather than invent a legality rule.
    let s = spec(
        r#"{
        "name": "Refuser",
        "race": "human",
        "background": "acolyte",
        "classes": [{"class": "warlock", "levels": 2, "subclass": "fiend"}],
        "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 16},
        "choices": {
            "skills": ["arcana", "deception"],
            "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
        },
        "spells": {
            "cantrips": ["eldritch-blast", "minor-illusion"],
            "known": ["charm-person", "unseen-servant", "expeditious-retreat"],
            "replacements": [{"from": "burning-hands", "to": "command"}]
        },
        "progression": {"hp": "fixed", "levels": [{"level": 2, "features": ["eldritch invocation: agonizing blast"]}]}
    }"#,
    );
    let e = execute_build(&test_corpus(), &s, None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("no modeled replacement rule"), "{e}");
}
