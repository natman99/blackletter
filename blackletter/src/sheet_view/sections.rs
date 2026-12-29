//! The Basic-tab section renderers (abilities, skills) of `SheetView`.

use super::*;
use crate::sheet_view::diffs::ability_row_text;

impl SheetView {
    pub(super) fn abilities_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        self.section_frame(
            None,
            SCORE_ROWS
                .iter()
                .enumerate()
                .map(|(i, score)| self.row(i, ability_row_text(c, *score), cx))
                .collect::<Vec<_>>(),
            vec![],
        )
    }

    pub(super) fn skills_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let skills: Vec<_> = Skill::ALL
            .iter()
            .enumerate()
            .map(|(i, skill)| {
                let prof = c.skills.proficiencies.contains(*skill);
                let total = c.skill_check(skill);
                self.row_gutter(
                    i,
                    Some((
                        if prof { "\u{25c6}" } else { "\u{25c7}" },
                        if prof {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    skill.to_string(),
                    vec![
                        div()
                            .text_color(theme::text())
                            .child(format!("{total:+}"))
                            .into_any_element(),
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(format!("({})", c.skills.score_for(skill)))
                            .into_any_element(),
                    ],
                    cx,
                )
            })
            .collect();
        let saves: Vec<_> = SCORE_ROWS
            .iter()
            .enumerate()
            .map(|(i, score)| {
                let on = match score {
                    Score::Str => c.saving_throws.str,
                    Score::Dex => c.saving_throws.dex,
                    Score::Con => c.saving_throws.con,
                    Score::Int => c.saving_throws.int,
                    Score::Wis => c.saving_throws.wis,
                    Score::Cha => c.saving_throws.cha,
                };
                self.row_gutter(
                    18 + i,
                    Some((
                        if on { "\u{25c6}" } else { "\u{25c7}" },
                        if on {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    format!("{score} save"),
                    Vec::new(),
                    cx,
                )
            })
            .collect();
        let profs: Vec<_> = PROF_LABELS
            .iter()
            .enumerate()
            .map(|(i, (label, kind))| {
                let on = match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.contains(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.contains(*w),
                };
                self.row_gutter(
                    24 + i,
                    Some((
                        if on { "\u{25c6}" } else { "\u{25c7}" },
                        if on {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    label.to_string(),
                    Vec::new(),
                    cx,
                )
            })
            .collect();
        let mut rows = skills;
        rows.push(
            div()
                .mt_2()
                .text_sm()
                .text_color(theme::dim())
                .child("SAVING THROWS")
                .into_any_element(),
        );
        rows.extend(saves);
        rows.push(
            div()
                .mt_2()
                .text_sm()
                .text_color(theme::dim())
                .child("PROFICIENCIES")
                .into_any_element(),
        );
        rows.extend(profs);
        self.section_frame(
            None,
            rows,
            vec![
                div()
                    .px_2()
                    .pb_1()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(if c.proficiencies.specific.is_empty() {
                        "specific: —".to_string()
                    } else {
                        format!(
                            "specific: {}",
                            c.proficiencies
                                .specific
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
                    .into_any_element(),
            ],
        )
    }
}
