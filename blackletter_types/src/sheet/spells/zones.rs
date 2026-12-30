//! Zone tags (VTT plan Phase 0): the semantic properties an AoE zone
//! carries on the tactical table. This is a data seam — the tags are
//! authored on corpus/pack rows (and overridable in the library), not
//! inferred by the engine from prose. The vocabulary below was fixed
//! against the vendored SRD spell text (2026-12-21), quoting what each
//! tag abstracts:
//!
//! - `DifficultTerrain` — *Spike Growth* "the area becomes difficult
//!   terrain", *Entangle*, *Web*, *Grease*.
//! - `LightObscurement` — *Web* "lightly obscure their area" (PHB 2014
//!   lightly/heavily obscured, "Vision and Light").
//! - `HeavyObscurement` — *Fog Cloud*, *Cloudkill* "its area is
//!   heavily obscured".
//! - `MovementHazard` — damage or a save triggered by moving through:
//!   *Spike Growth* "2d4 piercing damage for every 5 feet it travels",
//!   *Grease* "enters the area or ends its turn there … fall prone".
//! - `TurnTrigger` — an effect resolved on entering or starting a turn
//!   in the area: *Cloudkill* "enters the spell's area for the first
//!   time on a turn or starts its turn there".
//! - `Hidden` — the zone itself is detectable only by a check:
//!   *Spike Growth* "camouflaged to look natural. Any creature that
//!   can't see the area at the time the spell is cast …".

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "schema")]
use schemars::JsonSchema;

use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub enum ZoneTag {
    DifficultTerrain,
    LightObscurement,
    HeavyObscurement,
    MovementHazard,
    TurnTrigger,
    Hidden,
    /// A moving-token aura (*Spirit Guardians*, *Darkness* cast on
    /// self): the zone's center rides its caster's cell, so the
    /// actor re-centers it on every `MoveToken`.
    MovingAura,
}

impl std::fmt::Display for ZoneTag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            ZoneTag::DifficultTerrain => "difficult-terrain",
            ZoneTag::LightObscurement => "light-obscurement",
            ZoneTag::HeavyObscurement => "heavy-obscurement",
            ZoneTag::MovementHazard => "movement-hazard",
            ZoneTag::TurnTrigger => "turn-trigger",
            ZoneTag::Hidden => "hidden",
            ZoneTag::MovingAura => "moving-aura",
        };
        f.write_str(s)
    }
}

/// Pack-facing spelling (kebab-case, matching the wiki DSL's style).
impl FromStr for ZoneTag {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "difficult-terrain" | "difficult" => Ok(ZoneTag::DifficultTerrain),
            "light-obscurement" | "lightly-obscured" => Ok(ZoneTag::LightObscurement),
            "heavy-obscurement" | "heavily-obscured" => Ok(ZoneTag::HeavyObscurement),
            "movement-hazard" | "hazard" => Ok(ZoneTag::MovementHazard),
            "turn-trigger" => Ok(ZoneTag::TurnTrigger),
            "hidden" | "camouflaged" => Ok(ZoneTag::Hidden),
            "moving-aura" | "aura" => Ok(ZoneTag::MovingAura),
            other => Err(format!("unknown zone tag `{other}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_fromstr_round_trip() {
        for tag in [
            ZoneTag::DifficultTerrain,
            ZoneTag::LightObscurement,
            ZoneTag::HeavyObscurement,
            ZoneTag::MovementHazard,
            ZoneTag::TurnTrigger,
            ZoneTag::Hidden,
            ZoneTag::MovingAura,
        ] {
            assert_eq!(tag.to_string().parse::<ZoneTag>().unwrap(), tag);
        }
        assert!("nonsense".parse::<ZoneTag>().is_err());
    }
}
