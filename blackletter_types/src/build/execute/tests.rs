//! Executor tests.

use super::*;
use crate::Item;
use crate::feature::{Effect, Feature};
use std::sync::Arc;

fn test_corpus() -> Arc<Corpus> {
    use crate::database::reference::Edition;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
}

const EVOKER: &str = r#"{
    "name": "Elaria",
    "race": "elf",
    "subrace": "high-elf",
    "background": "acolyte",
    "classes": [{"class": "wizard", "levels": 5, "subclass": "evocation"}],
    "scores": {"str": 8, "dex": 14, "con": 12, "int": 16, "wis": 13, "cha": 10},
    "choices": {
        "skills": ["arcana", "history"],
        "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
    },
    "spells": {
        "cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
        "known": ["magic-missile", "shield", "detect-magic", "burning-hands",
                  "charm-person", "feather-fall", "identify", "mirror-image",
                  "misty-step", "ray-of-enfeeblement", "web", "fireball",
                  "fly", "counterspell"]
    },
    "progression": {"hp": "fixed", "levels": [{"level": 4, "feat": "grappler"}]}
}"#;

fn spec(json: &str) -> BuildSpec {
    serde_json::from_str(json).expect("spec parses")
}

mod gear;
mod grants;
mod levels;
mod rest;
mod spells;
mod validation;
