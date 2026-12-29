//! Monster workshop fitted tests.

use super::*;

use crate::database::corpus::Corpus;
use crate::workshop::from_srd::spec_from_monster;
use crate::workshop::party::PartySnapshot;
use crate::workshop::{fitted_weights, weights::BalanceWeights};

/// The fit's acceptance gate: with the baked table, importing an
/// SRD row and re-evaluating it must land near the row's printed
/// CR. The corpus is the oracle (rule-verification skill: never
/// from memory).
#[test]
fn fitted_weights_recover_srd_crs() {
    let corpus = Corpus::load_vendored().expect("vendored SRD");
    let w = fitted_weights();
    let party = PartySnapshot::default();
    let mut worst = (String::new(), 0.0f32);
    let mut total = 0.0f32;
    for m in &corpus.monsters {
        let spec = spec_from_monster(m);
        let r = evaluate_monster(&spec, &w, &party);
        let err = (r.computed_cr - m.challenge_rating as f32).abs();
        total += err;
        if err > worst.1 {
            worst = (m.index.clone(), err);
        }
    }
    let mae = total / corpus.monsters.len() as f32;
    assert!(
        mae < 1.5,
        "fitted MAE {mae:.2}, worst {} ({:.1})",
        worst.0,
        worst.1
    );
}

#[test]
fn fitted_beats_the_hand_prior_on_the_corpus() {
    let corpus = Corpus::load_vendored().expect("vendored SRD");
    let party = PartySnapshot::default();
    let err = |w: &BalanceWeights| -> f32 {
        corpus
            .monsters
            .iter()
            .map(|m| {
                let spec = spec_from_monster(m);
                (evaluate_monster(&spec, w, &party).computed_cr - m.challenge_rating as f32).abs()
            })
            .sum()
    };
    let fitted = err(&fitted_weights()) / corpus.monsters.len() as f32;
    let prior = err(&BalanceWeights::default()) / corpus.monsters.len() as f32;
    assert!(fitted < prior, "fitted {fitted:.2} vs prior {prior:.2}");
}
