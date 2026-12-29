//! The confirm-step summary lines.

use super::*;

/// Human-readable confirm summary (also handy for tests).
pub(super) fn summary(corpus: &Corpus, draft: &Draft) -> Vec<String> {
    let mut out = vec![format!("Name: {}", draft.name)];
    if let Some(r) = draft.race.as_deref().and_then(|i| corpus.race(i)) {
        let sub = draft
            .subrace
            .as_deref()
            .and_then(|i| corpus.subrace(i))
            .map(|s| format!(" ({})", s.name))
            .unwrap_or_default();
        out.push(format!("Race: {}{sub}", r.name));
        if !draft.custom_origin_bonuses.is_empty() {
            let parts: Vec<String> = draft
                .custom_origin_bonuses
                .iter()
                .map(|b| format!("{} +{}", b.score, b.bonus))
                .collect();
            out.push(format!("Custom origin (TCE): {}", parts.join(", ")));
        } else if !draft.ability_bonuses.is_empty() {
            out.push(format!(
                "Racial bonus picks: {}",
                draft.ability_bonuses.join(", ")
            ));
        }
    }
    if let Some(c) = draft.class.as_deref().and_then(|i| corpus.class(i)) {
        out.push(format!("Class: {} (d{}, level 1)", c.name, c.hit_die));
    }
    if let Some(b) = draft
        .background
        .as_deref()
        .and_then(|i| corpus.background(i))
    {
        out.push(format!("Background: {}", b.name));
    }
    let scores: Vec<String> = Score::ALL_STR
        .iter()
        .zip(draft.scores.iter())
        .map(|(n, v)| format!("{n} {}", v.unwrap_or(0)))
        .collect();
    out.push(format!("Scores: {}", scores.join(" ")));
    out
}
