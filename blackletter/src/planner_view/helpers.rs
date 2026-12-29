//! Corpus-shape helpers (ASI timing, spell expectations, prereqs).

use super::*;

/// First class level at which the subclass's own Levels rows start.
pub(super) fn subclass_archetype_level(corpus: &Corpus, subclass_index: &str) -> Option<i64> {
    corpus
        .levels
        .iter()
        .filter(|l| {
            l.subclass
                .as_ref()
                .is_some_and(|s| s.index == subclass_index)
        })
        .map(|l| i64::from(l.level))
        .min()
}

/// Does the spec's race (and subrace) satisfy the subclass row's prose
/// race gate ("Elf or Half-Elf", "Mountain Dwarf")? An empty/absent
/// gate passes.
pub(super) fn race_prereq_ok(
    corpus: &Corpus,
    subclass_index: &str,
    race: &str,
    subrace: Option<&str>,
) -> bool {
    let Some(sub) = corpus.subclasses.iter().find(|s| s.index == subclass_index) else {
        return true;
    };
    let Some(r) = corpus.race(race) else {
        return true;
    };
    let subrace = subrace.and_then(|w| corpus.subrace(w));
    let names: Vec<&str> = std::iter::once(r.name.as_str())
        .chain(std::iter::once(r.index.as_str()))
        .chain(
            subrace
                .iter()
                .flat_map(|s| [s.name.as_str(), s.index.as_str()]),
        )
        .collect();
    blackletter_types::database::grants::race_gate_ok(&sub.prerequisite, &names)
}

/// Expected known/spellbook count for one class entry (mirrors the
/// validator: cumulative Levels column, wizard prose spellbook 6+2(L-1)).
pub(super) fn spell_expect(corpus: &Corpus, class_index: &str, levels: i64) -> usize {
    // Wizard mirrors the validator: the spellbook is prose (6 + 2 per
    // level above 1), and the Levels row's spells_known column is the
    // stale level-1 constant, not the growth curve.
    if class_index == "wizard" {
        6 + 2 * (levels as usize - 1)
    } else if let Some(n) = corpus
        .level_row(class_index, levels as i32)
        .and_then(|r| r.spellcasting.as_ref())
        .and_then(|sc| sc.spells_known)
    {
        usize::try_from(n).unwrap_or(0)
    } else {
        0
    }
}

/// Grow or shrink `picks` to `want`. Growth inserts at `off` (the
/// entry's positional slice) so later entries keep their slots; shrink
/// trims the tail, mirroring how `-` peels levels off the END of the
/// progression.
pub(super) fn spell_fit(
    picks: &mut Vec<String>,
    off: usize,
    want: usize,
    list: &[&blackletter_types::database::spell::DatabaseSpell],
) {
    if picks.len() > want {
        picks.truncate(want);
    }
    spell_top_up(picks, off, want, list)
}

/// Insert missing spells from `list` into `picks` so its total reaches
/// `want`; insertion lands at `off` (the entry's positional slice),
/// never appended past later entries.
pub(super) fn spell_top_up(
    picks: &mut Vec<String>,
    off: usize,
    want: usize,
    list: &[&blackletter_types::database::spell::DatabaseSpell],
) {
    let mut at = off.min(picks.len());
    for sp in list {
        if picks.len() >= want {
            break;
        }
        // Match tolerantly: sheet-rebuilt branches carry display-name
        // picks ("Burning Hands") while the corpus list is indexed.
        let have = picks.iter().any(|q| {
            blackletter_types::database::grants::name_eq(q, &sp.index)
                || blackletter_types::database::grants::name_eq(q, &sp.name)
        });
        if !have {
            picks.insert(at, sp.index.clone());
            at += 1;
        }
    }
}

/// True when the class's Levels row grants an ASI at class level `l`.
/// The SRD's `ability_score_bonuses` is a CUMULATIVE count (wizard: 1
/// at levels 4..=7), so the ASI lands where the count increments.
pub(super) fn corpus_asi_at(corpus: &Corpus, class_index: &str, level: i64) -> bool {
    let asb = |l: i64| {
        corpus
            .level_row(class_index, l as i32)
            .map_or(0, |r| r.ability_score_bonuses)
    };
    asb(level) > asb(level - 1)
}

/// Total cantrips/known the class expects at `levels` — mirroring the
/// engine's own expected-count logic (execute.rs): the Levels rows'
/// `cantrips_known`/`spells_known`, with the wizard's rule-driven
/// 6 + 2/level fallback the SRD rows don't carry. Classes the rows
/// can't speak for return 0 (no autofill; validation will say so).
pub(super) fn corpus_spell_count(
    corpus: &Corpus,
    class_index: &str,
    levels: i64,
    spell_level: i64,
) -> usize {
    let sc = corpus
        .level_row(class_index, levels as i32)
        .and_then(|r| r.spellcasting.clone())
        .unwrap_or_default();
    match spell_level {
        0 => sc.cantrips_known.unwrap_or(0).max(0) as usize,
        _ => match sc.spells_known.filter(|n| *n > 0) {
            Some(n) => n.max(0) as usize,
            None if class_index == "wizard" => (6 + 2 * (levels - 1)).max(0) as usize,
            None => 0,
        },
    }
}
