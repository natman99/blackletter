//! One-shot probe (untracked): verify the user pack actually feeds the
//! level-up flow — subclass options at the grant level and feature grants.
use blackletter_types::database::corpus::Corpus;
use blackletter_types::sheet::levelup::plan_level_up;
use blackletter_types::{
    AbilityScores, Character, HitPoints, ability_score::AbilityScore, class::ClassType,
};
use std::path::PathBuf;

fn scores() -> AbilityScores {
    AbilityScores {
        str: AbilityScore::new(10, 0),
        dex: AbilityScore::new(16, 0),
        con: AbilityScore::new(14, 0),
        int: AbilityScore::new(10, 0),
        wis: AbilityScore::new(12, 0),
        cha: AbilityScore::new(10, 0),
    }
}

fn main() {
    let mut c = Corpus::load_vendored().expect("vendored corpus");
    let dir = PathBuf::from(std::env::var("HOME").unwrap()).join(".config/blackletter/corpus");
    c.merge_dir(&dir).expect("user pack merges");
    let mut bad = 0;
    let mut want = |cond: bool, what: &str| {
        println!("{} {}", if cond { "ok  " } else { "FAIL" }, what);
        if !cond {
            bad += 1;
        }
    };

    // --- Ranger level 3: pack subclasses offered, Fey Wanderer grants. ---
    let plan = plan_level_up(&c, &ClassType::Ranger, 2, None, 2).expect("ranger L3 plan");
    let opts: Vec<&str> = plan
        .subclass_options
        .iter()
        .map(|(i, _)| i.as_str())
        .collect();
    want(
        opts.contains(&"fey-wanderer"),
        "ranger L3 offers fey-wanderer",
    );
    want(
        opts.contains(&"swarmkeeper"),
        "ranger L3 offers swarmkeeper",
    );

    let mut sheet = Character::new(
        "Probe Ranger".into(),
        2,
        HitPoints {
            current: 18,
            max: 18,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Ranger,
        scores(),
    );
    assert!(sheet.apply_level_up(0, &plan, 7, &[], Some(("fey-wanderer", "Fey Wanderer"))));
    sheet.grant_subclass_features(0, &c, "ranger", "fey-wanderer", 3);
    let names: Vec<String> = sheet
        .features
        .inner
        .iter()
        .map(|f| f.name.clone())
        .collect();
    for f in [
        "Dreadful Strikes",
        "Fey Wanderer Magic",
        "Otherworldly Glamour",
    ] {
        want(
            names.iter().any(|n| n == f),
            &format!("ranger L3 grants {f}"),
        );
    }
    want(
        sheet.level_grants.iter().any(|g| {
            g.level == 3
                && g.subclass_feature_names.len() == 4
                && g.subclass_feature_names.iter().any(|n| n == "Add Spells")
        }),
        "ledger records 3 features + Add Spells at L3",
    );

    // --- Warlock level 1: patrons offered at 1, Genie grants its kit. ---
    let plan = plan_level_up(&c, &ClassType::Warlock, 0, None, 2).expect("warlock L1 plan");
    let opts: Vec<&str> = plan
        .subclass_options
        .iter()
        .map(|(i, _)| i.as_str())
        .collect();
    want(opts.contains(&"the-genie"), "warlock L1 offers the-genie");
    want(
        opts.contains(&"the-fathomless"),
        "warlock L1 offers the-fathomless",
    );

    let mut wic = Character::new(
        "Probe Warlock".into(),
        0,
        HitPoints {
            current: 0,
            max: 0,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Warlock,
        scores(),
    );
    assert!(wic.apply_level_up(0, &plan, 7, &[], Some(("the-genie", "The Genie"))));
    wic.grant_subclass_features(0, &c, "warlock", "the-genie", 1);
    let names: Vec<String> = wic.features.inner.iter().map(|f| f.name.clone()).collect();
    for f in ["Genie's Vessel", "Add Spells"] {
        want(
            names.iter().any(|n| n == f),
            &format!("warlock L1 grants {f}"),
        );
    }

    // --- Sorcerer L1: hand-made Clockwork Soul still grants. ---
    let plan = plan_level_up(&c, &ClassType::Sorcerer, 0, None, 2).expect("sorcerer L1 plan");
    let opts: Vec<&str> = plan
        .subclass_options
        .iter()
        .map(|(i, _)| i.as_str())
        .collect();
    want(
        opts.contains(&"clockwork-soul"),
        "sorcerer L1 offers clockwork-soul",
    );

    if bad > 0 {
        println!("PROBLEMS: {bad}");
        std::process::exit(1);
    }
    println!("ALL GRANTS OK");
}
