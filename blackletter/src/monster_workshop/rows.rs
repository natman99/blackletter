//! The rows slice of `MonsterWorkshopView` (root: the file of
//! the same name). `use super::*` keeps the root's imports and
//! types in scope; methods ride `pub(super)`.

use super::*;

impl MonsterWorkshopView {
    pub(super) fn rows(&self) -> Vec<EditorRow> {
        let mut rows: Vec<EditorRow> = Vec::new();
        let s = &self.spec;
        // The group column prints its header once per block (the
        // Sheet's COINS/LEVEL pattern): a push into a new group gets
        // `header`, and a blank spacer row separates the blocks.
        let mut push = |group: &'static str,
                        label: String,
                        value: String,
                        target,
                        flagged,
                        hint,
                        sub,
                        ability_cells: Vec<(&'static str, i64)>| {
            let header = rows.last().is_none_or(|r| r.group != group);
            if header && !rows.is_empty() {
                rows.push(EditorRow {
                    group,
                    header: true,
                    label: String::new(),
                    value: String::new(),
                    target: EditTarget::Readonly,
                    flagged: false,
                    hint: false,
                    ghost: String::new(),
                    empty: false,
                    sub: false,
                    ability_cells: Vec::new(),
                });
            }
            rows.push(EditorRow {
                group,
                header,
                label,
                value,
                target,
                flagged,
                hint,
                ghost: String::new(),
                empty: false,
                sub,
                ability_cells,
            });
        };

        push(
            "IDENTITY",
            "name".into(),
            s.name.clone(),
            EditTarget::Name,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "IDENTITY",
            "size".into(),
            s.size.clone(),
            EditTarget::Size,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "IDENTITY",
            "type".into(),
            s.creature_type.clone(),
            EditTarget::Type,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "IDENTITY",
            "target CR".into(),
            fmt_cr(s.target_cr),
            EditTarget::TargetCr,
            false,
            false,
            false,
            Vec::new(),
        );

        // One row, six cells: each score edits on its own (enter on
        // a cell holds ONLY the number in the field); the stat name
        // and the derived modifier are ghost text outside the input.
        let cells: Vec<(&'static str, i64)> = [
            ("str", s.abilities.str.base),
            ("dex", s.abilities.dex.base),
            ("con", s.abilities.con.base),
            ("int", s.abilities.int.base),
            ("wis", s.abilities.wis.base),
            ("cha", s.abilities.cha.base),
        ]
        .into_iter()
        .collect();
        push(
            "STATS",
            "abilities".into(),
            String::new(),
            EditTarget::Readonly,
            false,
            false,
            false,
            cells,
        );

        push(
            "DEFENSES",
            "AC".into(),
            s.ac.to_string(),
            EditTarget::Ac,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "DEFENSES",
            "AC from".into(),
            s.ac_source.clone(),
            EditTarget::AcSource,
            false,
            false,
            false,
            Vec::new(),
        );
        push(
            "DEFENSES",
            "HP dice".into(),
            dice_text(&s.hp_dice),
            EditTarget::HpDice,
            false,
            false,
            false,
            Vec::new(),
        );
        for (li, (list_name, list)) in [
            ("resist", &s.defenses.resistances),
            ("immune", &s.defenses.immunities),
            ("vuln", &s.defenses.vulnerabilities),
        ]
        .iter()
        .enumerate()
        {
            for (i, d) in list.iter().enumerate() {
                push(
                    "DEFENSES",
                    format!("{list_name} #{i}"),
                    defense_text(d),
                    EditTarget::Defense(li, Some(i)),
                    false,
                    false,
                    false,
                    Vec::new(),
                );
            }
            push(
                "DEFENSES",
                format!("+ {list_name}"),
                String::new(),
                EditTarget::Defense(li, None),
                false,
                true,
                false,
                Vec::new(),
            );
        }
        for (i, c) in s.defenses.condition_immunities.iter().enumerate() {
            push(
                "DEFENSES",
                format!("cond-imm #{i}"),
                condition_text(c),
                EditTarget::ConditionImmunity(Some(i)),
                false,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "DEFENSES",
            "+ cond-imm".into(),
            String::new(),
            EditTarget::ConditionImmunity(None),
            false,
            true,
            false,
            Vec::new(),
        );
        for (i, sv) in s.defenses.save_proficiencies.iter().enumerate() {
            push(
                "DEFENSES",
                format!("save #{i}"),
                format!("{sv:?}").to_lowercase(),
                EditTarget::SaveProf(Some(i)),
                false,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "DEFENSES",
            "+ save".into(),
            String::new(),
            EditTarget::SaveProf(None),
            false,
            true,
            false,
            Vec::new(),
        );
        for (i, sk) in s.defenses.skill_proficiencies.iter().enumerate() {
            push(
                "DEFENSES",
                format!("skill #{i}"),
                format!("{sk} {:+}", skill_bonus(s, sk)),
                EditTarget::SkillProf(Some(i)),
                false,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "DEFENSES",
            "+ skill (p)".into(),
            String::new(),
            EditTarget::SkillProf(None),
            false,
            true,
            false,
            Vec::new(),
        );

        // One row: walk always, the rest only when set (the printed
        // block's convention); editing the row re-reads all five.
        let mut parts = vec![format!("walk {}", s.speeds.walk.unwrap_or(0))];
        for (name, ft) in [
            ("climb", s.speeds.climb),
            ("swim", s.speeds.swim),
            ("fly", s.speeds.fly),
            ("burrow", s.speeds.burrow),
        ] {
            if let Some(ft) = ft {
                parts.push(format!("{name} {ft}"));
            }
        }
        push(
            "SPEED",
            "speeds".into(),
            parts.join("  "),
            EditTarget::SpeedsRow,
            false,
            false,
            false,
            Vec::new(),
        );

        for t in &s.traits {
            let pills: Vec<String> = t.effects.iter().map(effect_pill).collect();
            let flagged = t
                .effects
                .iter()
                .any(|e| matches!(e, TraitEffect::CustomProseOnly));
            push(
                "TRAITS",
                t.name.clone(),
                pills.join(" "),
                EditTarget::Readonly,
                flagged,
                false,
                false,
                Vec::new(),
            );
        }
        push(
            "TRAITS",
            "+ trait (t)".into(),
            String::new(),
            EditTarget::Readonly,
            false,
            true,
            false,
            Vec::new(),
        );

        for (i, a) in s.actions.iter().enumerate() {
            push(
                "ACTIONS",
                a.name.clone(),
                kind_label(a.kind).into(),
                EditTarget::Action(i, ActionField::Kind),
                false,
                false,
                false,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "to hit".into(),
                a.to_hit.map_or("-".into(), |v| v.to_string()),
                EditTarget::Action(i, ActionField::ToHit),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "damage".into(),
                a.damage.as_ref().map_or("-".into(), |d| dice_text(d)),
                EditTarget::Action(i, ActionField::Damage),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "save DC".into(),
                a.save.map_or("-".into(), |(ab, dc)| {
                    format!("{:?} {dc}", ab).to_lowercase()
                }),
                EditTarget::Action(i, ActionField::SaveDc),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "recharge".into(),
                a.recharge.map_or("-".into(), |r| r.to_string()),
                EditTarget::Action(i, ActionField::Recharge),
                false,
                false,
                true,
                Vec::new(),
            );
            push(
                "ACTIONS",
                "targets".into(),
                a.targets_assumed.to_string(),
                EditTarget::Action(i, ActionField::Targets),
                false,
                false,
                true,
                Vec::new(),
            );
        }
        push(
            "ACTIONS",
            "+ action (a)".into(),
            String::new(),
            EditTarget::Readonly,
            false,
            true,
            false,
            Vec::new(),
        );

        push(
            "LEGENDARY",
            "actions".into(),
            s.legendary_actions.to_string(),
            EditTarget::LegendaryActions,
            false,
            false,
            false,
            Vec::new(),
        );

        // The defense add rows carry their example format as ghost
        // text (kept out of `value` so the edit field opens empty),
        // and an empty list reads "none" faintly before the ghost.
        for row in &mut rows {
            match row.target {
                EditTarget::Defense(li, None) => {
                    row.ghost = "poison / fire / bps".into();
                    row.empty = match li {
                        0 => s.defenses.resistances.is_empty(),
                        1 => s.defenses.immunities.is_empty(),
                        _ => s.defenses.vulnerabilities.is_empty(),
                    };
                }
                EditTarget::ConditionImmunity(None) => {
                    row.ghost = "stunned / charmed / paralyzed".into();
                    row.empty = s.defenses.condition_immunities.is_empty();
                }
                EditTarget::SaveProf(None) => {
                    row.ghost = "str dex con int wis cha".into();
                    row.empty = s.defenses.save_proficiencies.is_empty();
                }
                _ => {}
            }
        }
        rows
    }
}
