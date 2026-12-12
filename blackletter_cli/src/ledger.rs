//! `ledger` — the level-by-level grant table from a built sheet, plus
//! expectations diffing. The article cross-check that used to be manual
//! Python: point `--expect` at a small JSON of what each level should
//! grant and the CLI does the eyeballing.

use anyhow::bail;
use blackletter_types::sheet::Character;
use blackletter_types::sheet::Score;

/// Print the grant ledger + a one-line summary per class entry.
pub fn dump(c: &Character) {
    let mods = c.modifiers();
    let mut row = String::from("  scores:");
    for s in Score::ALL {
        row.push_str(&format!(
            " {} {}",
            Score::ALL_STR[Score::ALL.iter().position(|x| *x == s).unwrap()],
            c.ability_scores.get(&s).get() + mods.score_bonus(s),
        ));
    }
    println!("{row}");
    for cl in &c.classes.classes {
        let sub = if cl.subclass.is_empty() {
            String::new()
        } else {
            format!(" ({})", cl.subclass)
        };
        println!("  class: {} {}{sub}", cl.class, cl.get_level());
    }
    println!("  HP max {}", c.health.max);
    println!("  level grants ({}):", c.level_grants.len());
    for g in &c.level_grants {
        let mut parts = Vec::new();
        if !g.feature_names.is_empty() {
            parts.push(g.feature_names.join(", "));
        }
        if !g.subclass_feature_names.is_empty() {
            parts.push(format!("[{}]", g.subclass_feature_names.join(", ")));
        }
        if let Some(f) = &g.feat {
            parts.push(format!("<feat {f}>"));
        }
        if !g.deltas.is_empty() {
            let d: Vec<String> = g
                .deltas
                .iter()
                .map(|(s, n)| format!("+{n} {}", score_name(*s)))
                .collect();
            parts.push(format!("<asi {}>", d.join(", ")));
        }
        println!(
            "    {:2} {:<10} hp+{:<3} {}",
            g.level,
            g.class_index,
            g.hp,
            parts.join(" ")
        );
    }
}

fn score_name(s: Score) -> &'static str {
    let i = Score::ALL.iter().position(|x| *x == s).unwrap();
    Score::ALL_STR[i]
}

// ---- expectations ----
//
// The Expect format itself lives in the ENGINE (blackletter_types::
// build::expect) so the GUI planner can pin and check assertions with
// the same machinery the CLI suite uses — one implementation, two
// surfaces (workshop plan, Phase 1).

pub use blackletter_types::build::expect::{Expect, diff, parse_expect, snapshot};

/// Run the diff and bail with the mismatch list when non-empty.
pub fn verify(
    corpus: &blackletter_types::database::corpus::Corpus,
    c: &Character,
    e: &Expect,
) -> anyhow::Result<()> {
    let bad = diff(corpus, c, e);
    if bad.is_empty() {
        println!("expectations: all checks pass");
        Ok(())
    } else {
        for m in &bad {
            eprintln!("expectation mismatch: {m}");
        }
        bail!("expectations: {} mismatches", bad.len());
    }
}
