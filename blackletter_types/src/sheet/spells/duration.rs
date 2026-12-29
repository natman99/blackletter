//! Round-normalized spell durations (VTT plan Phase 0). The raw SRD
//! string stays verbatim for display; this adds the machine-readable
//! form the table needs to expire effects: every timed SRD duration
//! converts to rounds, the unit combat runs on.
//!
//! The SRD duration string set was enumerated from the vendored corpus
//! (2026-12-21, `5e-SRD-Spells.json`): `<N> <unit>`, `Up to <N> <unit>`,
//! `Instantaneous`, `Special`, `Until dispelled` — nothing else. Units
//! seen: round, minute, hour, day. Concentration spells are all
//! `Up to …` (the concentration flag itself stays separate).
//!
//! 2014 PHB time: 1 round = 6 seconds, 1 minute = 10 rounds — so an
//! hour is 600 rounds and a day 14,400.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "schema")]
use schemars::JsonSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub enum DurationNorm {
    /// `Instantaneous` — nothing to track.
    Instantaneous,
    /// `Special` — the prose decides (e.g. *Conjure* concentration
    /// variants); never auto-expires.
    Special,
    /// `Until dispelled` — open-ended, dispel/condition ends it.
    UntilDispelled,
    /// A timed duration. `rounds` is the full cap in rounds; `up_to`
    /// marks the `Up to …` form (ends early — concentration break,
    /// concentration-free examples: *Hex*'s end early clause).
    Timed { rounds: u32, up_to: bool },
}

/// Whole rounds per unit (2014 PHB, "Combat Time, Movement"):
/// round = 1, minute = 10, hour = 600, day = 14,400.
fn unit_rounds(unit: &str) -> Option<u32> {
    match unit {
        "round" | "rounds" => Some(1),
        "minute" | "minutes" => Some(10),
        "hour" | "hours" => Some(600),
        "day" | "days" => Some(14_400),
        _ => None,
    }
}

/// Normalize one SRD duration string. Returns `None` only for strings
/// outside the verified SRD grammar (a pack typo), so callers can
/// choose to keep the raw text and warn rather than guess.
#[must_use]
pub fn normalize_duration(s: &str) -> Option<DurationNorm> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("instantaneous") {
        return Some(DurationNorm::Instantaneous);
    }
    if t.eq_ignore_ascii_case("special") {
        return Some(DurationNorm::Special);
    }
    if t.eq_ignore_ascii_case("until dispelled") {
        return Some(DurationNorm::UntilDispelled);
    }
    let (rest, up_to) = match t.strip_prefix("Up to ") {
        Some(r) => (r, true),
        None => (t, false),
    };
    // "<N> <unit>" — N is a plain integer in every SRD row.
    let (n, unit) = rest.split_once(' ')?;
    let n: u32 = n.parse().ok()?;
    let per = unit_rounds(unit)?;
    n.checked_mul(per)
        .map(|rounds| DurationNorm::Timed { rounds, up_to })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_srd_duration_normalizes() {
        // The full set enumerated from the vendored corpus 2026-12-21.
        let cases = [
            (
                "1 hour",
                DurationNorm::Timed {
                    rounds: 600,
                    up_to: false,
                },
            ),
            (
                "1 minute",
                DurationNorm::Timed {
                    rounds: 10,
                    up_to: false,
                },
            ),
            (
                "1 round",
                DurationNorm::Timed {
                    rounds: 1,
                    up_to: false,
                },
            ),
            (
                "10 days",
                DurationNorm::Timed {
                    rounds: 144_000,
                    up_to: false,
                },
            ),
            (
                "10 minutes",
                DurationNorm::Timed {
                    rounds: 100,
                    up_to: false,
                },
            ),
            (
                "24 hours",
                DurationNorm::Timed {
                    rounds: 14_400,
                    up_to: false,
                },
            ),
            (
                "30 days",
                DurationNorm::Timed {
                    rounds: 432_000,
                    up_to: false,
                },
            ),
            (
                "7 days",
                DurationNorm::Timed {
                    rounds: 100_800,
                    up_to: false,
                },
            ),
            (
                "8 hours",
                DurationNorm::Timed {
                    rounds: 4_800,
                    up_to: false,
                },
            ),
            ("Instantaneous", DurationNorm::Instantaneous),
            ("Special", DurationNorm::Special),
            ("Until dispelled", DurationNorm::UntilDispelled),
            (
                "Up to 1 hour",
                DurationNorm::Timed {
                    rounds: 600,
                    up_to: true,
                },
            ),
            (
                "Up to 1 minute",
                DurationNorm::Timed {
                    rounds: 10,
                    up_to: true,
                },
            ),
            (
                "Up to 1 round",
                DurationNorm::Timed {
                    rounds: 1,
                    up_to: true,
                },
            ),
            (
                "Up to 10 minutes",
                DurationNorm::Timed {
                    rounds: 100,
                    up_to: true,
                },
            ),
            (
                "Up to 2 hours",
                DurationNorm::Timed {
                    rounds: 1_200,
                    up_to: true,
                },
            ),
            (
                "Up to 24 hours",
                DurationNorm::Timed {
                    rounds: 14_400,
                    up_to: true,
                },
            ),
            (
                "Up to 8 hours",
                DurationNorm::Timed {
                    rounds: 4_800,
                    up_to: true,
                },
            ),
        ];
        for (src, want) in cases {
            assert_eq!(normalize_duration(src), Some(want), "{src}");
        }
    }

    #[test]
    fn out_of_grammar_is_none_not_a_guess() {
        assert_eq!(normalize_duration("until it feels like it"), None);
        assert_eq!(normalize_duration("Up to"), None);
        assert_eq!(normalize_duration("3 fortnights"), None);
    }
}
