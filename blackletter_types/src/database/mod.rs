/// Structs to read 5e-database from dnd srd api.
#[cfg(feature = "serde")]
pub mod background;
#[cfg(feature = "serde")]
pub mod class;
#[cfg(feature = "serde")]
pub mod companion;
pub mod condition;
#[cfg(feature = "serde")]
pub mod corpus;
pub mod feat;
pub mod feature;
/// Content-addressed corpus pack manifests (VTT plan Phase 0).
pub mod manifest;
#[cfg(feature = "serde")]
pub mod item;
#[cfg(feature = "serde")]
pub mod level;
#[cfg(feature = "serde")]
pub mod magic_item;
#[cfg(feature = "serde")]
pub mod monster;
pub mod options;
pub mod reference;
#[cfg(feature = "serde")]
pub mod subclass;

#[cfg(feature = "serde")]
pub mod generic;
pub mod grants;

#[cfg(feature = "serde")]
pub mod race;

#[cfg(feature = "serde")]
pub mod rule_section;
#[cfg(feature = "serde")]
pub mod skill;
#[cfg(feature = "serde")]
pub mod spell;
#[cfg(feature = "serde")]
pub mod traits;
