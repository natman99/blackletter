//! `print` — human-readable dump of a character sheet (plan Task 7).
//! Plain text, sectioned like the GUI sheet; the point is eyeballing a
//! built character against an online build guide.

use blackletter_types::sheet::Score;
use blackletter_types::sheet::skills::Skill;
use blackletter_types::sheet::{Character, feature::Effect};

pub fn dump(c: &Character) {
    // ---- identity ----
    let race = c
        .race
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "? race".into());
    let classes: Vec<String> = c
        .classes
        .classes
        .iter()
        .map(|cl| {
            let sub = if cl.subclass.is_empty() {
                String::new()
            } else {
                let mut s = cl.subclass.clone();
                if let Some(first) = s.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                format!(" ({s})")
            };
            format!("{} {}{sub}", cl.class, cl.get_level())
        })
        .collect();
    let bg = c
        .background
        .as_ref()
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "? background".into());
    let total: i64 = c.classes.classes.iter().map(|cl| cl.get_level()).sum();
    println!(
        "{} — level {} {} / {} / {}",
        c.name,
        total,
        race,
        classes.join(" / "),
        bg
    );

    // ---- combat ----
    let hp = if c.health.current == c.health.max {
        format!("{}", c.health.max)
    } else {
        format!("{}/{}", c.health.current, c.health.max)
    };
    println!(
        "  HP {hp}  AC {}  speed {} ft  purse {}  XP {}",
        c.armor_class_total(),
        c.walking_speed.0,
        c.purse.display(),
        c.xp,
    );
    if c.death_saves.failures > 0 || c.death_saves.successes > 0 || c.death_saves.stable {
        println!(
            "  death saves: {} success / {} fail{}",
            c.death_saves.successes,
            c.death_saves.failures,
            if c.death_saves.stable {
                " (stable)"
            } else {
                ""
            }
        );
    }
    if c.exhaustion > 0 {
        println!("  exhaustion {}", c.exhaustion);
    }

    // ---- scores & saves ----
    let mods = c.modifiers();
    let mut row = String::from("  scores:");
    for s in Score::ALL {
        // Effective total: base+ASI plus grant-layer bonuses (racial,
        // feat +1s) — same sum the modifier is derived from.
        let total = c.ability_scores.get(&s).get() + mods.score_bonus(s);
        let m = c.ability_modifier_for(s);
        row.push_str(&format!(
            " {} {total} ({:+})",
            s.to_string().to_uppercase(),
            m
        ));
    }
    println!("{row}");
    let saves = [
        (Score::Str, c.saving_throws.str),
        (Score::Dex, c.saving_throws.dex),
        (Score::Con, c.saving_throws.con),
        (Score::Int, c.saving_throws.int),
        (Score::Wis, c.saving_throws.wis),
        (Score::Cha, c.saving_throws.cha),
    ];
    let saves: Vec<String> = saves
        .iter()
        .filter(|(_, p)| *p)
        .map(|(s, _)| format!("{}", s.to_string().to_uppercase()))
        .collect();
    println!(
        "  PB +{}  saves: {}",
        c.skills.proficiency_bonus,
        if saves.is_empty() {
            "—".into()
        } else {
            saves.join(", ")
        }
    );

    // ---- skills & languages ----
    let prof: Vec<String> = Skill::ALL
        .iter()
        .filter(|sk| c.skills.proficiencies.contains(**sk))
        .map(|sk| sk.to_string())
        .collect();
    let exp: Vec<String> = Skill::ALL
        .iter()
        .filter(|sk| c.skills.expertise.contains(**sk))
        .map(|sk| sk.to_string())
        .collect();
    println!(
        "  skills: {}",
        if prof.is_empty() {
            "—".into()
        } else {
            prof.join(", ")
        }
    );
    if !exp.is_empty() {
        println!("  expertise: {}", exp.join(", "));
    }
    println!("  languages: {}", c.languages);

    // ---- spell slots & meters ----
    let mut meters: Vec<&str> = c.meters.meters.keys().map(String::as_str).collect();
    meters.sort();
    for name in meters {
        let m = &c.meters.meters[name];
        let left = m.slot_number - m.spent.min(m.slot_number);
        println!(
            "  {name}: {left}/{}{}",
            m.slot_number,
            if m.restore.short_rest {
                " (short rest)"
            } else {
                ""
            }
        );
    }

    // ---- spells ----
    if !c.spells.spells.is_empty() {
        let mut by_level: std::collections::BTreeMap<
            i64,
            Vec<&blackletter_types::sheet::spells::Spell>,
        > = Default::default();
        for sp in c.spells.spells.values() {
            by_level.entry(sp.level).or_default().push(sp);
        }
        for (lvl, mut list) in by_level {
            list.sort_by_key(|s| s.name.clone());
            let items: Vec<String> = list
                .iter()
                .map(|s| {
                    if s.prepared {
                        format!("{}*", s.name)
                    } else {
                        s.name.clone()
                    }
                })
                .collect();
            if lvl == 0 {
                println!("  cantrips: {}", items.join(", "));
            } else {
                println!("  level {lvl}: {}", items.join(", "));
            }
        }
        println!("    (* = prepared)");
    }

    // ---- grants ----
    if !c.feats.is_empty() {
        println!(
            "  feats: {}",
            c.feats
                .iter()
                .map(|f| f.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let feats_with_meters: Vec<String> = c
        .features
        .inner
        .iter()
        .map(|f| {
            let charges: Vec<String> = f
                .effects
                .iter()
                .filter_map(|e| match e {
                    Effect::Meter(m) => Some(format!(
                        "{} uses",
                        m.slot_number - m.spent.min(m.slot_number)
                    )),
                    _ => None,
                })
                .collect();
            if charges.is_empty() {
                f.name.clone()
            } else {
                format!("{} [{}]", f.name, charges.join(", "))
            }
        })
        .collect();
    if !feats_with_meters.is_empty() {
        println!("  features: {}", feats_with_meters.join(", "));
    }
    if !c.traits.is_empty() {
        println!(
            "  traits: {}",
            c.traits
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !c.conditions.conditions.is_empty() {
        println!(
            "  conditions: {}",
            c.conditions
                .conditions
                .iter()
                .map(|cd| cd.kind.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    // ---- inventory ----
    if !c.inventory.0.is_empty() {
        let items: Vec<String> = c
            .inventory
            .0
            .values()
            .map(|i| {
                if i.quantity == 1 {
                    i.name.clone()
                } else {
                    format!("{} x{}", i.name, i.quantity)
                }
            })
            .collect();
        println!("  inventory: {}", items.join(", "));
    }

    // ---- provenance ----
    println!("  level grants recorded: {}", c.level_grants.len());
}
