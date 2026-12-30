//! Map overlays with the plan §3.7 cartographic language: tactical
//! paths, token rings, and (later) AoE borders carry a 1px solid
//! `bg` outer knock-out stroke — the *casing* — so overlays stay
//! legible over busy painted textures; floating readouts sit in
//! solid `surface_alt` pills with a 1px `border_strong` rule.
//!
//! The casing for sprites is a `bg` quad 2px larger, one z behind
//! the fill (no shadows, per plan). AoE rendering does not exist
//! yet; when it lands it reuses `cased_quad` with the `aoe_fill`/
//! `aoe_stroke` tokens.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::ui::{BackgroundColor, BorderColor, UiTargetCamera};

use crate::chrome::{TableCameras, col};
use crate::input::{Focus, MovePreview};
use crate::mirror::{CELL_PX, TokenView};
use crate::theme::ActiveTheme;
use bevy::window::PrimaryWindow;

/// A cased quad (plan §3.7): `fill` at `size` with a 1px `bg`
/// knock-out stroke — a `bg` quad 2px larger, 1 z behind, as a
/// child (children inherit the transform, so callers set the
/// parent's position once).
#[must_use]
pub fn cased_quad(size: Vec2, fill: Color, bg: Color) -> impl Bundle {
    (
        Sprite::from_color(fill, size),
        children![(
            Sprite::from_color(bg, size + Vec2::splat(2.0)),
            Transform::from_xyz(0.0, 0.0, -1.0),
        )],
    )
}

/// Marks the focus ring (rebuilt when the focus changes).
#[derive(Component)]
pub struct FocusRing;

/// Ring the selected token: `token_ring` fill around the token body,
/// `bg` casing outside it. Behind the token (z -0.5) so the token
/// body covers the ring's interior.
pub fn draw_focus_ring(
    focus: Res<Focus>,
    mut last: Local<Option<blackletter_protocol::ids::TokenId>>,
    theme: Res<ActiveTheme>,
    tokens: Query<(&TokenView, &Transform)>,
    mut commands: Commands,
) {
    if *last == focus.token && !theme.is_changed() {
        return;
    }
    *last = focus.token;
    commands.despawn_all::<With<FocusRing>>();
    let Some(sel) = focus.token else { return };
    let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) else {
        return;
    };
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let size = Vec2::splat(CELL_PX * 0.8 + 6.0);
    commands.spawn((
        cased_quad(size, col(m.token_ring), col(p.bg)),
        // Behind the token body (z 0): the ring reads as an outline.
        Transform::from_translation(t.translation + Vec3::new(0.0, 0.0, -0.5)),
        FocusRing,
        // DM-side: the focus is the DM's hover state, not table
        // content — the player window must not show what the DM has
        // selected (infosec: focus is not client-sent state).
        crate::app::DM_LAYER,
    ));
}

/// Marks the turn-start anchor pip (rebuilt when the anchor moves).
#[derive(Component)]
pub struct TurnAnchorPip;

/// The turn-start anchor (todo 2026-12-23: "on a token's turn, show
/// its starting position and absolute distance from that"). A hollow
/// ghost pip (bg-cased `text`-colored ring, smaller than the token)
/// at the cell the selected token occupied when it was selected —
/// the "it started here" mark for revisions and corrections. The
/// absolute distance number rides the readout pill (`readout_pill`).
/// DM-side only: like the focus ring, it is cockpit state.
pub fn draw_turn_anchor(
    focus: Res<Focus>,
    mut last: Local<
        Option<(
            blackletter_protocol::ids::TokenId,
            blackletter_table::grid::Pos,
        )>,
    >,
    theme: Res<ActiveTheme>,
    mut commands: Commands,
) {
    let anchor = focus
        .token
        .and_then(|t| focus.turn_start.filter(|(id, _)| *id == t));
    if *last == anchor && !theme.is_changed() {
        return;
    }
    *last = anchor;
    commands.despawn_all::<With<TurnAnchorPip>>();
    let Some((_, pos)) = anchor else { return };
    let p = &theme.palette;
    let size = Vec2::splat(CELL_PX * 0.45);
    let mut ghost = col(p.text);
    ghost.set_alpha(0.35);
    commands.spawn((
        cased_quad(size, ghost, col(p.bg)),
        Transform::from_translation(crate::mirror::cell_to_world(pos) + Vec3::Z * 0.4),
        TurnAnchorPip,
        crate::app::DM_LAYER,
    ));
}

/// Marks the cover sightline overlay (rebuilt on focus/hover change).
#[derive(Component)]
pub struct SightlineQuad;

/// The targeting sightline (Typeset Ledger: "Targeting & Cover
/// Sightline — crisp 1px accent dimension line with perpendicular
/// end-ticks; any wall/pillar intersection that grants Half (+2) or
/// Three-Quarters (+5) cover stamps a tiny warn notch + mono
/// `+2 COV` label at the impact point").
///
/// Drawn when a token is focused and the cursor is over the board:
/// the same focus->cursor pair the pill's range readout uses, so
/// aiming a ranged attack reads as geometry, not just a number.
/// The verdict comes from `blackletter_table::grid::cover_between`
/// (the 2014 corner-ray cast, Step A) — the same geometry the rules
/// engine will use when attacks resolve, so the table and the DM's
/// eye never disagree.
///
/// Event-driven like every other overlay: rebuilt only when the
/// focused token, the hovered cell, or the theme changes.
#[allow(
    clippy::too_many_lines,
    reason = "one straight-line draw: line, ticks, notches, label"
)]
pub fn draw_sightline(
    focus: Res<Focus>,
    preview: Res<MovePreview>,
    tokens: Query<(&TokenView, &Transform)>,
    map: Res<crate::mapload::TableMap>,
    theme: Res<ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    mut last: Local<(
        Option<blackletter_protocol::ids::TokenId>,
        Option<blackletter_table::grid::Pos>,
    )>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    let key = (focus.token, preview.hover);
    if *last == key && !theme.is_changed() {
        return;
    }
    *last = key;
    commands.despawn_all::<With<SightlineQuad>>();
    let (Some(sel), Some(cell)) = (focus.token, preview.hover) else {
        return;
    };
    let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) else {
        return;
    };
    let from = crate::mirror::world_to_cell(t.translation);
    if from == cell {
        return;
    }
    let p = &theme.palette;
    // Sight blocking follows the same predicate the pill's LoS gate
    // and the fog use: blocked cells stop sight, off-map is
    // transparent.
    let blocked_cell =
        |q: blackletter_table::grid::Pos| map.cells.get(&q).is_some_and(|c| c.blocked);
    // Other tokens' spaces are the creature layer (endpoints exempt
    // inside cover_between itself).
    let occupant = |q: blackletter_table::grid::Pos| {
        tokens
            .iter()
            .any(|(v, tt)| v.id != sel && crate::mirror::world_to_cell(tt.translation) == q)
    };
    let verdict = blackletter_table::grid::cover_between(blocked_cell, occupant, from, cell);

    let a = crate::mirror::cell_to_world(from).xy();
    let b = crate::mirror::cell_to_world(cell).xy();
    let d = b - a;
    let len = d.length();
    if len <= 0.0 {
        return;
    }
    let angle = d.y.atan2(d.x);
    let mid = (a + b) * 0.5;
    let hair = crate::grammar::HAIRLINE_PX;
    // Total cover: the line itself reads as denied — dashed danger
    // with an X at the first blocker, no end-tick at the target.
    let total = verdict.cover == blackletter_table::grid::Cover::Total;
    let line_col = if total {
        col(p.danger).with_alpha(0.85)
    } else {
        col(p.accent).with_alpha(0.85)
    };
    if total {
        // Dashed hairline (grammar: dashed = projected/denied).
        let n = (len / 10.0).max(1.0).ceil() as usize;
        let step = len / n as f32;
        for k in 0..n {
            let at = a + d.normalize_or_zero() * ((k as f32 + 0.5) * step);
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(step * 0.6, hair))),
                MeshMaterial2d(materials.add(ColorMaterial::from(line_col))),
                Transform::from_xyz(at.x, at.y, crate::grammar::z::SIGHTLINES),
                SightlineQuad,
                crate::app::DM_LAYER,
            ));
        }
    } else {
        // Solid 1px accent hairline + 1px bg casing (grammar:
        // HAIRLINE + universal casing).
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(len + 2.0, hair + 2.0))),
            MeshMaterial2d(materials.add(ColorMaterial::from(col(p.bg)))),
            Transform::from_xyz(mid.x, mid.y, crate::grammar::z::SIGHTLINES)
                .with_rotation(Quat::from_rotation_z(angle)),
            SightlineQuad,
            crate::app::DM_LAYER,
        ));
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(len, hair))),
            MeshMaterial2d(materials.add(ColorMaterial::from(line_col))),
            Transform::from_xyz(mid.x, mid.y, crate::grammar::z::SIGHTLINES + 0.05)
                .with_rotation(Quat::from_rotation_z(angle)),
            SightlineQuad,
            crate::app::DM_LAYER,
        ));
        // Perpendicular end-ticks at both ends (dimension-line
        // idiom): short hairlines across the line's ends.
        for end in [a, b] {
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(hair, 9.0))),
                MeshMaterial2d(materials.add(ColorMaterial::from(line_col))),
                Transform::from_xyz(end.x, end.y, crate::grammar::z::SIGHTLINES + 0.05)
                    .with_rotation(Quat::from_rotation_z(angle + std::f32::consts::FRAC_PI_2)),
                SightlineQuad,
                crate::app::DM_LAYER,
            ));
        }
    }
    // Cover stamp: a warn notch at the first blocking cell + the
    // mono verdict label offset off the line (the Ledger's
    // "+2 COV" at the impact point).
    if let Some(&first) = verdict.blockers.first() {
        let at = crate::mirror::cell_to_world(first).xy();
        let notch = col(p.warning).with_alpha(0.95);
        // The notch: a small + (two hairline bars) cased in bg.
        for rot in [0.0, std::f32::consts::FRAC_PI_2] {
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(11.0, hair + 2.0))),
                MeshMaterial2d(materials.add(ColorMaterial::from(col(p.bg)))),
                Transform::from_xyz(at.x, at.y, crate::grammar::z::SIGHTLINES + 0.1)
                    .with_rotation(Quat::from_rotation_z(rot)),
                SightlineQuad,
                crate::app::DM_LAYER,
            ));
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(9.0, hair))),
                MeshMaterial2d(materials.add(ColorMaterial::from(notch))),
                Transform::from_xyz(at.x, at.y, crate::grammar::z::SIGHTLINES + 0.15)
                    .with_rotation(Quat::from_rotation_z(rot)),
                SightlineQuad,
                crate::app::DM_LAYER,
            ));
        }
        let (label, lcol) = match verdict.cover {
            blackletter_table::grid::Cover::Half => ("+2 COV", p.warning),
            blackletter_table::grid::Cover::ThreeQuarters => ("+5 COV", p.warning),
            blackletter_table::grid::Cover::Total => ("NO LoE", p.danger),
            blackletter_table::grid::Cover::None => ("", p.text),
        };
        if !label.is_empty() {
            // Offset perpendicular off the line so the stamp never
            // sits on the hairline itself.
            let perp = Vec2::new(-d.y, d.x).normalize_or_zero() * 16.0;
            commands.spawn((
                Text2d(label.to_string()),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(col(lcol)),
                Transform::from_xyz(
                    at.x + perp.x,
                    at.y + perp.y,
                    crate::grammar::z::SIGHTLINES + 0.2,
                ),
                SightlineQuad,
                crate::app::DM_LAYER,
            ));
        }
    }
}

/// The pill's text as colored runs (0.20: multi-colored text is
/// sibling `Text` nodes, not sections inside one). `sections`
/// carries the amber-flagged fragments of `label`; the rest renders
/// in `text`. Returns spawn-ready child bundles.
fn pill_runs(
    label: &str,
    sections: &[(String, bool)],
    p: &blackletter_theme::Palette,
) -> Vec<(String, Color)> {
    let mut runs: Vec<(String, bool)> = Vec::new();
    let mut rest = label;
    for (frag, amber) in sections {
        if let Some(idx) = rest.find(frag.as_str()) {
            if idx > 0 {
                runs.push((rest[..idx].to_string(), false));
            }
            runs.push((frag.clone(), *amber));
            rest = &rest[idx + frag.len()..];
        }
    }
    if !rest.is_empty() {
        runs.push((rest.to_string(), false));
    }
    runs.into_iter()
        .map(|(t, amber)| (t, col(if amber { p.warning } else { p.text })))
        .collect()
}

/// Marks a readout pill UI root, bound to its window + camera.
#[derive(Component)]
pub struct ReadoutPill {
    pub window: Entity,
}

/// Marks the pill's text node (a child of the root: the root's
/// marker does not cover children, so text updates need their own
/// handle).
#[derive(Component)]
pub struct ReadoutText;

/// The floating readout pill (plan §3.7), one per window: follows
/// that window's cursor, in a solid `surface_alt` pill with a 1px
/// `border_strong` rule.
///
/// Infosec (plan's visibility model — the pill obeys what each
/// viewer is allowed to know):
/// - **DM pill:** hovered cell always, live path cost, selected
///   token's true label + HP.
/// - **Player pill:** hovered cell only when explored (coords over
///   unexplored fog would leak the shape of unsurveyed space);
///   selected token's label + HP obey the decoy mask. No path
///   preview: that is DM hover state.
///
/// The label string doubles as the change key: the pill rebuilds
/// only when its text actually changes; position follows the cursor
/// with one Node write per frame.
pub fn readout_pill(
    windows: Query<(Entity, &Window)>,
    dm_window: Query<Entity, With<PrimaryWindow>>,
    cams: Query<(&Transform, &Projection)>,
    preview: Res<MovePreview>,
    focus: Res<Focus>,
    zones: Res<crate::zones::ZoneState>,
    tokens: Query<(&TokenView, &Transform)>,
    fog: Res<crate::fog::FogState>,
    map: Res<crate::mapload::TableMap>,
    theme: Res<ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cfg: Res<crate::config::TableConfig>,
    table_cams: Res<TableCameras>,
    mut commands: Commands,
    // Children ride the same entities as the pill itself, so one
    // query covers both (param-count budget: Bevy's SystemParam
    // tuple impls top out at 16).
    mut pills: Query<(Entity, &ReadoutPill, &mut Node, &Children)>,
    // (window entity, label) last shown, per pill slot.
    mut shown: Local<HashMap<Entity, (String, Entity)>>,
) {
    let dm_win = dm_window.single().ok();
    let p = &theme.palette;

    for (win, window) in windows.iter() {
        let is_dm = Some(win) == dm_win;
        let cam = if is_dm {
            Some(table_cams.dm)
        } else {
            table_cams.player
        };
        // No camera for this window (player window closed): skip.
        let Some(cam) = cam else { continue };
        let Ok((xf, proj)) = cams.get(cam) else {
            continue;
        };
        let Projection::Orthographic(ortho) = proj else {
            continue;
        };
        let Some(cursor) = window.cursor_position() else {
            // Cursor outside this window: drop its pill.
            for (e, pill, _, _) in pills.iter() {
                if pill.window == win {
                    commands.entity(e).despawn();
                }
            }
            shown.remove(&win);
            continue;
        };
        let size = window.size();
        let cell = crate::input::window_px_to_cell(
            cursor.x,
            cursor.y,
            size.x,
            size.y,
            xf.translation.xy(),
            ortho.scale,
        );

        // Sections, not one flat string: the range readout turns
        // `warning` amber when line of sight is broken (soft
        // warning, never a lock — plan's UX invariant). The change
        // key is the concatenated text plus the amber flag.
        let mut label = String::new();
        let mut sections: Vec<(String, bool)> = Vec::new();
        if is_dm {
            label.push_str(&format!("{}, {}", cell.0, cell.1));
            // Zone brush open: the size + shape rides the pill next
            // to the coords (user 2026-12-30) — the wheel steps 5
            // ft, so the number is the live sizing readout.
            if zones.brush != crate::zones::ZoneBrush::Off {
                let shape_word = match zones.brush {
                    crate::zones::ZoneBrush::Circle => "circle",
                    crate::zones::ZoneBrush::Square => "square",
                    crate::zones::ZoneBrush::Off => "",
                };
                label.push_str(&format!(" \u{b7} {} ft {shape_word}", zones.size_ft()));
            }
            // Distance finder open: the live radius from the
            // selected token to the cursor.
            if zones.finder.open && zones.finder.radius_ft > 0 {
                label.push_str(&format!(" \u{b7} radius {} ft", zones.finder.radius_ft));
            }
            if preview.path.len() > 1 {
                // The dimension tag speaks the line-style language:
                // past the speed bound the path itself is dashed
                // amber, and the tag says DASH in the same `warning`
                // amber so the number and the geometry agree
                // (grammar: dashed = over-limit). The DASH word is
                // its own amber section run.
                let over = preview.cost_ft > crate::input::SPEED_FT;
                label.push_str(&format!(
                    " \u{b7} {} ft{}",
                    preview.cost_ft,
                    if over { " \u{b7} DASH" } else { "" }
                ));
                if over {
                    sections.push((" \u{b7} DASH".into(), true));
                }
            }
            // Absolute straight-line distance from the selected
            // token to the cursor (todo 2026-12-23: "absolute
            // distance number for measuring spells"): the grid
            // distance under the configured diagonal mode — the
            // same counting rule the SRD uses for range. Terrain
            // ignored: range is geometry, not movement.
            //
            // LoS gate (user 2026-12-23): the number turns amber
            // when a wall breaks the straight line — the range is
            // known but suspect. Soft warning only: no hard block,
            // per the plan's "soft warnings, never hard locks".
            if let Some(sel) = focus.token
                && let Some((view, t)) = tokens.iter().find(|(v, _)| v.id == sel)
            {
                let from = crate::mirror::world_to_cell(t.translation);
                let ft = blackletter_table::grid::grid_distance(cfg.diagonals, from, cell);
                let blocked = !blackletter_table::grid::line_of_sight(
                    // Walls block sight; cells outside the map are
                    // transparent (same convention as the
                    // pathfinder's missing-cell handling).
                    |p| !map.cells.get(&p).is_some_and(|c| c.blocked),
                    from,
                    cell,
                );
                let txt = format!(
                    " \u{b7} {} {} ft{}",
                    view.label,
                    ft,
                    if blocked { " (no LoS)" } else { "" }
                );
                label.push_str(&txt);
                if blocked {
                    sections.push((txt, true));
                }
            }
            // Turn travel: absolute distance from the turn-start
            // anchor to the token's CURRENT cell (the pip on the
            // board marks where it began).
            if let Some((id, start)) = focus.turn_start
                && focus.token == Some(id)
                && let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == id)
            {
                let now = crate::mirror::world_to_cell(t.translation);
                if now != start {
                    let ft = blackletter_table::grid::grid_distance(cfg.diagonals, start, now);
                    label.push_str(&format!(" \u{b7} turn {} ft", ft));
                }
            }
            // The pill stays minimal on-canvas telemetry (reviewer
            // 2026-12-23): coords, range, LoS, turn travel. HP and
            // the newest roll live in the inspector (the roll also
            // rides the reaction menu's header) — a fat pill sat
            // over the token being moved.
        } else {
            // Player infosec: coords only over explored cells; no
            // DM hover state. Focus is DM-side state in this
            // local app (one shared world): a real player client
            // would have its own focus, so until per-window
            // focus lands, the player pill shows none.
            if !fog.is_fogged(cell) {
                label.push_str(&format!("{}, {}", cell.0, cell.1));
            }
        }

        // Existing pill for this window? Update position; rebuild
        // text only when the label changed.
        let existing = pills
            .iter()
            .find(|(_, pill, _, _)| pill.window == win)
            .map(|(e, _, _, _)| e);
        if let Some(e) = existing {
            let (left, top) = pill_anchor(cursor.x, cursor.y, size.x, size.y);
            let kids = if let Ok((_, _, mut node, kids)) = pills.get_mut(e) {
                node.left = Val::Px(left);
                node.top = Val::Px(top);
                kids.iter().collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let stale = shown.get(&win).is_none_or(|(last, _)| *last != label);
            if label.is_empty() {
                commands.entity(e).despawn();
                shown.remove(&win);
            } else if stale {
                // Rebuild the pill's text runs: despawn the old
                // Text children, spawn the new runs (0.20 colors
                // per Text node, so an amber LoS warning is its own
                // sibling run).
                // The pill's only children are its Text runs (the
                // pill node itself carries the background), so all
                // children go.
                for child in kids {
                    commands.entity(child).despawn();
                }
                for (txt, color) in pill_runs(&label, &sections, p) {
                    commands.spawn((
                        Text::new(txt),
                        pill_text_font(&fonts),
                        TextColor(color),
                        ReadoutText,
                        ChildOf(e),
                    ));
                }
                shown.insert(win, (label, e));
            }
            continue;
        }
        if label.is_empty() {
            continue;
        }
        let (left, top) = pill_anchor(cursor.x, cursor.y, size.x, size.y);
        let e = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(left),
                    top: Val::Px(top),
                    padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(col(p.surface_alt)),
                BorderColor::all(col(p.border_strong)),
                UiTargetCamera(cam),
                ReadoutPill { window: win },
                bevy::picking::Pickable::IGNORE,
            ))
            .id();
        for (txt, color) in pill_runs(&label, &sections, p) {
            commands.spawn((
                Text::new(txt),
                pill_text_font(&fonts),
                TextColor(color),
                ReadoutText,
                ChildOf(e),
            ));
        }
        shown.insert(win, (label, e));
    }
}

/// The pill's text style: explicit mono (JetBrains). `..default()`
/// fell through to Bevy's built-in FiraSans, which lacks the middot
/// separator — the tofu boxes the reviewer saw in the floating
/// telemetry (the inspector's mono runs rendered `·` fine).
#[must_use]
fn pill_text_font(fonts: &crate::theme::UiFonts) -> TextFont {
    TextFont {
        font: fonts.regular.clone().into(),
        font_size: FontSize::Px(12.0),
        ..default()
    }
}

/// Anchor the pill ABOVE the cursor (the old bottom-right offset sat
/// over the token being moved mid-path). 28px of clearance, then
/// clamped inside the viewport so it never runs off an edge.
#[must_use]
fn pill_anchor(cx: f32, cy: f32, win_x: f32, win_y: f32) -> (f32, f32) {
    const CLEARANCE: f32 = 28.0;
    const EST_WIDTH: f32 = 240.0; // a generous upper bound for clamping
    const EST_HEIGHT: f32 = 24.0;
    let left = (cx - 14.0).clamp(8.0, (win_x - EST_WIDTH - 8.0).max(8.0));
    let above = cy - CLEARANCE - EST_HEIGHT;
    // Flip below the cursor when there is no room above (cursor near
    // the top rail).
    let top = if above > crate::chrome::TOP_BAR_PX + crate::chrome::RAIL_PX {
        above
    } else {
        (cy + CLEARANCE).min(win_y - crate::chrome::TRAY_PX - EST_HEIGHT)
    };
    (left, top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dash_fragment_becomes_its_own_amber_run() {
        // The pill's dimension tag: past the speed bound the DASH
        // word rides as a separate `warning`-amber run, so the tag
        // matches the dashed amber path segment (grammar: dashed =
        // over-limit). pill_runs splits the label on the section
        // fragments.
        let p = blackletter_theme::charcoal_gold().0;
        let label = "3, 4 \u{b7} 35 ft \u{b7} DASH";
        let sections = vec![(" \u{b7} DASH".to_string(), true)];
        let runs = pill_runs(label, &sections, &p);
        assert_eq!(runs.len(), 2, "base text + the amber DASH run");
        assert_eq!(runs[0].0, "3, 4 \u{b7} 35 ft");
        assert_eq!(runs[1].0, " \u{b7} DASH");
        // The amber run draws in `warning`, the base in `text`.
        let amber = col(p.warning);
        let base = col(p.text);
        assert_eq!(runs[1].1, amber, "DASH rides warning amber");
        assert_eq!(runs[0].1, base);
    }
}
