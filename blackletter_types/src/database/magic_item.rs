#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::reference::Reference;

/// `{ name }` rarity tag from `5e-SRD-Magic-Items.json`. Values seen in
/// the 2014 SRD: Common, Uncommon, Rare, Very Rare, Legendary, Artifact,
/// Varies. Kept as a free string: packs (and the 2024 tables) add none,
/// and filtering matches case-insensitively against this set.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rarity {
    pub name: String,
}

/// Raw `5e-SRD-Magic-Items.json` entry. Magic items are NOT sheet items:
/// they are reference-only rows the wiki browses and the inventory picker
/// can import a plain `Item` shell from (the engine models magic-item
/// mechanics via pack feats/features, not via this table).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MagicItem {
    pub index: String,
    pub name: String,
    pub equipment_category: Reference,
    pub rarity: Rarity,
    /// Variant entries (e.g. the elemental/longsword family): the base
    /// row lists its variants; a variant row names its base.
    pub variants: Vec<Reference>,
    pub variant: bool,
    pub desc: Vec<String>,
    /// Present on ~100 of the 362 SRD rows (a remote image URL). Ignored
    /// by the app; kept so pack round-trips don't lose it.
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub url: String,
}
