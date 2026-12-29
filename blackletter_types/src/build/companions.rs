//! The companions slice of the build module (root: `build/mod.rs`).
//! `use super::*` keeps the root's imports and types in scope.

use super::*;

/// Re-run companion grants after a level change: the drake lands when the
/// drakewarden feature lands, the steel defender when the battle smith's
/// does, and a level-down (or a revoked feature) drops them again — the
/// same provenance discipline `prune_grant_meters` uses for meters.
/// Idempotent, like `refresh_racial_trait_grants`.
///
/// Only identity, HP, summon state and the companion's own meters are
/// stored; its numbers come from the definition's formulas at query time,
/// so a level-up that moves PB or the artificer's Intelligence needs no
/// bookkeeping beyond seeding a fresh companion and clamping an existing
/// one to its new maximum. The drake's Draconic Essence is a RUNTIME choice
/// made at summon, so it starts `None` and the summon flow (Phase 3) sets
/// it — it is never a build-spec pick.
///
/// Returns granted indexes the corpus has no definition for: the executor
/// turns those into a hard error, because a feature that grants a
/// companion nobody defined is a pack bug, not a suggestion.
pub fn refresh_companions(corpus: &Corpus, c: &mut Character) -> Vec<String> {
    // Provenance decides the prune rule. A feature-granted companion goes
    // when the feature does; a spell-granted one (a familiar) goes when
    // its spell stops being castable.
    let granted: std::collections::BTreeSet<String> = c.companion_grants().into_iter().collect();
    let castable: Vec<(String, bool)> = c
        .companions
        .companions
        .iter()
        .filter_map(|x| {
            corpus
                .companion(&x.index)
                .map(|d| (x.index.clone(), companion_available(corpus, c, d)))
        })
        .collect();
    c.companions.companions.retain(|x| match &x.spell {
        Some(_) => castable.iter().any(|(idx, ok)| idx == &x.index && *ok),
        None => granted.contains(&x.index),
    });

    let mut missing = Vec::new();
    for index in granted {
        if c.companions.get(&index).is_some() {
            continue;
        }
        let Some(def) = corpus.companion(&index) else {
            missing.push(index);
            continue;
        };
        let companion = seed_companion(corpus, def, c, None);
        c.companions.companions.push(companion);
    }

    // A level-up can unlock a gated meter mid-adventure (the drake
    // reaching drakewarden 11 gains its breath charge). Existing charges
    // are left alone; only missing meters are added. Hit points need no
    // touch-up: the pool is derived, so it moves with the owner on its
    // own and `damage_taken` keeps meaning the same thing.
    let updates: Vec<(String, Vec<crate::sheet::meter::Meter>)> = c
        .companions
        .companions
        .iter()
        .filter_map(|companion| {
            let def = corpus.companion(&companion.index)?;
            let level = crate::sheet::companion::owner_class_level(c, &companion.owner_class);
            let unlocked = def
                .meters
                .iter()
                .filter(|m| {
                    let open = match crate::sheet::companion::meter_gate(def, &m.name) {
                        Some(at) => level >= at,
                        None => true,
                    };
                    open && !companion.meters.meters.contains_key(&m.name)
                })
                .cloned()
                .collect();
            Some((companion.index.clone(), unlocked))
        })
        .collect();
    for companion in &mut c.companions.companions {
        if let Some((_, unlocked)) = updates.iter().find(|(i, _)| i == &companion.index) {
            for m in unlocked {
                companion.meters.meters.insert(m.name.clone(), m.clone());
            }
        }
    }

    // A summon whose duration is concentration stands on the field only
    // while the owner is concentrating on the spell that made it: "An
    // elemental summoned by this spell disappears when it drops to 0 hit
    // points or when the spell ends." Concentration is sheet state, so
    // this pass is what turns a broken concentration into an empty field.
    for companion in &mut c.companions.companions {
        let Some(def) = corpus.companion(&companion.index) else {
            continue;
        };
        let Some(spell_index) = &def.spell else {
            continue;
        };
        let Some(sp) = corpus.spells.iter().find(|s| &s.index == spell_index) else {
            continue;
        };
        if !sp.concentration {
            continue;
        }
        companion.summoned = c
            .concentrating
            .as_ref()
            .is_some_and(|k| crate::database::grants::name_eq(&k.spell_name, &sp.name));
    }
    missing
}

/// Cast the spell that puts a minion on the field, spending a slot and
/// taking the horde up to the rule's cap.
///
/// animate dead creates one creature per casting ("Choose a pile of bones
/// or a corpse of a Medium or Small humanoid within range"), so a horde is
/// a stack of castings: the count is a runtime fact on the sheet, never a
/// definition row per type. The cap is the spell's control rule — "up to
/// four creatures" — and it is enforced across every minion granted by the
/// same spell, so skeletons and zombies together still stop at four.
///
/// A concentration duration (conjure minor elementals) also starts
/// concentrating here, which is what `refresh_companions` reads to decide
/// whether the summoning is still on the field. A non-concentration window
/// like animate dead's 24 hours of control is a campaign fact: the sheet
/// has no clock, so the engine records the control and `reassert_control`
/// models the re-casting the SRD demands.
///
/// Returns the new count for this minion.
pub fn cast_minion_spell(
    corpus: &Corpus,
    c: &mut Character,
    index: &str,
    count: i64,
) -> anyhow::Result<i64> {
    if count < 1 {
        anyhow::bail!("a summoning cast must bring at least one creature");
    }
    let def = corpus
        .companion(index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no companion definition {index:?}"))?;
    let spell_index = def.spell.clone().ok_or_else(|| {
        anyhow::anyhow!(
            "{index:?} is not a spell-granted minion; the feature that grants it decides how many exist"
        )
    })?;
    let sp = corpus
        .spells
        .iter()
        .find(|s| s.index == spell_index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no spell row for {spell_index:?}"))?;
    if !companion_available(corpus, c, def) {
        anyhow::bail!(
            "{index:?} is closed to this character: {} is not castable here",
            sp.name
        );
    }
    let held = controlled_of_spell(c, &spell_index);
    if let Some(cap) = def.max_count {
        if held + count > cap {
            anyhow::bail!(
                "{} grants control of up to {cap} at a time; this caster already holds {held}",
                sp.name
            );
        }
    }
    // One casting per creature: animate dead chooses "a pile of bones or
    // a corpse", so a horde of three costs three slots. (A group summon
    // like conjure minor elementals is one casting for a whole group;
    // when its rows land it will need a per-casting flag rather than
    // quietly reusing this rule.)
    if slots_left(c, sp.level) < count {
        anyhow::bail!(
            "not enough {}-level spell slots to animate {count} with {} ({} left)",
            sp.level,
            sp.name,
            slots_left(c, sp.level)
        );
    }
    for _ in 0..count {
        if !c.spend_spell_slot(sp.level) {
            anyhow::bail!("no {}-level spell slot left to cast {}", sp.level, sp.name);
        }
    }
    if sp.concentration {
        let dc = crate::sheet::spells::Spell::try_from_database(sp.clone(), c)
            .map(|s| c.spell_save_dc(&s))
            .unwrap_or(0);
        c.start_concentration(sp.name.clone(), dc);
    }
    if c.companions.get(index).is_none() {
        let mut fresh = seed_companion(corpus, def, c, Some(spell_index));
        fresh.count = count;
        fresh.summoned = true;
        c.companions.companions.push(fresh);
        return Ok(count);
    }
    let companion = c
        .companions
        .get_mut(index)
        .expect("just checked the row exists");
    companion.count += count;
    companion.summoned = true;
    Ok(companion.count)
}

/// Take thralls out of the horde (destroyed, dismissed, or simply left
/// behind). The row goes away when the last one does.
pub fn release_minion(
    corpus: &Corpus,
    c: &mut Character,
    index: &str,
    count: i64,
) -> anyhow::Result<i64> {
    if corpus.companion(index).is_none() {
        anyhow::bail!("corpus has no companion definition {index:?}");
    }
    let left = {
        let companion = c
            .companions
            .get_mut(index)
            .ok_or_else(|| anyhow::anyhow!("this character has no {index:?}"))?;
        companion.count = (companion.count - count).max(0);
        companion.count
    };
    if left == 0 {
        c.companions.companions.retain(|x| x.index != index);
    }
    Ok(left)
}

/// animate dead's maintenance casting: "To maintain control of the
/// creature for another 24 hours, you must cast this spell on the creature
/// again... This use of the spell reasserts your control over up to four
/// creatures you have animated with this spell, rather than animating a
/// new one." Spends the slot and reports how many thralls the casting
/// covers — the excess, if the horde is bigger than the rule allows, is
/// the one that stops obeying.
pub fn reassert_control(
    corpus: &Corpus,
    c: &mut Character,
    spell_index: &str,
) -> anyhow::Result<i64> {
    let sp = corpus
        .spells
        .iter()
        .find(|s| s.index == spell_index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no spell row for {spell_index:?}"))?;
    let held = controlled_of_spell(c, spell_index);
    let cap = corpus
        .companions
        .iter()
        .filter(|d| d.spell.as_deref() == Some(spell_index))
        .filter_map(|d| d.max_count)
        .max()
        .unwrap_or(held.max(1));
    if held == 0 {
        anyhow::bail!("no minions from {} to keep control of", sp.name);
    }
    if !c.spend_spell_slot(sp.level) {
        anyhow::bail!("no {}-level spell slot left to cast {}", sp.level, sp.name);
    }
    Ok(held.min(cap))
}

/// Slots left at one level, counting the classic and Pact pools.
fn slots_left(c: &Character, level: i64) -> i64 {
    [format!("spell_slot_{level}"), format!("pact_slot_{level}")]
        .iter()
        .filter_map(|n| c.meters.meters.get(n))
        .map(|m| i64::from(m.slot_number.saturating_sub(m.spent)))
        .sum()
}

/// How many minions this caster controls that a given spell granted.
fn controlled_of_spell(c: &Character, spell_index: &str) -> i64 {
    c.companions
        .companions
        .iter()
        .filter(|x| x.spell.as_deref() == Some(spell_index))
        .map(|x| x.count.max(1))
        .sum()
}

/// Resolve `Effect::CompanionChoice` markers into concrete grants. The
/// pick comes from `spec.choices.companions` (definition index or
/// display name) and lands as a named feature carrying a concrete
/// `Effect::Companion` — the same materialization expertise picks use —
/// so `companion_grants` provenance and pruning need no special case.
/// Idempotent: a choice whose options are already on the sheet is done.
pub fn resolve_companion_choices(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
    use crate::sheet::feature::{Effect, Feature};

    let granted = c.companion_grants();
    let pending: Vec<(String, Option<crate::sheet::source::Source>, Vec<String>)> = c
        .features
        .inner
        .iter()
        .filter_map(|f| {
            f.effects.iter().find_map(|e| match e {
                Effect::CompanionChoice { options }
                    if !options.iter().any(|o| granted.contains(o)) =>
                {
                    Some((f.name.clone(), f.source.clone(), options.clone()))
                }
                _ => None,
            })
        })
        .collect();

    let resolve = |want: &str, options: &[String]| -> Option<String> {
        options
            .iter()
            .find(|o| {
                o.as_str() == want
                    || corpus
                        .companion(o)
                        .is_some_and(|d| crate::database::grants::name_eq(&d.name, want))
            })
            .cloned()
    };

    for (feature_name, source, options) in pending {
        let Some(index) = spec
            .choices
            .companions
            .iter()
            .find_map(|w| resolve(w, &options))
        else {
            anyhow::bail!(
                "feature {feature_name:?} grants a companion — choices.companions must name one of: {}",
                options.join(", ")
            );
        };
        let name = corpus
            .companion(&index)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| index.clone());
        c.add_feature(Feature {
            roll_triggers: Vec::new(),
            name,
            source,
            effects: vec![Effect::Companion { index }],
        });
    }

    // Spell-granted minions (find familiar) are OPT-IN: the spec names a
    // form and the sheet must be able to cast the spell. No pick means no
    // familiar — a wizard who has never sat through the ritual simply has
    // no familiar, and demanding one would be inventing a rule.
    let mut groups: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for def in &corpus.companions {
        if let Some(s) = &def.spell
            && companion_available(corpus, c, def)
        {
            groups.entry(s.clone()).or_default().push(def.index.clone());
        }
    }
    for (spell, options) in groups {
        if c.companions
            .companions
            .iter()
            .any(|x| x.spell.as_deref() == Some(spell.as_str()))
        {
            continue;
        }
        let Some(index) = spec
            .choices
            .companions
            .iter()
            .find_map(|w| resolve(w, &options))
        else {
            continue;
        };
        if let Some(def) = corpus.companion(&index) {
            let companion = seed_companion(corpus, def, c, Some(spell.clone()));
            c.companions.companions.push(companion);
        }
    }
    Ok(())
}

/// Can this sheet cast `spell` right now? It must sit on one of the
/// owner's class spell lists AND the owner must hold a slot of that
/// spell's level — the SRD multiclass slot table the sheet already
/// computes, not a second copy of it.
pub fn spell_castable(corpus: &Corpus, c: &Character, spell: &str) -> bool {
    let Some(sp) = corpus.spell(spell) else {
        return false;
    };
    c.spell_slots().get(&sp.level).is_some_and(|&n| n > 0)
        && c.classes.classes.iter().any(|cl| {
            sp.classes
                .iter()
                .any(|r| cl.class.to_string().eq_ignore_ascii_case(&r.index))
        })
}

/// Can this sheet put this minion in service? Three routes have to line
/// up. The spell must be reachable: on one of the owner's class spell
/// lists, or granted by a feature that says you cast it (`cast_via`:
/// Pact of the Chain). A RESTRICTED form (`requires_feature`) is open
/// only to a character holding that feature — the imp/quasit/sprite/
/// pseudodragon forms belong to a warlock with Pact of the Chain, and a
/// wizard never sees them. And the owner must hold a slot of the spell's
/// level: Pact Magic counts only when the feature is what grants the
/// casting, because the invocation says you cast it with your warlock
/// slots and a wizard's prepared spell cannot ride a pact slot.
pub fn companion_available(
    corpus: &Corpus,
    c: &Character,
    def: &crate::database::companion::DatabaseCompanion,
) -> bool {
    let Some(spell_index) = &def.spell else {
        // Feature-granted companions (drake, steel defender) are gated by
        // the feature pipeline, not by a spell.
        return true;
    };
    let Some(sp) = corpus.spell(spell_index) else {
        return false;
    };
    if let Some(gate) = &def.requires_feature
        && !has_feature_named(c, gate)
    {
        return false;
    }
    let on_list = c.classes.classes.iter().any(|cl| {
        sp.classes
            .iter()
            .any(|r| cl.class.to_string().eq_ignore_ascii_case(&r.index))
    });
    let via_feature = def.cast_via.iter().any(|f| has_feature_named(c, f));
    if !on_list && !via_feature {
        return false;
    }
    let spellcasting_slot = c.spell_slots().get(&sp.level).is_some_and(|&n| n > 0);
    let pact_slot = via_feature && c.pact_slots().is_some_and(|(_, level)| level >= sp.level);
    spellcasting_slot || pact_slot
}

/// Does the sheet carry this feature? A subfeature lands named after its
/// parent ("Pact Boon: Pact of the Chain"), so the last segment counts as
/// well as the whole name.
fn has_feature_named(c: &Character, name: &str) -> bool {
    c.features.inner.iter().any(|f| {
        crate::database::grants::name_eq(&f.name, name)
            || f.name
                .rsplit(':')
                .next()
                .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), name))
    })
}

/// Recasting find familiar while a familiar already serves: "you instead
/// cause it to adopt a new form". One familiar at a time, so the row
/// swaps in place — and because the new form brings a different block,
/// the hit-point pool is the new form's and the old body's wounds go with
/// it. The spirit type the caster chose carries over; re-casting lets them
/// choose again (`choose_familiar_type`).
pub fn change_familiar_form(corpus: &Corpus, c: &mut Character, index: &str) -> anyhow::Result<()> {
    let def = corpus
        .companion(index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no companion definition {index:?}"))?;
    let Some(spell) = def.spell.clone() else {
        anyhow::bail!(
            "{index:?} is not a spell-granted minion; its form is fixed by the feature that grants it"
        );
    };
    if !companion_available(corpus, c, def) {
        let options: Vec<String> = corpus
            .companions
            .iter()
            .filter(|d| d.spell.as_deref() == Some(spell.as_str()))
            .filter(|d| companion_available(corpus, c, d))
            .map(|d| format!("{} ({})", d.name, d.index))
            .collect();
        anyhow::bail!(
            "{index:?} is not an available form for this character; available: {}",
            options.join(", ")
        );
    }
    let Some(existing) = c
        .companions
        .companions
        .iter_mut()
        .find(|x| x.spell.as_deref() == Some(spell.as_str()))
    else {
        anyhow::bail!(
            "this character has no {spell} minion to reshape; name one in choices.companions first"
        );
    };
    existing.index = def.index.clone();
    existing.name = def.name.clone();
    existing.owner_class = def.class.index.clone();
    existing.damage_taken = 0;
    existing.meters = Default::default();
    Ok(())
}

/// The celestial/fey/fiend choice, remade each time the spell is cast.
/// `None` returns the row to its default (celestial).
pub fn choose_familiar_type(
    corpus: &Corpus,
    c: &mut Character,
    index: &str,
    kind: Option<&str>,
) -> anyhow::Result<()> {
    const KINDS: [&str; 3] = ["Celestial", "Fey", "Fiend"];
    let companion = c
        .companions
        .companions
        .iter_mut()
        .find(|x| x.index == index)
        .ok_or_else(|| anyhow::anyhow!("no companion {index:?} on this sheet"))?;
    let def = corpus
        .companion(index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no companion definition {index:?}"))?;
    if !def.spirit_choice {
        anyhow::bail!("{index:?} is not a spirit whose type the caster chooses");
    }
    match kind {
        None => companion.spirit_type = None,
        Some(k) => match KINDS.iter().find(|s| s.eq_ignore_ascii_case(k)) {
            Some(k) => companion.spirit_type = Some((*k).to_string()),
            None => anyhow::bail!("a familiar's type is Celestial, Fey, or Fiend, not {k:?}"),
        },
    }
    Ok(())
}

/// Seed a companion's STORED state from its definition row: no wounds,
/// only the meters its actions have unlocked at this level (a meter
/// named by an action the owner hasn't reached — Drake's Breath at
/// drakewarden 11 — stays off the sheet until that action lands), and on
/// the field unless bringing it out costs a charge. The drake's summon
/// spends its 1/long-rest charge, so it starts off the field; the steel
/// defender reforms and a familiar reappears for free, so they start
/// present.
fn seed_companion(
    corpus: &Corpus,
    def: &crate::database::companion::DatabaseCompanion,
    c: &Character,
    spell: Option<String>,
) -> crate::sheet::companion::Companion {
    // A spell-granted minion belongs to whichever class on this sheet can
    // actually cast the spell (the definition row's class is only a
    // fallback: animate dead sits on the cleric AND wizard lists).
    let owner_class = spell
        .as_deref()
        .and_then(|sp| {
            corpus
                .spells
                .iter()
                .find(|s| s.index == sp)
                .and_then(|row| {
                    c.classes
                        .classes
                        .iter()
                        .map(|cl| cl.class.index().to_string())
                        .find(|idx| row.classes.iter().any(|k| &k.index == idx))
                })
        })
        .unwrap_or_else(|| def.class.index.clone());
    let level = crate::sheet::companion::owner_class_level(c, &owner_class);
    crate::sheet::companion::Companion {
        index: def.index.clone(),
        name: def.name.clone(),
        owner_class,
        spell,
        essence: None,
        damage_taken: 0,
        summoned: def.summon.as_ref().is_none_or(|s| s.meter.is_none()),
        count: 1,
        spirit_type: None,
        meters: crate::sheet::meter::Meters {
            meters: def
                .meters
                .iter()
                .filter(
                    |m| match crate::sheet::companion::meter_gate(def, &m.name) {
                        Some(at) => level >= at,
                        None => true,
                    },
                )
                .map(|m| (m.name.clone(), m.clone()))
                .collect(),
        },
    }
}

// ---- BuildSpec: declarative end-to-end builds (CLI `build`) ----
