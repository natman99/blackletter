#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "rhai")]
use rhai::CustomType;

use std::collections::BTreeMap;

// use crate::database::spell::Spell;

mod spell;
pub use spell::{
    Area, Component, Damage, Effect, Heal, MaterialComponent, School, Spell, SpellType, Success,
};

pub mod duration;
pub use duration::DurationNorm;

mod zones;
pub use zones::ZoneTag;

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// A character's spells.
pub struct Spells {
    /// Map of spells
    pub spells: BTreeMap<String, Spell>,
}
