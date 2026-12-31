//! The effects section of the left sidebar (Typeset Ledger): the
//! initiative rail's second half. The rail splits into two named
//! sections — CREATURES (the staged turn order, `init_rail.rs`) and
//! EFFECTS (every live zone: a role-colored dot, the truncated
//! name, and the tether glyph when a caster holds it).
//!
//! The section is the list-view twin of the map badge: clicking a
//! row selects the zone (the same `ZoneFocus` the badge click sets,
//! so the map chip grows its `×` and the tether drag can start from
//! either surface), and a selected row carries its own `×` remove
//! button. Zone removal is the actor's `EndZone` — the same command
//! the badge chip and `q` send, so there is one teardown path.

use bevy::ui::{BackgroundColor, BorderColor, BorderRadius, CornerRadius};
use bevy::ui_widgets::{Activate, ActivateOnPress, Button};

use blackletter_protocol::ids::ZoneId;

use crate::mirror::ZoneMirror;
use crate::theme::{ActiveTheme, UiFonts};
use crate::zone_badges::{ZoneFocus, badge_label};
use crate::zone_render::ZoneRole;

use super::*;

/// Marks an effects-section row (click selects the zone).
#[derive(Component)]
pub struct EffectRow(pub ZoneId);

/// Marks the row's `×` remove button (only present while selected).
#[derive(Component)]
pub struct EffectRowRemove(pub ZoneId);

/// Rebuild the effects section when the zone set, the selection, or
/// the theme changed (the same signature discipline as the creature
/// rows — zero idle redraw).
#[allow(clippy::too_many_arguments)]
pub fn sync_effects_section(
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    mirror: Res<ZoneMirror>,
    focus: Res<ZoneFocus>,
    mut sig: Local<String>,
    mut commands: Commands,
    sections: Query<(Entity, &Children), With<EffectsSection>>,
    rows: Query<(), (With<EffectRow>, Without<InitRow>)>,
) {
    let mut parts: Vec<String> = mirror
        .zones
        .iter()
        .map(|z| {
            format!(
                "{}|{}|{:?}|{:?}",
                z.id,
                z.label,
                z.role,
                z.caster.map(|c| c.to_string())
            )
        })
        .collect();
    parts.sort();
    parts.push(format!("sel:{:?}", focus.0));
    let new_sig = parts.join(";");
    if new_sig == *sig {
        return;
    }
    *sig = new_sig;

    // Clear old rows (the section's own header, spawned with the
    // container in spawn.rs, has no EffectRow and stays).
    for (_section, children) in sections.iter() {
        for child in children.iter() {
            if rows.get(child).is_ok() {
                commands.entity(child).despawn();
            }
        }
    }

    let p = &theme.palette;
    for z in &mirror.zones {
        let selected = focus.0 == Some(z.id);
        let dot = match z.role {
            ZoneRole::Terrain => p.warning,
            ZoneRole::Hazard => p.danger,
            ZoneRole::Control | ZoneRole::Aura => p.arcane,
            ZoneRole::Neutral => p.text_dim,
        };
        let row = commands
            .spawn((
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(4.0),
                    padding: UiRect::axes(Val::Px(5.0), Val::Px(4.0)),
                    flex_shrink: 0.0,
                    border: UiRect::all(Val::Px(if selected { 1.0 } else { 0.0 })),
                    ..default()
                },
                EffectRow(z.id),
                Button,
                ActivateOnPress,
                BorderColor::all(col(if selected { p.accent } else { p.border })),
                BackgroundColor(col(if selected { p.surface_alt } else { p.surface })),
            ))
            .id();
        // The role dot (the zone's semantic color: the same voice as
        // its perimeter, readable before the name is).
        let dot_e = commands
            .spawn((
                Node {
                    width: Val::Px(8.0),
                    height: Val::Px(8.0),
                    flex_shrink: 0.0,
                    border_radius: BorderRadius::all(CornerRadius {
                        x: Val::Px(4.0),
                        y: Val::Px(4.0),
                    }),
                    ..default()
                },
                BackgroundColor(col(dot)),
            ))
            .id();
        commands.entity(row).add_child(dot_e);
        // The name (mono, tiny, truncated to the rail) with the
        // tether glyph prefix when a caster holds the zone.
        let name = if z.caster.is_some() {
            format!("\u{25ce}{}", badge_label(&z.label))
        } else {
            badge_label(&z.label)
        };
        let name_e = commands
            .spawn((
                Text::new(name),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(9.0),
                    ..default()
                },
                TextColor(col(p.text)),
            ))
            .id();
        commands.entity(row).add_child(name_e);
        // The remove button, only while selected (progressive
        // disclosure, same rule as the map badge's `x`).
        if selected {
            let x = commands
                .spawn((
                    Node {
                        width: Val::Px(14.0),
                        height: Val::Px(14.0),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    EffectRowRemove(z.id),
                    Button,
                    ActivateOnPress,
                    children![(
                        Text::new("\u{d7}"),
                        TextFont {
                            font: fonts.bold.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(col(p.danger)),
                    )],
                ))
                .id();
            commands.entity(row).add_child(x);
        }
        for (section, _) in sections.iter() {
            commands.entity(section).add_child(row);
        }
    }
}

/// Row click selects the zone (re-click deselects — the token and
/// badge idiom); the `×` button ends the zone. One observer, two
/// intents: the remove button is checked first and the walk-up stops
/// at the first row it finds.
pub fn on_effect_row_activate(
    ev: On<Activate>,
    removes: Query<&EffectRowRemove, With<Button>>,
    rows: Query<&EffectRow, With<Button>>,
    parents: Query<&ChildOf>,
    mut focus: ResMut<ZoneFocus>,
    session: Res<crate::session::LocalSession>,
) {
    let mut e = ev.entity;
    loop {
        if let Ok(r) = removes.get(e) {
            session.send(crate::session::SessionIn::Command(
                session.dm_session,
                blackletter_protocol::commands::ClientCommand {
                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: blackletter_protocol::commands::CommandPayload::EndZone { zone: r.0 },
                },
            ));
            return;
        }
        if let Ok(row) = rows.get(e) {
            focus.0 = if focus.0 == Some(row.0) {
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
