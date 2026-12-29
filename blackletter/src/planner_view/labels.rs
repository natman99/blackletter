//! Rail labels and the class-stack summary.

use super::*;

pub(super) fn stack_label(spec: &BuildSpec) -> String {
    spec.classes
        .iter()
        .map(|e| format!("{} {}", e.class, e.levels))
        .collect::<Vec<_>>()
        .join(" / ")
}

/// One display row per character level: the class gain, plus subclass
/// and ASI/feat markers from the spec — alongside the (class-entry
/// position, running class level) the edit keys need.
pub(super) fn rail_entries(corpus: &Corpus, spec: &BuildSpec) -> Vec<(String, usize, i64)> {
    let total: i64 = spec.classes.iter().map(|e| e.levels).sum();
    // Resolve the per-level class order (explicit or contiguous).
    let mut order: Vec<&str> = vec![spec.classes[0].class.as_str()];
    match &spec.progression.level_order {
        Some(o) => order.extend(o.iter().map(String::as_str)),
        None => {
            let mut left: Vec<(&str, i64)> = spec
                .classes
                .iter()
                .map(|e| (e.class.as_str(), e.levels))
                .collect();
            left[0].1 -= 1;
            for (name, n) in left.iter_mut() {
                while *n > 0 {
                    order.push(*name);
                    *n -= 1;
                }
            }
        }
    }
    // Per-class running level as we walk the order.
    let mut running: Vec<i64> = vec![0; spec.classes.len()];
    let mut rows = Vec::new();
    for (li, cls) in order.iter().enumerate().take(total as usize) {
        let pos = spec
            .classes
            .iter()
            .position(|e| e.class.as_str() == *cls)
            .unwrap_or(0);
        running[pos] += 1;
        let mut parts = vec![format!("{cls} {}", running[pos])];
        if let Some(entry) = spec.classes.get(pos)
            && let Some(sub) = &entry.subclass
            // The subclass marker lands on the class level the corpus
            // first carries the subclass's rows for (wizard 2, cleric 2,
            // fighter 3...).
            && corpus
                .levels_for(cls, Some(sub))
                .first()
                .is_some_and(|l| i64::from(l.level) == running[pos])
        {
            parts.push(format!("subclass {sub}"));
        }
        if let Some(lc) = spec
            .progression
            .levels
            .iter()
            .find(|lc| lc.level == (li + 1) as i64)
        {
            if let Some(f) = &lc.feat {
                parts.push(format!("feat {f}"));
            } else if !lc.asi.is_empty() {
                parts.push(format!(
                    "ASI {}",
                    lc.asi
                        .iter()
                        .map(|(k, v)| format!("+{v} {}", k.to_uppercase()))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        rows.push((parts.join("  ·  "), pos, running[pos]));
    }
    rows
}
