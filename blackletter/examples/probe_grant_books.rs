//! One-shot probe (untracked): verify XGE + Fizban's pack rows feed the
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

fn sheet(cls: ClassType, lvl: u8) -> Character {
    Character::new(
        "Probe".into(),
        lvl as i64,
        HitPoints {
            current: 20,
            max: 20,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        cls,
        scores(),
    )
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

    // (class, class index, level, subclass index, name, expected features)
    let cases: [(ClassType, &str, u8, &str, &str, &[&str]); 11] = [
        (
            ClassType::Cleric,
            "cleric",
            1,
            "forge",
            "Forge",
            &["Blessing of the Forge", "Add Spells"],
        ),
        (
            ClassType::Cleric,
            "cleric",
            1,
            "grave",
            "Grave",
            &["Circle of Mortality", "Eyes of the Grave"],
        ),
        (
            ClassType::Barbarian,
            "barbarian",
            3,
            "path-of-the-zealot",
            "Path of the Zealot",
            &["Divine Fury", "Warrior of the Gods"],
        ),
        (
            ClassType::Warlock,
            "warlock",
            1,
            "the-hexblade",
            "The Hexblade",
            &["Hexblade's Curse", "Hex Warrior"],
        ),
        (
            ClassType::Ranger,
            "ranger",
            3,
            "gloom-stalker",
            "Gloom Stalker",
            &["Dread Ambusher", "Gloom Stalker Magic"],
        ),
        (
            ClassType::Ranger,
            "ranger",
            3,
            "drakewarden",
            "Drakewarden",
            &["Drake Companion"],
        ),
        (
            ClassType::Monk,
            "monk",
            3,
            "way-of-the-drunken-master",
            "Way of the Drunken Master",
            &["Drunken Technique"],
        ),
        (
            ClassType::Fighter,
            "fighter",
            3,
            "samurai",
            "Samurai",
            &["Fighting Spirit"],
        ),
        (
            ClassType::Paladin,
            "paladin",
            3,
            "oath-of-conquest",
            "Oath of Conquest",
            &["Channel Divinity", "Add Spells"],
        ),
        (
            ClassType::Wizard,
            "wizard",
            2,
            "war-magic",
            "War Magic",
            &["Arcane Deflection", "Tactical Wit"],
        ),
        (
            ClassType::Sorcerer,
            "sorcerer",
            1,
            "shadow-magic",
            "Shadow Magic",
            &["Eyes of the Dark"],
        ),
    ];

    for (ct, cidx, lvl, sub, subname, feats) in cases {
        let plan = plan_level_up(&c, &ct, (lvl - 1) as i64, None, 2)
            .unwrap_or_else(|| panic!("{cidx} L{lvl} plan"));
        let opts: Vec<&str> = plan
            .subclass_options
            .iter()
            .map(|(i, _)| i.as_str())
            .collect();
        want(opts.contains(&sub), &format!("{cidx} L{lvl} offers {sub}"));

        let mut s = sheet(ct.clone(), lvl - 1);
        assert!(
            s.apply_level_up(0, &plan, 7, &[], Some((sub, subname))),
            "{cidx} L{lvl} apply {sub}"
        );
        s.grant_subclass_features(0, &c, cidx, sub, lvl as i64);
        let names: Vec<String> = s.features.inner.iter().map(|f| f.name.clone()).collect();
        for f in feats {
            want(
                names.iter().any(|n| n == *f),
                &format!("{cidx} L{lvl} grants {f}"),
            );
        }
    }

    // XGE/Fizban's spells present in the merged corpus.
    for sp in [
        "absorb-elements",
        "tensers-transformation",
        "ashardalons-stride",
        "summon-draconic-spirit",
    ] {
        want(c.spell(sp).is_some(), &format!("spell {sp} indexed"));
    }

    if bad > 0 {
        println!("PROBLEMS: {bad}");
        std::process::exit(1);
    }
    println!("ALL BOOK GRANTS OK");
}
