//! Raw `5e-SRD-Monsters.json` entries: creature stat blocks.
//!
//! Same policy as `item.rs` — a faithful raw mirror where every field is
//! `#[serde(default)]` so a corpus quirk never fails the load. The SRD dump
//! spells a few scalars inconsistently (a speed is `"40 ft."` or `true` for
//! hover; a sense is `"120 ft."` or a bare `20` for passive Perception), so
//! those go through [`RawScalar`], which keeps the JSON text as-is.
//!
//! The companion layer (`database::companion`) points at these rows for
//! owner-linked minions whose stats come straight from a monster block
//! (familiars, beast companions, thralls); the wiki browses them directly.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "serde")]
use super::reference::Reference;

/// A scalar the corpus spells as a string, a number, or a boolean.
/// Kept as its JSON text so nothing is lost or mis-parsed.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct RawScalar(pub String);

#[cfg(feature = "serde")]
impl<'de> Deserialize<'de> for RawScalar {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let v = serde_json::Value::deserialize(deserializer)?;
        Ok(RawScalar(match v {
            serde_json::Value::String(s) => s,
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            other => {
                return Err(D::Error::custom(format!(
                    "expected string/number/bool, got {other}"
                )));
            }
        }))
    }
}

impl RawScalar {
    /// Parse a movement or range scalar (`"40 ft."`, `"40"`, a bare
    /// `40`) into feet. `true` (hover) and unparseable text give `None`.
    #[must_use]
    pub fn as_ft(&self) -> Option<i64> {
        let digits: String = self.0.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    }
}

/// One armor-class entry (`{"type": "natural", "value": 13}`, sometimes
/// naming the armor/spell/condition that sets it).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterArmorClass {
    pub r#type: String,
    pub value: i64,
    pub armor: Vec<Reference>,
    pub spell: Option<Reference>,
    pub condition: Option<Reference>,
    pub desc: String,
}

/// One damage line inside an action (`"damage_dice": "2d4 + 2"` plus the
/// type reference).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterDamage {
    pub r#type: String,
    pub damage_type: Reference,
    pub damage_dice: String,
    /// Present on options-style damage ("choose one").
    pub choose: Option<i64>,
    /// An inline option set when the damage depends on a choice
    /// (one-handed vs two-handed). Kept raw until it's needed typed.
    pub from: Option<serde_json::Value>,
    pub dc: Option<MonsterDc>,
}

/// A save DC attached to an action (`{"dc_type": {...}, "dc_value": 13}`).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterDc {
    pub dc_type: Reference,
    pub success_type: String,
    pub dc_value: Option<i64>,
}

/// An action's usage limit (`{"type": "per day", "times": 3}` or
/// `{"type": "recharge on roll", "dice": "1d6", "min_value": 6}`).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterUsage {
    pub r#type: String,
    pub dice: Option<RawScalar>,
    pub min_value: Option<i64>,
    pub times: Option<i64>,
    pub rest_types: Vec<String>,
}

/// A monster action / reaction / legendary action / special ability.
/// Multiattack sub-structures (`attacks`, `action_options`, `options`,
/// `spellcasting`) stay raw JSON until the monster layer needs them typed.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterAction {
    pub name: String,
    pub desc: String,
    pub attack_bonus: Option<i64>,
    pub damage: Vec<MonsterDamage>,
    pub dc: Option<MonsterDc>,
    pub usage: Option<MonsterUsage>,
    pub multiattack_type: String,
    pub attacks: Vec<serde_json::Value>,
    pub action_options: Option<serde_json::Value>,
    pub options: Option<serde_json::Value>,
    pub spellcasting: Option<serde_json::Value>,
}

/// A proficiency line (`{"value": 3, "proficiency": {...skill-perception}}`).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterProficiency {
    pub value: i64,
    pub proficiency: Reference,
}

/// An alternate form of a shapechanger.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonsterForm {
    pub index: String,
    pub name: String,
    pub url: String,
}

/// Raw `5e-SRD-Monsters.json` entry.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseMonster {
    pub index: String,
    pub name: String,
    pub size: String,
    pub r#type: String,
    pub subtype: String,
    pub alignment: String,
    pub armor_class: Vec<MonsterArmorClass>,
    pub hit_points: i64,
    pub hit_dice: String,
    pub hit_points_roll: String,
    /// Movement modes keyed by name (`walk`, `fly`, `burrow`, `hover`).
    pub speed: std::collections::BTreeMap<String, RawScalar>,
    pub strength: i64,
    pub dexterity: i64,
    pub constitution: i64,
    pub intelligence: i64,
    pub wisdom: i64,
    pub charisma: i64,
    pub proficiencies: Vec<MonsterProficiency>,
    pub damage_vulnerabilities: Vec<String>,
    pub damage_resistances: Vec<String>,
    pub damage_immunities: Vec<String>,
    pub condition_immunities: Vec<Reference>,
    pub senses: std::collections::BTreeMap<String, RawScalar>,
    pub languages: String,
    pub challenge_rating: f64,
    pub proficiency_bonus: i64,
    pub xp: i64,
    pub special_abilities: Vec<MonsterAction>,
    pub actions: Vec<MonsterAction>,
    pub reactions: Vec<MonsterAction>,
    pub legendary_actions: Vec<MonsterAction>,
    pub forms: Vec<MonsterForm>,
    pub desc: String,
    pub image: String,
    pub url: String,
}
