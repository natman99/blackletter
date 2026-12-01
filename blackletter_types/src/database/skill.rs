#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::reference::Reference;

/// Raw `5e-SRD-Skills.json` entry. Reference-only: the sheet tracks skill
/// proficiency as bits over `Skill::ALL`; this table is the wiki's rules
/// text for each skill (what a check covers, the variants, the SRD
/// "Dexterity (Acrobatics)" phrasing).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skill {
    pub index: String,
    pub name: String,
    pub desc: Vec<String>,
    /// The governing ability (`{ index: "dex", ... }`). NB: the JSON key
    /// is `ability_score`, not `ability`.
    pub ability_score: Reference,
    #[serde(default)]
    pub url: String,
}
