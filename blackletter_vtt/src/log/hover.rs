//! Hover substrate: the pointer observers on entity segments and
//! the reticle + tooltip visuals they arm.

use bevy::prelude::*;

use blackletter_protocol::ids::TokenId;

use super::entry::EntityKind;
use super::observers::LogEntityRef;
use super::state::LogHover;

/// Hover entry on an entity segment: arm the reticle/tooltip.
pub fn on_log_pointer_over(
    ev: On<bevy::picking::events::PointerOver>,
    refs: Query<&LogEntityRef>,
    mut hover: ResMut<LogHover>,
) {
    let Ok(r) = refs.get(ev.entity) else { return };
    // Only Token and Spell spans hover-pop (creature/item are
    // reserved variants with no surfaces yet).
    if !matches!(r.kind, EntityKind::Token | EntityKind::Spell) {
        return;
    }
    let next = (r.kind, r.id.clone());
    if hover.target != Some(next.clone()) {
        hover.target = Some(next);
        hover.at = ev.pointer.position;
    }
}

/// Hover exit: clear only if this exact segment is still armed (the
/// entry for the next segment may already have re-armed it).
pub fn on_log_pointer_out(
    ev: On<bevy::picking::events::PointerOut>,
    refs: Query<&LogEntityRef>,
    mut hover: ResMut<LogHover>,
) {
    let Ok(r) = refs.get(ev.entity) else { return };
    if hover
        .target
        .as_ref()
        .is_some_and(|(k, id)| *k == r.kind && *id == r.id)
    {
        hover.target = None;
    }
}

/// The hover reticle: a static ring at the hovered token's cell
/// (the plan's cross-highlight, reusing the Ping's visual voice —
/// warning-colored, DM_LAYER only: hover is the DM's pointer).
#[derive(Component)]
pub struct LogReticle;

/// The hover tooltip (pointer-anchored; see LogHover).
#[derive(Component)]
pub struct LogTooltip;

/// The hover visuals' despawn query (clippy's type_complexity: the
/// Or-filter is the whole point, name it once).
type HoverVisualQuery<'w, 's> = Query<'w, 's, Entity, Or<(With<LogReticle>, With<LogTooltip>)>>;

/// Rebuild the reticle + tooltip when the hover target changes.
#[allow(clippy::too_many_arguments)]
pub fn log_hover_visuals(
    hover: Res<LogHover>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    windows: Query<&Window>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    corpus: Res<crate::rolls::CorpusRes>,
    mut last: Local<Option<(EntityKind, String)>>,
    mut commands: Commands,
    old: HoverVisualQuery,
) {
    if *last == hover.target {
        return;
    }
    *last = hover.target.clone();
    for e in old.iter() {
        commands.entity(e).despawn();
    }
    let Some((kind, id)) = hover.target.clone() else {
        return;
    };
    let p = &theme.palette;
    match kind {
        EntityKind::Token => {
            let Ok(id) = id.parse::<TokenId>() else {
                return;
            };
            let Some((view, t)) = tokens.iter().find(|(v, _)| v.id == id) else {
                return;
            };
            // Reticle: a warning-colored outline square one ring
            // larger than the cell, just above the token stack.
            let mut ring = crate::chrome::col(p.warning);
            ring.set_alpha(0.85);
            commands.spawn((
                Sprite::from_color(ring, Vec2::splat(crate::mirror::CELL_PX * 1.12)),
                Transform::from_translation(t.translation + Vec3::Z * 0.02),
                LogReticle,
                crate::app::DM_LAYER,
            ));
            // Status tooltip: the DM's own view of the token (the
            // mirror holds viewer-resolved values; this window is
            // the DM cockpit).
            let hp = match view.decoy_hp {
                Some((c, m)) => format!("{c}/{m} [decoy]"),
                None => format!("{}/{}", view.hp_current, view.hp_max),
            };
            let mut lines = vec![
                format!(
                    "{} \u{b7} {}",
                    view.label,
                    crate::mirror::faction_str(view.faction)
                ),
                format!("HP {hp}"),
            ];
            if !view.conditions.is_empty() {
                lines.push(view.conditions.join(", "));
            }
            if let Some((b, d)) = view.light {
                lines.push(format!("light {b}/{d} ft"));
            }
            spawn_tooltip(
                &mut commands,
                &fonts,
                p,
                cams,
                hover.at,
                windows.single().ok(),
                lines,
            );
        }
        EntityKind::Spell => {
            let bundle = corpus.0.get();
            let Some(sp) = bundle.corpus.spell(&id) else {
                return;
            };
            let head = format!(
                "{} \u{b7} {}{}",
                sp.name,
                if sp.level == 0 {
                    "cantrip".to_string()
                } else {
                    format!("level {}", sp.level)
                },
                if sp.concentration {
                    " \u{b7} concentration"
                } else {
                    ""
                },
            );
            let mut lines = vec![
                head,
                format!(
                    "{} \u{b7} {} \u{b7} {}",
                    sp.casting_time, sp.range, sp.duration
                ),
            ];
            if let Some(first) = sp.desc.first() {
                // Truncate: the popover is a summary, not the page.
                let cut: String = first.chars().take(220).collect();
                lines.push(
                    cut + if first.chars().count() > 220 {
                        "\u{2026}"
                    } else {
                        ""
                    },
                );
            }
            spawn_tooltip(
                &mut commands,
                &fonts,
                p,
                cams,
                hover.at,
                windows.single().ok(),
                lines,
            );
        }
        _ => {}
    }
}

fn spawn_tooltip(
    commands: &mut Commands,
    fonts: &crate::theme::UiFonts,
    p: &blackletter_theme::Palette,
    cams: Res<crate::chrome::TableCameras>,
    at: Vec2,
    window: Option<&Window>,
    lines: Vec<String>,
) {
    // Pointer-anchored, clamped inside the window (the ledger's
    // scroll body clips ChildOf-anchored popovers, so the tooltip
    // rides the window root instead; Bevy UI's Absolute bottom is
    // measured from the window's bottom edge).
    let (Some(win), width) = (window, 260.0f32) else {
        return;
    };
    let x = (at.x + 14.0).min(win.width() - width - 8.0).max(8.0);
    let bottom_from_top = at.y + 14.0; // tooltip top near the pointer
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(x),
                top: Val::Px(bottom_from_top),
                width: Val::Px(width),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface_alt)),
            BorderColor::all(crate::chrome::col(p.border_strong)),
            LogTooltip,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();
    for (i, line) in lines.iter().enumerate() {
        commands.entity(root).with_child((
            Text::new(line),
            TextFont {
                font: if i == 0 {
                    fonts.bold.clone()
                } else {
                    fonts.regular.clone()
                }
                .into(),
                font_size: FontSize::Px(if i == 0 { 11.0 } else { 10.0 }),
                ..default()
            },
            TextColor(crate::chrome::col(if i == 0 { p.text } else { p.text_dim })),
        ));
    }
}
