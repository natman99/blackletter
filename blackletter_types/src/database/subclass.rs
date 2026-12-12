#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::reference::Reference;

/// Raw `5e-SRD-Subclasses.json` entry. (Subraces live in `race.rs`.)
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSubclass {
    pub index: String,
    pub name: String,
    pub class: Reference,
    pub subclass_flavor: String,
    pub desc: Vec<String>,
    #[serde(default)]
    pub url: String,
    /// Expanded spell list (domain spells, patron spells, Tasha's
    /// optional expanded lists). Each entry names the class level that
    /// grants it; the executor adds them to the sheet automatically
    /// once the subclass is chosen.
    #[serde(default)]
    pub spells: Vec<DatabaseSubclassSpell>,
    /// Race gate in prose form (TCE: Bladesinging is "Prerequisite:
    /// Elf or Half-Elf"). A race name or `A or B` list; a subclass
    /// whose prerequisite names races may only be taken by those races.
    #[serde(default)]
    pub prerequisite: String,
}

/// One expanded-list spell plus its granting level, as shaped by the
/// 5e-database dump: `{"prerequisites":[{"index":"cleric-3",...}],
/// "spell":{"index":"spiritual-weapon",...}}`.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSubclassSpell {
    pub prerequisites: Vec<DatabaseSubclassSpellPrerequisite>,
    pub spell: Reference,
}

#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSubclassSpellPrerequisite {
    pub index: String,
    #[serde(rename = "type")]
    pub prereq_type: String,
    pub name: String,
    #[serde(default)]
    pub url: String,
}

impl DatabaseSubclassSpellPrerequisite {
    /// The class level encoded in a `"<class>-<n>"` level prerequisite
    /// (`"paladin-3"` -> 3). Non-level or unparseable prereqs grant at
    /// level 1.
    pub fn level(&self) -> i64 {
        if self.prereq_type == "level" {
            if let Some((_, n)) = self.index.rsplit_once('-') {
                if let Ok(n) = n.parse() {
                    return n;
                }
            }
        }
        1
    }
}
