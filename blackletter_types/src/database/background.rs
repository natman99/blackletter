//! Raw 5e-database background shape (`5e-SRD-Backgrounds.json`).

#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct Background {
    pub index: String,
    pub name: String,
    #[serde(default)]
    pub starting_proficiencies: Vec<Ref>,
    /// "Choose N" proficiency grants (noble's gaming set, folk hero's
    /// artisan's tools, soldier's land vehicles). Same shape as the
    /// class rows' `proficiency_choices`.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub proficiency_choices: Vec<crate::database::options::ChoiceOption>,
    /// "Choose an item" equipment grants (entertainer's musical
    /// instrument). Same shape as the class rows'
    /// `starting_equipment_options`; occupies `draft.choices` slots
    /// after the background proficiency prompts.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub starting_equipment_options: Vec<crate::database::options::ChoiceOption>,
    pub language_options: Option<LanguageOptions>,
    #[serde(default)]
    pub starting_equipment: Vec<EquipmentEntry>,
    pub starting_gold: Option<Gold>,
    pub feature: Option<Feature>,
}

/// A `{index, name, url}` reference entry.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct Ref {
    pub index: String,
    pub name: String,
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct LanguageOptions {
    pub choose: i64,
    #[serde(rename = "type")]
    pub kind: String,
    /// The pool the picks come from: `options_array` restricts to the
    /// listed languages; `resource_list` (e.g. acolyte) accepts any
    /// known language.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub from: Option<crate::database::options::OptionSet>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct EquipmentEntry {
    pub equipment: Ref,
    pub quantity: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct Gold {
    pub quantity: i64,
    pub unit: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct Feature {
    pub name: String,
    pub desc: crate::database::generic::StringOrVec,
}
