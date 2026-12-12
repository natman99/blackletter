#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "serde")]
use super::reference::Reference;

/// Raw `5e-SRD-Features.json` entry.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseFeature {
    pub index: String,
    pub name: String,
    pub class: Option<Reference>,
    pub subclass: Option<Reference>,
    pub level: i32,
    pub prerequisites: Vec<serde_json::Value>,
    pub desc: Vec<String>,
    pub parent: Option<Reference>,
    pub reference: Option<FeatureReference>,
    pub features: Vec<Reference>,
    #[serde(default)]
    pub url: String,
    /// Structured mechanics for the feature (Unarmored Defense's
    /// `AbilityAcBonus`, Integrated Protection's `ArmorClassBase`, …).
    /// SRD rows ship prose-only; rows that carry effects are legitimate
    /// CC-BY corrections in the vendored dump.
    #[serde(default)]
    pub effects: Vec<crate::sheet::feature::Effect>,
    /// How many proficient skills this feature lets the character pick
    /// for doubled proficiency (bard Expertise 2/2, rogue Expertise 2/2,
    /// at 1st and 6th/10th respectively). The build spec's
    /// `choices.expertise` fills the picks; 0/absent means the feature
    /// grants no choice (prose-only rows stay honest).
    #[serde(default)]
    pub expertise_choices: i64,
    /// Spell entries this feature puts on the sheet ("You learn the find
    /// familiar spell and can cast it as a ritual" — Pact of the Chain).
    /// Same level-gated shape as a trait's spell grants; `prepared`
    /// carries the "you always have it prepared" wording. The build's
    /// `refresh_feature_spell_grants` pass applies it, and prunes the
    /// entry again when the feature goes away.
    #[serde(default)]
    pub spells: Vec<crate::database::traits::TraitSpellGroup>,
}

/// `reference` is sometimes a `{index, name, url}` object and sometimes
/// a bare URL string in the SRD.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FeatureReference {
    Obj(Reference),
    Url(String),
}
