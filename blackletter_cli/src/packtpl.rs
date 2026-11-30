//! `pack-template` — starter skeletons for corpus pack rows. The
//! Database* row types mirror the SRD JSON verbatim (no schemars derive),
//! so `schema`/`template` can't emit them; these hand-written skeletons
//! carry every REQUIRED field pre-filled, which is where hand-authored
//! pack rows keep tripping (school-as-struct, ritual, casting_time,
//! bare V/S/M components, cumulative Levels columns).

use clap::ValueEnum;

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum PackRowKind {
    Spell,
    Levels,
    Feature,
    Feat,
    Subclass,
    Class,
    Background,
    Race,
    Trait,
}

pub fn template(kind: PackRowKind) -> &'static str {
    match kind {
        PackRowKind::Spell => {
            r#"{
  "index": "my-spell",
  "name": "My Spell",
  "desc": ["What it does."],
  "higher_level": [],
  "range": "60 feet",
  "components": ["V", "S", "M"],
  "material": "the material text, if M (components stay bare V/S/M)",
  "ritual": false,
  "duration": "Instantaneous",
  "concentration": false,
  "casting_time": "1 action",
  "level": 1,
  "school": {"index": "evocation", "name": "Evocation", "url": "/api/2014/magic-schools/evocation"},
  "classes": [{"index": "wizard", "name": "Wizard", "url": "/api/2014/classes/wizard"}],
  "subclasses": [],
  "url": "/api/2014/spells/my-spell"
}
// attack-roll spells: add "attack_type": "ranged" and NO "dc";
// save spells: "dc": {"dc_type": "spell-ability", "success": "half"}."#
        }
        PackRowKind::Levels => {
            r#"{
  "index": "myclass-3",
  "class": {"index": "myclass", "name": "My Class", "url": "/api/2014/classes/myclass"},
  "subclass": null,
  "level": 3,
  "ability_score_bonuses": 0,
  "features": [{"index": "my-feature", "name": "My Feature", "url": "/api/2014/features/my-feature"}],
  "spellcasting": {
    "cantrips_known": 2,
    "level": 3,
    "prepared_spellcasting": null,
    "spells_known": null,
    "spell_slots_level_1": 2, "spell_slots_level_2": 0, "spell_slots_level_3": 0,
    "spell_slots_level_4": 0, "spell_slots_level_5": 0, "spell_slots_level_6": null,
    "spell_slots_level_7": null, "spell_slots_level_8": null, "spell_slots_level_9": null
  },
  "subclass_features": []
}
// ability_score_bonuses, cantrips_known and spells_known are CUMULATIVE
// across the class's 20 rows; non-monotonic ASI columns panic the engine."#
        }
        PackRowKind::Feature => {
            r#"{
  "index": "my-feature",
  "name": "My Feature",
  "class": {"index": "myclass", "name": "My Class", "url": "/api/2014/classes/myclass"},
  "subclass": null,
  "level": 3,
  "desc": ["Feature text."]
}
// class.index must be the BARE index — never "classes/myclass"."#
        }
        PackRowKind::Feat => {
            r#"{
  "index": "my-feat",
  "name": "My Feat",
  "prerequisites": [],
  "desc": ["Feat text."],
  "effects": [{"AbilityScoreBonus": {"score": "Wis", "bonus": 1}}]
}
// effects is the pack-only seam: AbilityScoreBonus / InitiativeBonus /
// HealthBonusPerLevel / Meter. prerequisites models ability minimums
// only; other gates go in the first desc line."#
        }
        PackRowKind::Subclass => {
            r#"{
  "index": "my-subclass",
  "name": "My Subclass",
  "class": {"index": "myclass", "name": "My Class", "url": "/api/2014/classes/myclass"},
  "subclass_flavor": "Martial Archetype",
  "desc": ["Flavor."],
  "url": "/api/2014/subclasses/my-subclass"
}
// also add Levels rows keyed (class, subclass) at the grant levels; the
// class row's subclasses array is auto-linked at merge, but the class
// row must exist with the BARE index."#
        }
        PackRowKind::Class => {
            r#"{
  "index": "myclass",
  "name": "My Class",
  "hit_die": 8,
  "proficiency_choices": [{
    "desc": "Choose two from ...",
    "choose": 2,
    "type": "proficiencies",
    "from": {"option_set_type": "options_array", "options": [
      {"option_type": "reference", "item": {"index": "skill-history", "name": "Skill: History", "url": "/api/2014/proficiencies/skill-history"}}
    ]}
  }],
  "proficiencies": [{"index": "light-armor", "name": "Light Armor", "url": "/api/2014/proficiencies/light-armor"}],
  "saving_throws": [{"index": "str", "name": "STR", "url": "/api/2014/ability-scores/str"}],
  "starting_equipment": [],
  "starting_equipment_options": [],
  "spellcasting": null,
  "subclasses": [],
  "url": "/api/2014/classes/myclass"
}
// needs 20 Levels rows (index myclass-1..20) or the class cannot level."#
        }
        PackRowKind::Background => {
            r#"{
  "index": "my-background",
  "name": "My Background",
  "skill_proficiencies": ["skill-acrobatics", "skill-arcana"],
  "language_options": null,
  "language_desc": "You can speak two languages.",
  "equipment": "two trinkets",
  "feature": {"name": "My Feature", "desc": ["What it does."]},
  "url": "/api/2014/backgrounds/my-background"
}
// extra languages from language_options/language_desc are NOT granted
// mechanically (unmodeled); feature sub-object uses desc, not description."#
        }
        PackRowKind::Race => {
            r#"{
  "index": "my-race",
  "name": "My Race",
  "ability_bonuses": [{"ability_bonus": {"index": "str", "name": "STR", "url": "/api/2014/ability-scores/str"}, "bonus": 2}],
  "ability_bonus_options": null,
  "alignment": "Any",
  "age": "...", "size": "Medium", "speed": 30,
  "starting_proficiencies": [],
  "starting_proficiency_options": null,
  "languages": ["Common"],
  "language_options": null,
  "language_desc": "",
  "racial_traits": [],
  "traits": [],
  "subraces": [],
  "url": "/api/2014/races/my-race"
}
// ability_bonus_options (choose N +1s) replaces fixed bonuses for
// variant-human-style races; skill_options grants one extra skill pick."#
        }
        PackRowKind::Trait => {
            r#"{
  "index": "my-trait",
  "name": "My Trait",
  "desc": ["Trait text."]
}
// races reference traits by index."#
        }
    }
}
