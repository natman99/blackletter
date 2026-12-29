//! Corpus-shaped export for the campaign merge.

use super::*;

/// The spec as a `5e-SRD-Monsters.json`-shaped row (plan Phase 5):
/// the subset the importer round-trips. The campaign `corpus/` merge
/// upserts by index, so re-exporting the same monster replaces it.
#[must_use]
pub fn workshop_export_row(spec: &MonsterSpec) -> serde_json::Value {
    fn defense_line(list: &[DamageDefense]) -> Vec<String> {
        list.iter().map(defense_text).collect()
    }
    let d = &spec.defenses;
    let dice = |r: &Roll| r.to_string().trim().replace(' ', "");
    let mut speeds = serde_json::Map::new();
    speeds.insert(
        "walk".into(),
        serde_json::json!(format!("{} ft.", spec.speeds.walk.unwrap_or(0))),
    );
    for (key, ft) in [
        ("climb", spec.speeds.climb),
        ("swim", spec.speeds.swim),
        ("fly", spec.speeds.fly),
        ("burrow", spec.speeds.burrow),
    ] {
        if let Some(ft) = ft {
            speeds.insert(key.into(), serde_json::json!(format!("{ft} ft.")));
        }
    }
    serde_json::json!({
        "index": spec.index,
        "name": spec.name,
        "size": spec.size,
        "type": spec.creature_type,
        "subtype": "",
        "alignment": "",
        // SRD armor_class.type is a category ("natural armor",
        // "armor", "unarmored"); the author's free text goes in desc,
        // otherwise a multi-word source wraps the trait rows below it.
        "armor_class": [{"type": "natural armor", "value": spec.ac, "desc": spec.ac_source.clone()}],
        "hit_points": spec.average_hp().round() as i64,
        "hit_dice": dice(&spec.hp_dice),
        "hit_points_roll": dice(&spec.hp_dice),
        "speed": serde_json::Value::Object(speeds),
        "strength": spec.abilities.str.base,
        "dexterity": spec.abilities.dex.base,
        "constitution": spec.abilities.con.base,
        "intelligence": spec.abilities.int.base,
        "wisdom": spec.abilities.wis.base,
        "charisma": spec.abilities.cha.base,
        "proficiencies": d
            .save_proficiencies
            .iter()
            .map(|sc| {
                serde_json::json!({"value": save_bonus(spec, *sc), "proficiency": {
                    "index": format!("saving-throw-{}", format!("{sc:?}").to_lowercase()),
                    "name": format!("Saving Throw: {sc:?}"),
                    "url": "",
                }})
            })
            .chain(d.skill_proficiencies.iter().map(|sk| {
                serde_json::json!({"value": skill_bonus(spec, sk), "proficiency": {
                    "index": format!("skill-{}", sk.to_lowercase().replace(' ', "-")),
                    "name": format!("Skill: {sk}"),
                    "url": "",
                }})
            }))
            .collect::<Vec<_>>(),
        "challenge_rating": spec.target_cr,
        "proficiency_bonus": 2 + (spec.target_cr / 4.0) as i64,
        "damage_resistances": defense_line(&d.resistances),
        "damage_immunities": defense_line(&d.immunities),
        "damage_vulnerabilities": defense_line(&d.vulnerabilities),
        "condition_immunities": d.condition_immunities.iter().map(|c| {
            serde_json::json!({"index": condition_text(c), "name": condition_text(c), "url": ""})
        }).collect::<Vec<_>>(),
        "special_abilities": spec.traits.iter().map(|t| {
            serde_json::json!({"name": t.name, "desc": t.desc})
        }).collect::<Vec<_>>(),
        "actions": spec.actions.iter().map(|a| {
            serde_json::json!({
                "name": a.name,
                "desc": "",
                "attack_bonus": a.to_hit.map(i64::from),
                "damage": a.damage.as_ref().map(|d| vec![serde_json::json!({
                    "damage_type": {"index": format!("{:?}", d).to_lowercase(), "name": "", "url": ""},
                    "damage_dice": dice(d),
                })]).unwrap_or_default(),
                "dc": a.save.map(|(ab, dc)| serde_json::json!({
                    "dc_type": {"index": format!("{ab:?}").to_lowercase(), "name": "", "url": ""},
                    "dc_value": i64::from(dc),
                    "success_type": "none",
                })),
                "usage": a.recharge.map(|r| serde_json::json!({
                    "type": "recharge on roll", "dice": "1d6", "min_value": i64::from(r),
                })),
            })
        }).collect::<Vec<_>>(),
        "legendary_actions": [],
        "url": format!("/api/2014/monsters/{}", spec.index),
    })
}

impl FieldOwner for MonsterWorkshopView {
    fn field(&self) -> &Field {
        &self.field
    }
    fn field_mut(&mut self) -> &mut Field {
        &mut self.field
    }
    fn family(&self) -> SharedString {
        design::MONO.into()
    }
    fn size(&self) -> f32 {
        12.0
    }
    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for MonsterWorkshopView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, used) = self.field.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.caret_selection())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.replace_utf16(range_utf16, new_text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }
}

impl Focusable for MonsterWorkshopView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
