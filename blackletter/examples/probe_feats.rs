//! One-shot probe (untracked): user-corpus feats load and grant.
use blackletter_types::database::corpus::Corpus;
use blackletter_types::sheet::feat::Feat;
use blackletter_types::{
    AbilityScores, Character, HitPoints, ability_score::AbilityScore, class::ClassType,
};
use std::path::PathBuf;

fn main() {
    let mut corpus = Corpus::load_vendored().expect("vendored corpus");
    let dir = PathBuf::from(std::env::var("HOME").unwrap()).join(".config/blackletter/corpus");
    corpus.merge_dir(&dir).expect("user pack merges");
    println!("corpus feats: {}", corpus.feats.len());
    let mut missing = Vec::new();
    for idx in [
        "chef",
        "crusher",
        "telekinetic",
        "fey-touched",
        "bountiful-luck",
        "elven-accuracy",
        "prodigy",
        "squat-nimbleness",
        "wood-elf-magic",
        "metamagic-adept",
        "artificer-initiate",
        "grappler",
    ] {
        if corpus.feats.iter().all(|f| f.index != idx) {
            missing.push(idx);
        }
    }
    if !missing.is_empty() {
        println!("MISSING: {missing:?}");
        std::process::exit(1);
    }
    // Prereq text survived in desc.
    let ea = corpus
        .feats
        .iter()
        .find(|f| f.index == "eldritch-adept")
        .unwrap();
    assert!(
        ea.desc[0].starts_with("Prerequisite:"),
        "eldritch-adept prereq: {:?}",
        ea.desc[0]
    );
    let bb = corpus
        .feats
        .iter()
        .find(|f| f.index == "bountiful-luck")
        .unwrap();
    assert!(
        bb.desc[0].contains("Halfling"),
        "bountiful-luck prereq: {:?}",
        bb.desc[0]
    );

    // Grant path: fighter 3 -> 4 via the real level-up flow, ASI taken as a feat.
    let mut c = Character::new(
        "Probe".into(),
        3,
        HitPoints {
            current: 20,
            max: 20,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Fighter,
        AbilityScores {
            str: AbilityScore::new(10, 0),
            dex: AbilityScore::new(16, 0),
            con: AbilityScore::new(14, 0),
            int: AbilityScore::new(10, 0),
            wis: AbilityScore::new(12, 0),
            cha: AbilityScore::new(10, 0),
        },
    );
    let plan =
        blackletter_types::sheet::levelup::plan_level_up(&corpus, &ClassType::Fighter, 3, None, 2)
            .expect("plan L4");
    assert!(plan.asi_points > 0, "L4 plan should grant ASI");
    assert!(c.apply_level_up(0, &plan, 7, &[], None), "apply L4");
    let dbf = corpus
        .feats
        .iter()
        .find(|f| f.index == "telekinetic")
        .unwrap();
    let feat = Feat::try_from_database(dbf.clone());
    c.add_feat(feat);
    c.tag_level_feat(0, 4, "Telekinetic");
    assert!(
        c.feats.iter().any(|f| f.name == "Telekinetic"),
        "feat not on sheet"
    );
    let g = c
        .level_grants
        .iter()
        .find(|g| g.level == 4)
        .expect("L4 grant");
    assert_eq!(
        g.feat.as_deref(),
        Some("Telekinetic"),
        "ledger feat: {:?}",
        g.feat
    );
    println!("grant ok: {} feats on sheet, ledger tagged", c.feats.len());
    println!("ALL FEATS OK");
}
