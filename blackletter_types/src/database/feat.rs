#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "serde")]
use super::reference::Reference;
#[cfg(feature = "serde")]
use crate::sheet::feature::Effect;

/// Raw `5e-SRD-Feats.json` entry.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseFeat {
    pub index: String,
    pub name: String,
    pub prerequisites: Vec<Prerequisite>,
    pub desc: Vec<String>,
    #[serde(default)]
    pub url: String,
    /// Pack-only seam: the SRD feat row is pure prose, but pack feats
    /// can carry structured effects (Resilient's +1, Tough's HP,
    /// Alert's initiative) that the sheet aggregates mechanically.
    #[serde(default)]
    pub effects: Vec<Effect>,
    /// Pack-only seam: a feat can carry a typed spell group (the
    /// Telekinetic's Mage Hand cantrip). `refresh_feature_spell_grants`
    /// matches the feat's sheet feature by name, applies the group, and
    /// prunes the spell when the feat goes away.
    #[serde(default)]
    pub spells: Vec<crate::database::traits::TraitSpellGroup>,
}

#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Prerequisite {
    pub ability_score: Reference,
    pub minimum_score: i32,
}
