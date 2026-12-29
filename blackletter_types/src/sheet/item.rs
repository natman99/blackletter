#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "rhai")]
use rhai::CustomType;

use crate::{
    AbilityScores, Score,
    feature::{Effect, Feature},
    roll::Rollable,
    sheet::{
        roll::Roll,
        source::{HasSource, Source},
    },
    skills::Skills,
};

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// An item.
pub struct Item {
    /// The name of the item
    pub name: String,
    /// The description of the item.
    pub description: String,
    /// How many of the item.
    pub quantity: i32,
    /// The roll if the item deals damage or has an effect.
    pub roll: Option<Roll>,
    pub to_hit: Option<Score>,
    pub source: Option<Source>,
    pub feature: Option<Feature>,
    /// Whether the item is worn/held in a way that makes its feature's
    /// effects count. Only equipped items contribute to `Modifiers`.
    pub equipped: bool,
    /// VTT plan Phase 0: the item's properties are not yet known to
    /// the character. The field is named for the exception so existing
    /// sheets load identified (serde default false). Identification
    /// itself is a table-side flow (SRD *Identify*: "you learn its
    /// properties and how to use them, whether it requires attunement
    /// to use, and how many charges it has"); the sheet only carries
    /// the flag and the provenance.
    #[cfg_attr(feature = "serde", serde(default))]
    pub unidentified: bool,
    /// How it became known ("identify", "short rest", "trial by
    /// fire") — free text for the table log; `None` while
    /// unidentified or for sheets that predate the field.
    #[cfg_attr(feature = "serde", serde(default))]
    pub identified_by: Option<String>,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            name: "Example item".to_string(),
            description: "Example description".to_string(),
            roll: None,
            quantity: 1,
            source: None,
            feature: None,
            to_hit: None,
            equipped: false,
            unidentified: false,
            identified_by: None,
        }
    }
}

impl Item {
    /// Convert a raw SRD equipment entry into a sheet item: name, joined
    /// description, and the damage roll when the entry has one.
    #[cfg(feature = "serde")]
    pub fn try_from_database(value: crate::database::item::Equipment) -> anyhow::Result<Self> {
        use std::str::FromStr;
        let roll = value
            .damage
            .as_ref()
            .and_then(|d| d.damage_dice.as_ref())
            .map(|dice| Roll::from_str(dice))
            .transpose()?;
        let mut description = value.desc.join("\n");
        if !value.special.is_empty() {
            if !description.is_empty() {
                description.push('\n');
            }
            description.push_str(&value.special.join("\n"));
        }
        // Armor and shields carry their AC formula on the row; model it as
        // an effect so an EQUIPPED item feeds `armor_class_total()`:
        // armor sets a base with a Dex cap (heavy armor: cap 0), a shield
        // is a flat bonus stacked on top.
        let feature = value.armor_class.as_ref().map(|ac| {
            let effect = if value.index == "shield" {
                Effect::AcBonus(i64::from(ac.base))
            } else {
                Effect::ArmorClassBase {
                    base: i64::from(ac.base),
                    dex_cap: if ac.dex_bonus {
                        ac.max_bonus.map(i64::from)
                    } else {
                        Some(0)
                    },
                }
            };
            Feature {
                name: format!("Armor Class: {}", value.name),
                effects: vec![effect],
                ..Default::default()
            }
        });
        Ok(Self {
            name: value.name,
            description,
            quantity: 1,
            roll,
            to_hit: None,
            source: None,
            feature,
            equipped: false,
            // Corpus-loaded items are known equipment, not loot.
            unidentified: false,
            identified_by: None,
        })
    }

    pub fn with_roll(mut self, roll: Roll) -> Self {
        self.roll = Some(roll);
        self
    }

    pub fn with_desc(mut self, description: String) -> Self {
        self.description = description;
        self
    }

    pub fn with_quantity(mut self, quantity: i32) -> Self {
        self.quantity = quantity;
        self
    }

    pub fn with_name(mut self, name: String) -> Self {
        self.name = name;
        self
    }

    pub fn new(name: String) -> Self {
        Self {
            name,
            ..Default::default()
        }
    }

    pub fn to_hit(&self, scores: &AbilityScores, skills: &Skills) -> Option<i64> {
        if let Some(s) = self.to_hit {
            Some(scores.get(&s).modifier() + skills.proficiency_bonus)
        } else {
            None
        }
    }

    /// The effects this item grants (its feature, if any).
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        self.feature
            .as_ref()
            .map(|f| f.effects.as_slice())
            .unwrap_or(&[])
    }
}

impl Rollable for Item {
    fn roll(
        &self,
        rng: &mut impl rand::Rng,
        special: Option<super::roll::RollModifier>,
    ) -> Option<super::roll::RollResult> {
        self.roll.as_ref().map(|r| r.roll(rng, special))
    }
}

impl HasSource for Item {
    fn source(&self) -> Option<&Source> {
        self.source.as_ref()
    }

    fn add_source(&mut self, source: Source) {
        self.source = Some(source)
    }
}

impl Item {
    pub fn add(&mut self, feature: Effect) {
        if self.feature.is_none() {
            self.feature = Some(Feature {
                roll_triggers: Vec::new(),
                name: self.name.clone(),
                source: self.source().cloned(),
                effects: vec![],
            });
        }

        self.feature.as_mut().unwrap().effects.push(feature);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "serde")]
    #[test]
    fn items_predate_the_identification_fields() {
        // Phase 0 back-compat contract: item JSON saved before
        // unidentified/identified_by existed loads as IDENTIFIED —
        // the default must never silently un-know a known item.
        let item = Item::default();
        let mut json = serde_json::to_value(&item).expect("item serializes");
        let obj = json.as_object_mut().expect("item is an object");
        obj.remove("unidentified");
        obj.remove("identified_by");
        let loaded: Item = serde_json::from_value(json).expect("legacy item loads");
        assert!(!loaded.unidentified);
        assert_eq!(loaded.identified_by, None);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn unidentified_round_trips() {
        let mut item = Item::default();
        item.unidentified = true;
        item.identified_by = Some("identify".into());
        let loaded: Item = serde_json::from_value(serde_json::to_value(&item).unwrap()).unwrap();
        assert!(loaded.unidentified);
        assert_eq!(loaded.identified_by.as_deref(), Some("identify"));
    }
}
