//! Dice: `RollSpec` (what to roll, resolved per player preference —
//! plan §"Optional & Physical Dice") and `RollCard` (the structured
//! result the reaction menus query).

use serde::{Deserialize, Serialize};

use crate::ids::{OpId, TokenId};

/// How the roller supplies the number. The SRD's own text for the
/// DM-side option: "The DM can also decide to conceal the roll or
/// simply make it on its own" (PHB 2014, Playing the Game) — that is
/// `AnnounceOnly`/DM rolls, not a house rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "kebab-case")]
pub enum RollMethod {
    /// Server rolls with its own RNG (seeded per session for
    /// deterministic replay in tests; production uses OS entropy).
    Digital,
    /// Player types the raw die face (e.g. `17`); the app adds
    /// modifiers and flags crits. App-flags, not player-flags: the
    /// natural is what the player attests.
    PhysicalRawDie { natural: i64 },
    /// Player announces the final total (e.g. `=23`): no breakdown
    /// is claimed, no crit flag is derived.
    PhysicalFinalTotal { total: i64 },
    /// No number crosses the wire at all — the table just hears it.
    /// (DM's call; the RollCard still exists so reaction windows can
    /// fire, with the value hidden per viewer policy.)
    AnnounceOnly,
}

/// What to roll: an expression plus who/what it's for. The expression
/// is Blackletter's existing `roll::Roll` grammar on the DM side;
/// players see the human string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollSpec {
    /// e.g. "1d20+5" or "2d6+3 fire" — display string; the structured
    /// dice/mods ride `dice`/`bonus` for Digital resolution.
    pub label: String,
    #[serde(default)]
    pub dice: Option<String>, // "2d6"
    #[serde(default)]
    pub bonus: i64,
    pub token: TokenId,
    /// Optional: what triggered this (attack vs AC, save DC…) so the
    /// card can render "vs AC 16".
    #[serde(default)]
    pub against: Option<String>,
}

/// A resolved roll, structured so right-click reaction menus can
/// query the viewer's sheet for matching `RollTrigger`s (Phase 2).
/// The natural/total fields are `Option`: `AnnounceOnly` and
/// hidden-from-viewer policies blank them — again, zero-leak: the
/// absence is the policy's output, not a flag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollCard {
    /// The op that requested the roll (reconnect-safe correlation).
    pub spec_op: OpId,
    pub spec: RollSpec,
    pub method: RollMethod,
    /// Natural die result when visible (drives crit flags).
    pub natural: Option<i64>,
    /// Final total when visible.
    pub total: Option<i64>,
    #[serde(default)]
    pub crit: bool,
    #[serde(default)]
    pub fumble: bool,
    /// Free-text outcome the table declared ("hit", "saved", …).
    #[serde(default)]
    pub outcome: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::OpId;

    #[test]
    fn roll_cards_round_trip_all_methods() {
        let spec = RollSpec {
            label: "1d20+5 vs AC 16".into(),
            dice: Some("1d20".into()),
            bonus: 5,
            token: TokenId::new_v4(),
            against: Some("AC 16".into()),
        };
        let cards = vec![
            RollCard {
                spec_op: OpId::new_v4(),
                spec: spec.clone(),
                method: RollMethod::Digital,
                natural: Some(20),
                total: Some(25),
                crit: true,
                fumble: false,
                outcome: None,
            },
            RollCard {
                spec_op: OpId::new_v4(),
                spec: spec.clone(),
                method: RollMethod::PhysicalRawDie { natural: 17 },
                natural: Some(17),
                total: Some(22),
                crit: false,
                fumble: false,
                outcome: Some("hit".into()),
            },
            RollCard {
                spec_op: OpId::new_v4(),
                spec: spec.clone(),
                method: RollMethod::AnnounceOnly,
                natural: None,
                total: None,
                crit: false,
                fumble: false,
                outcome: None,
            },
        ];
        for c in cards {
            let back: RollCard = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
            assert_eq!(back, c);
        }
    }
}
