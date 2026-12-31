//! The initiative rail: a mirror of the staged roster (row =
//! staged order; no initiative field on the wire yet) and its
//! row-click focus observer.

use bevy::ui::{BackgroundColor, BorderColor, BorderRadius, CornerRadius};
use bevy::ui_widgets::{Activate, ActivateOnPress, Button};

use crate::mirror::TokenView;
use crate::theme::{ActiveTheme, UiFonts};

use super::style::*;
use super::*;

/// exactly the mockup artifact the guardrail warns about).
pub fn sync_init_rail(
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    tokens: Query<(&TokenView, &Transform)>,
    focus: Res<crate::input::Focus>,
    mut sig: Local<String>,
    mut commands: Commands,
    // NB: query the section by marker only. A freshly spawned
    // container has no `Children` component until its first child
    // lands, so `&Children` here matched nothing on the first
    // rebuild - rows never got parented, became root UI nodes, and
    // stacked at the window's top-left corner (the user's
    // "overlapping chips, same at every window size").
    sections: Query<Entity, With<CreatureSection>>,
) {
    // Roster signature: labels, factions, conditions, and cell —
    // any change rebuilds the strip. (Cheap: the roster is small.)
    let mut parts: Vec<String> = tokens
        .iter()
        .map(|(v, t)| {
            format!(
                "{}|{}|{}|{}|{}",
                v.label,
                v.instance,
                v.faction_str,
                v.conditions.join(","),
                crate::mirror::world_to_cell(t.translation)
            )
        })
        .collect();
    parts.sort(); // stable order independent of query iteration order
    // Focus rides the signature: the active row's ring border
    // thickens with the focus, so a focus change must
    // rebuild the strip (it used to be invisible until the roster
    // changed).
    parts.push(format!("sel:{:?}", focus.token));
    let new_sig = parts.join(";");
    if new_sig == *sig {
        return;
    }
    *sig = new_sig;

    let p = &theme.palette;
    // Clear old rows (despawn_all is the 0.20 idiom; the section
    // headers have no InitRow and stay).
    commands.despawn_all::<With<InitRow>>();
    // Rows in encounter order (query order == spawn order == the
    // staged encounter's token order).
    let mut roster: Vec<(&TokenView, &Transform)> = tokens.iter().collect();
    roster.sort_by_key(|(v, _)| v.order);
    for (i, (view, _)) in roster.iter().enumerate() {
        let ring = col(faction_ring(p, view.faction));
        let active = focus.token == Some(view.id);
        let row = commands
            .spawn((
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(3.0),
                    padding: UiRect::axes(Val::Px(4.0), Val::Px(6.0)),
                    flex_shrink: 0.0,
                    ..default()
                },
                InitRow(view.id),
                Button,
                ActivateOnPress,
                children![
                    // The combatant node: a bordered circle (the
                    // ring color is the faction; the border is the
                    // casing hairline).
                    (
                        Node {
                            width: Val::Px(30.0),
                            height: Val::Px(30.0),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(if active { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(CornerRadius {
                                x: Val::Px(15.0),
                                y: Val::Px(15.0)
                            }),
                            ..default()
                        },
                        BackgroundColor(col(p.surface_alt)),
                        BorderColor::all(ring),
                        children![
                            (
                                Text::new(view.instance_label.clone()),
                                TextFont {
                                    font: fonts.bold.clone().into(),
                                    font_size: FontSize::Px(13.0),
                                    ..default()
                                },
                                TextColor(col(p.text)),
                            ),
                            // Staged-order badge on the ring's
                            // bottom-right corner (reviewer): the
                            // number leaves the label line, the row
                            // gets its name back.
                            (
                                Node {
                                    position_type: PositionType::Absolute,
                                    right: Val::Px(-3.0),
                                    bottom: Val::Px(-3.0),
                                    width: Val::Px(14.0),
                                    height: Val::Px(14.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(CornerRadius {
                                        x: Val::Px(7.0),
                                        y: Val::Px(7.0)
                                    }),
                                    ..default()
                                },
                                BackgroundColor(col(p.bg)),
                                children![(
                                    Text::new(format!("{}", i + 1)),
                                    TextFont {
                                        font: fonts.bold.clone().into(),
                                        font_size: FontSize::Px(9.0),
                                        ..default()
                                    },
                                    TextColor(ring),
                                )],
                            ),
                        ],
                    ),
                    // Label (prose), truncated with an ellipsis to
                    // fit the rail (reviewer: "Ashen Lord 2" clipped
                    // the edge). The ordinal moved to the ring badge.
                    (
                        Node {
                            max_width: Val::Px(64.0),
                            ..default()
                        },
                        truncate_prose(&fonts, view.label.clone(), 11, p.text_dim),
                    ),
                ],
            ))
            .id();
        // Condition pills (compact, hairline-bordered; concentration
        // rides `warning`, everything else stays muted).
        for cond in &view.conditions {
            let pill = commands
                .spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(CornerRadius {
                            x: Val::Px(3.0),
                            y: Val::Px(3.0),
                        }),
                        ..default()
                    },
                    BackgroundColor(col(p.surface)),
                    BorderColor::all(col(if cond == "concentrating" {
                        p.warning
                    } else {
                        p.border
                    })),
                    children![(
                        Text::new(cond_abbr(cond)),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(9.0),
                            ..default()
                        },
                        TextColor(col(if cond == "concentrating" {
                            p.warning
                        } else {
                            p.text_faint
                        })),
                    )],
                ))
                .id();
            commands.entity(row).add_child(pill);
        }
        for section in sections.iter() {
            commands.entity(section).add_child(row);
        }
    }
}

/// Clicking an initiative-rail row selects its token (re-clicking
/// deselects, matching map token clicks). The hover_preview system
/// gates on focus changes, so the path preview recomputes for
/// the new focus under a stationary cursor.
pub fn on_init_row_activate(
    ev: On<Activate>,
    rows: Query<&InitRow, With<Button>>,
    parents: Query<&ChildOf>,
    mut focus: ResMut<crate::input::Focus>,
) {
    // The Activate event bubbles from the clicked child (text,
    // pill) to the row Button; walk up to the row.
    let mut e = ev.entity;
    loop {
        if let Ok(row) = rows.get(e) {
            focus.token = if focus.token == Some(row.0) {
                None
            } else {
                Some(row.0)
            };
            return;
        }
        let Ok(parent) = parents.get(e) else { return };
        e = parent.0;
    }
}

/// The rail's compact condition label (18px pills: `CONC`,
/// `PRONE`). `Token.conditions` carries free-form strings; the
/// concentration flag is mirrored as its own condition name.
#[must_use]
pub(super) fn cond_abbr(cond: &str) -> String {
    match cond {
        "concentrating" => "CONC".into(),
        "prone" => "PRONE".into(),
        "restrained" => "RESTR".into(),
        "stunned" => "STUN".into(),
        "poisoned" => "POISN".into(),
        other => other[..other.len().min(6)].to_uppercase(),
    }
}
