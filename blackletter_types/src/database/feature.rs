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
