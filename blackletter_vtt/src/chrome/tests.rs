//! Chrome tests: the rail plan math and the locked visual
//! vocabulary.

use super::*;
use blackletter_table::state::Faction;

#[test]
fn plan_covers_the_rail() {
    // 1000 logical px of rail at 50 px pitch, no scroll offset
    // (first cell full): 20 cells cover 0..1000 exactly.
    let plan = make_plan(0, 50.0, 1000.0, 50.0);
    assert_eq!(plan.step, 1);
    assert_eq!(plan.count, 20);
    assert_eq!(plan.start, 0);
    assert_eq!(plan.first_size, 50.0);
}

#[test]
fn plan_thins_labels_at_far_zoom() {
    // 10 px pitch -> every other cell labeled, cells still
    // tile the whole rail.
    let plan = make_plan(-5, 10.0, 100.0, 10.0);
    assert_eq!(plan.step, 2);
    assert_eq!(plan.count, 10); // -5..4, labeled at -4,-2,0,2
}

#[test]
fn plan_offset_shrinks_the_first_cell() {
    // Half-cell scroll: first cell shows 25 of its 50 px.
    let plan = make_plan(0, 50.0, 100.0, 25.0);
    assert_eq!(plan.first_size, 25.0);
    // 25 (partial) + 50 + 50 (clipped at the rail end) covers 100.
    assert_eq!(plan.count, 3);
}

#[test]
fn plan_clamps_pathological_zoom() {
    let plan = make_plan(0, 1.0, 100_000.0, 0.0);
    assert!(plan.count <= MAX_CELLS);
}

#[test]
fn cond_abbr_is_pill_width() {
    assert_eq!(cond_abbr("concentrating"), "CONC");
    assert_eq!(cond_abbr("prone"), "PRONE");
    assert_eq!(cond_abbr("frightened"), "FRIGHT");
}

#[test]
fn faction_rings_follow_the_locked_vocabulary() {
    let (p, _) = blackletter_theme::charcoal_gold();
    assert_eq!(faction_ring(&p, Faction::Party), p.party);
    assert_eq!(faction_ring(&p, Faction::Hostile), p.danger);
    assert_eq!(faction_ring(&p, Faction::Neutral), p.text_dim);
}
