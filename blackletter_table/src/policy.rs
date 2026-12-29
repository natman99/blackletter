//! The 5-tier FieldPolicy projection engine (plan §"Visibility
//! Model"): every observable field resolves
//! `(Viewer, Target, FieldKey) -> FieldPolicy<T>`, and the engine
//! renders the policy into a wire *view* — the policy itself never
//! crosses the network (zero-leak: `Decoy(42)` and `Exact(42)` both
//! render to `HpView::Number { 42 }`, byte-identical).
//!
//! Viewer roles: `Dm` (sees everything, and sees the policy too —
//! the cockpit's `7/42 [decoy: 42/42]` annotation is built locally
//! from the policy, never received), `Player(SessionId)` (policies
//! per field mask), `PublicScreen` (the Player Window / Discord
//! stream: the strictest stance — no whispers, no DM-only rows,
//! decoys indistinguishable).

use serde::{Deserialize, Serialize};

use blackletter_protocol::ids::SessionId;
use blackletter_protocol::view::{HpView, SlotView};

/// The five tiers (plan §"Visibility Model").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "p", rename_all = "kebab-case")]
pub enum FieldPolicy<T> {
    /// Not observable: renders to the field's Hidden view variant.
    Hidden,
    /// A deliberate false value the DM authored (decoy HP): renders
    /// exactly like `Exact` — the whole point.
    Decoy(T),
    /// A coarse band ("bloodied", "roughly half"): renders to the
    /// band label, never the number.
    Approx { label: String },
    /// The true value.
    Exact(T),
    /// True value plus its context (max, modifiers, sources) — the
    /// DM's own tier.
    Full(T),
}

/// Who is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Viewer {
    Dm,
    Player(SessionId),
    /// The spoiler-free output: Player Window / Discord capture.
    PublicScreen,
}

/// HP truth for one token, as the table holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HpTruth {
    pub current: i32,
    pub max: i32,
}

/// The per-viewer HP policy for one token. `own` = the viewer's own
/// token (players always see their own sheet fully — the sheet is
/// theirs; the plan's masks govern what OTHERS see).
///
/// Default policy table (authored defaults; per-campaign masks
/// override in a later phase):
/// - Dm: `Full`
/// - Player, own token: `Full`
/// - Player, other token: `Approx` band (bloodied or not — the
///   table's own coarse read of HP state)
/// - PublicScreen, any token: `Approx` band
/// - DM-authored decoy on a token: every non-DM viewer gets
///   `Decoy(decoy_value)` instead of their default.
#[must_use]
pub fn hp_policy(
    viewer: &Viewer,
    own: bool,
    truth: HpTruth,
    decoy: Option<HpTruth>,
) -> FieldPolicy<HpTruth> {
    if *viewer == Viewer::Dm {
        return FieldPolicy::Full(truth);
    }
    if own {
        return FieldPolicy::Full(truth);
    }
    if let Some(d) = decoy {
        return FieldPolicy::Decoy(d);
    }
    match viewer {
        Viewer::Player(_) => FieldPolicy::Approx { label: band(truth) },
        Viewer::PublicScreen => FieldPolicy::Approx { label: band(truth) },
        _ => FieldPolicy::Hidden,
    }
}

/// The coarse band both non-DM tiers share. "Bloodied" is the
/// plan's word for the half-HP read (a common table convention;
/// the SRD has no bloodied condition — this is a display band, not
/// a game state).
fn band(t: HpTruth) -> String {
    if t.current <= 0 {
        "down".into()
    } else if t.current * 2 <= t.max {
        "bloodied".into()
    } else {
        "unharmed".into()
    }
}

/// Render a resolved policy into the wire view (the only thing that
/// crosses the network).
#[must_use]
pub fn render_hp(policy: &FieldPolicy<HpTruth>) -> HpView {
    match policy {
        FieldPolicy::Hidden => HpView::Hidden,
        FieldPolicy::Approx { label } => HpView::Band {
            label: label.clone(),
        },
        FieldPolicy::Decoy(t) | FieldPolicy::Exact(t) | FieldPolicy::Full(t) => HpView::Number {
            current: t.current,
            max: t.max,
        },
    }
}

/// Slots: players see their own fully; others' slots are hidden by
/// default (the SRD table never announces slot books).
#[must_use]
pub fn render_slots(viewer: &Viewer, own: bool, slots: Vec<(u8, u8)>) -> SlotView {
    if *viewer == Viewer::Dm || own {
        SlotView::Levels { slots }
    } else {
        SlotView::Hidden
    }
}

/// The DM cockpit's local annotation: built from the policy the
/// server resolved FOR THE DM (which is `Full`), plus the DM's own
/// decoy authoring state — never from the wire. This function is
/// where `7/42 [decoy: 42/42]` composes, so the string lives in one
/// place and is testable.
#[must_use]
pub fn dm_annotate(truth: HpTruth, decoy: Option<HpTruth>) -> String {
    match decoy {
        Some(d) => format!(
            "{}/{} [decoy: {}/{}]",
            truth.current, truth.max, d.current, d.max
        ),
        None => format!("{}/{}", truth.current, truth.max),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoy_renders_byte_identical_to_exact() {
        let truth = HpTruth {
            current: 42,
            max: 42,
        };
        let decoy = HpTruth {
            current: 7,
            max: 42,
        };
        let viewer = Viewer::Player(SessionId::new_v4());
        let p_decoy = hp_policy(&viewer, false, truth, Some(decoy));
        let p_exact = hp_policy(&viewer, false, truth, None);
        // Exact-vs-Decoy byte identity is the invariant; compare the
        // DECOY render against an Exact policy holding the decoy
        // value (what a sniffing player would see if the truth were
        // the decoy).
        let wire_decoy = serde_json::to_string(&render_hp(&p_decoy)).unwrap();
        let wire_same = serde_json::to_string(&render_hp(&FieldPolicy::Exact(decoy))).unwrap();
        assert_eq!(wire_decoy, wire_same);
        // And the player's non-decoy default is the band, not numbers.
        assert!(matches!(p_exact, FieldPolicy::Approx { .. }));
    }

    #[test]
    fn viewer_tiers() {
        let truth = HpTruth {
            current: 10,
            max: 42,
        };
        assert_eq!(
            hp_policy(&Viewer::Dm, false, truth, None),
            FieldPolicy::Full(truth)
        );
        assert_eq!(
            hp_policy(&Viewer::Dm, false, truth, Some(truth)),
            FieldPolicy::Full(truth),
            "the DM sees truth even where a decoy exists"
        );
        let p = hp_policy(&Viewer::Player(SessionId::new_v4()), true, truth, None);
        assert_eq!(p, FieldPolicy::Full(truth), "own sheet is always full");
        match hp_policy(&Viewer::PublicScreen, false, truth, None) {
            FieldPolicy::Approx { label } => assert_eq!(label, "bloodied"),
            other => panic!("expected approx, got {other:?}"),
        }
    }

    #[test]
    fn bands_are_the_srd_free_display_read() {
        assert_eq!(
            band(HpTruth {
                current: 0,
                max: 10
            }),
            "down"
        );
        assert_eq!(
            band(HpTruth {
                current: 5,
                max: 10
            }),
            "bloodied"
        );
        assert_eq!(
            band(HpTruth {
                current: 6,
                max: 10
            }),
            "unharmed"
        );
    }

    #[test]
    fn dm_annotation_is_local_composition() {
        let truth = HpTruth {
            current: 7,
            max: 42,
        };
        let decoy = HpTruth {
            current: 42,
            max: 42,
        };
        assert_eq!(dm_annotate(truth, Some(decoy)), "7/42 [decoy: 42/42]");
        assert_eq!(dm_annotate(truth, None), "7/42");
    }

    #[test]
    fn slots_hidden_from_others() {
        let v = Viewer::Player(SessionId::new_v4());
        assert_eq!(render_slots(&v, false, vec![(1, 4)]), SlotView::Hidden);
        assert!(matches!(
            render_slots(&v, true, vec![(1, 4)]),
            SlotView::Levels { .. }
        ));
    }
}
