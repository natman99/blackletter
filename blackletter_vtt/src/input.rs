//! Modal input (plan §"InputMode/InputFocus"): the cockpit has a
//! modal keymap — `Table` mode drives the board (select, move, pan,
//! zoom); `Inspect` mode (Tab) freezes board hotkeys so a later
//! inspector panel can take typing without stealing keys. Text-focus
//! windows (chat) land with Phase 3's chat bar via `InputFocus`.
//!
//! Click-to-move: click a token to select it (DM authority — the
//! local cockpit IS the DM session), hover the ground to see the
//! live A* preview (path quads + per-5ft pips), click the ground to
//! commit the move as a `MoveToken` command through the actor. The
//! preview is computed client-side against the mirror's grid; the
//! actor re-validates on commit (single-writer: the mirror never
//! mutates table state).

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use blackletter_protocol::commands::{ClientCommand, CommandPayload};
use blackletter_protocol::ids::TokenId;
use blackletter_table::grid::{DiagonalMode, Pos};
use blackletter_table::path::{GridMap, find_path};

use crate::mirror::{CELL_PX, cell_to_world};
use crate::session::{LocalSession, LocalTable};

/// Owns the modal input state: mode, focus, and the move-preview
/// scratch buffers.
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InputMode>()
            .init_resource::<InputOwner>()
            .init_resource::<Focus>()
            .init_resource::<MovePreview>()
            .init_resource::<PreviewChanged>();
    }
}

#[derive(Resource, Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum InputMode {
    #[default]
    Table,
    Inspect,
    /// Tactical sketch (plan §3.3 tier 1): CSG floor carving.
    Draft,
}

/// Who owns the keyboard this frame — the input-side twin of the
/// plan's visibility model (the DM cockpit acts; the player window
/// is `PublicScreen` output). Bevy's `ButtonInput` is ONE global
/// resource fed by whichever window has focus, so without this
/// gate, keys typed into the player window drive the DM's Table
/// systems (mode switches, fog reveals, undo, zone placement).
/// The actor's `dm_session` guard (`RejectKind::NotPermitted`)
/// covers the networked path, but the local cockpit's `dm_session`
/// is None (single-operator mode), so the leak is live locally.
/// `camera_input` is the one deliberate exception: it routes keys
/// to the view of the focused window on purpose (both windows move
/// together; `c` in the player window rejoins the shared view).
#[derive(Resource, Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum InputOwner {
    #[default]
    Dm,
    PlayerWindow,
}

/// Track keyboard ownership FIRST in the frame (before every key
/// reader): the player window focused = the broadcast output owns
/// the keys; anything else (DM window focused, no windows in
/// headless tests) = the DM cockpit.
pub fn track_input_owner(
    player_windows: Query<&Window, With<crate::player_window::PlayerWindow>>,
    mut owner: ResMut<InputOwner>,
) {
    *owner = if player_windows.single().is_ok_and(|w| w.focused) {
        InputOwner::PlayerWindow
    } else {
        InputOwner::Dm
    };
}

/// The `run_if` for every DM-side input system (hotkeys, table
/// clicks, brush wheel): fires only while the DM cockpit owns the
/// keyboard.
#[must_use]
pub fn dm_owns_keyboard(owner: Res<InputOwner>) -> bool {
    *owner == InputOwner::Dm
}

/// The unified focus marker (user 2026-12-30): ONE resource names
/// the token everything cockpit-side draws from — the focus
/// ring, the path preview, the distance finder/cone, the pill's
/// range line, the init-rail row, the inspector, roll targets.
/// Before this, the distance finder kept its own `finder.token`
/// beside the focus: clicking a second token while the finder
/// was open left the ring on one token and the zone on the other.
///
/// Deliberately NOT server-authoritative: in server mode each
/// client owns its own focus (what *I* am pointing at is not table
/// truth). This resource is per-process cockpit state, exactly like
/// the camera and hover state; a future player client keeps its own
/// copy and never syncs it.
#[derive(Resource, Default)]
pub struct Focus {
    pub token: Option<TokenId>,
    /// Where the focused token stood when focus was gained: the
    /// turn-start anchor. The overlay draws a ghost pip there and
    /// the pill shows the absolute distance from it, so a DM
    /// mid-turn can see (and undo) exactly how far the token has
    /// traveled this turn. `turn_anchor` maintains it; focus sites
    /// only set `token`.
    pub turn_start: Option<(TokenId, Pos)>,
}

/// The live move preview: path cells + total cost, recomputed on
/// hover; rendered as quads by `draw_preview`.
#[derive(Resource, Default)]
pub struct MovePreview {
    pub path: Vec<Pos>,
    pub cost_ft: u32,
    /// Path cells (beyond the origin) that cost double IN THE GRID
    /// THE PATHFINDING ACTUALLY USED. Not derivable from `TableMap`
    /// at draw time: token-occupied cells are difficult only in the
    /// per-preview grid (`table_grid` marks them there), so reading
    /// `map.cells` in `draw_preview` left moves over other tokens
    /// un-ambered even though A* charged them double.
    pub difficult: Vec<Pos>,
    /// Hover target (ground cell), if the pointer is over the board.
    pub hover: Option<Pos>,
}

pub const SPEED_FT: u32 = 30;

/// Tab toggles the modal mode (Table <-> Inspect); `b` enters Draft
/// (plan §3.3 tier 1: `InputMode::Draft` alongside the v1 modes);
/// `Esc` (outside Draft, which owns Esc for its own exit) closes
/// overlays top-down: an open zone brush, then the distance finder,
/// then the token focus.
pub fn mode_keys(
    mut mode: ResMut<InputMode>,
    mut focus: ResMut<Focus>,
    mut preview: ResMut<MovePreview>,
    mut flag: ResMut<PreviewChanged>,
    mut zones: ResMut<crate::zones::ZoneState>,
    keys: Res<ButtonInput<KeyCode>>,
    // The ? cheat sheet owns Escape with top priority.
    cheat: Res<crate::chrome::CheatSheet>,
) {
    if keys.just_pressed(KeyCode::Tab) && *mode != InputMode::Draft {
        // In Draft, Tab belongs to the portal brush (cycles the
        // door kind); Esc is the way out.
        *mode = if *mode == InputMode::Table {
            InputMode::Inspect
        } else {
            InputMode::Table
        };
    }
    if keys.just_pressed(KeyCode::KeyB) && *mode != InputMode::Draft {
        *mode = InputMode::Draft;
    }
    if keys.just_pressed(KeyCode::Escape) && *mode != InputMode::Draft && !cheat.0 {
        // Escape closes overlays top-down (user 2026-12-30): an
        // open zone brush first, then the distance finder, then the
        // focus. One press, one step out.
        if zones.brush != crate::zones::ZoneBrush::Off {
            zones.brush = crate::zones::ZoneBrush::Off;
        } else if zones.finder.open {
            zones.finder.open = false;
        } else if focus.token.is_some() {
            clear_focus(&mut focus, &mut preview, &mut flag);
        }
    }
}

/// Drop the focus and its path preview (the quads go with the
/// next `draw_preview` run — the flag forces it even if hover did
/// not move).
fn clear_focus(focus: &mut Focus, preview: &mut MovePreview, flag: &mut PreviewChanged) {
    focus.token = None;
    focus.turn_start = None;
    preview.path.clear();
    preview.cost_ft = 0;
    preview.difficult.clear();
    flag.0 = true;
}

/// Mode transitions clear the Table-mode focus and path preview
/// outright: a stale focus ring and path quads floating over
/// Draft (or Inspect) are confusing, and the focus has no
/// meaning outside Table.
pub fn mode_switch_cleanup(
    mode: Res<InputMode>,
    mut last: Local<InputMode>,
    mut focus: ResMut<Focus>,
    mut preview: ResMut<MovePreview>,
    mut flag: ResMut<PreviewChanged>,
) {
    if *mode == *last {
        return;
    }
    *last = *mode;
    if focus.token.is_some() || !preview.path.is_empty() {
        clear_focus(&mut focus, &mut preview, &mut flag);
    }
}

/// Build the pathfinder grid from the mirror: an open field around
/// the tokens; other tokens' cells are difficult terrain (SRD: "The
/// space of another creature... counts as difficult terrain"). The
/// actor holds the authoritative copy and re-validates on commit —
/// the preview is advisory.
#[must_use]
pub fn table_grid(
    map: &crate::mapload::TableMap,
    tokens: &[(TokenId, Pos)],
    from: Pos,
    diagonals: DiagonalMode,
) -> GridMap {
    let mut m = GridMap {
        cells: map.cells.clone(),
        mode: diagonals,
    };
    for (_id, p) in tokens {
        if *p != from {
            if let Some(c) = m.cells.get_mut(p) {
                c.difficult = true;
            }
        }
    }
    m
}

/// Pointer -> grid cell, via the primary window's cursor position
/// and the DM's private camera (window px -> world px -> cell).
/// Hover/preview is DM-side only, so it reads `DmCamera`, not the
/// broadcast view.
#[must_use]
fn pointer_cell(
    windows: &Single<&Window, With<PrimaryWindow>>,
    cam: &crate::cam::DmCamera,
) -> Option<Pos> {
    let cursor = windows.cursor_position()?;
    // cursor_position() is LOGICAL px — the size must be logical too
    // (resolution.width() is physical: wrong at scale factors != 1).
    let size = windows.size();
    Some(window_px_to_cell(
        cursor.x, cursor.y, size.x, size.y, cam.center, cam.zoom,
    ))
}

/// The pure math: window px (origin top-left, LOGICAL) -> grid cell
/// under a view (center + zoom). Split out so it is unit-testable
/// headlessly, and shared by the DM hover and the player readout.
#[must_use]
pub fn window_px_to_cell(cx: f32, cy: f32, w: f32, h: f32, center: Vec2, zoom: f32) -> Pos {
    // Window px -> world px around the camera center (zoom scales the
    // visible world extent: window px * zoom = world px).
    let wx = center.x + (cx - w / 2.0) * zoom;
    let wy = center.y - (cy - h / 2.0) * zoom;
    Pos((wx / CELL_PX).floor() as i32, (wy / CELL_PX).floor() as i32)
}

/// Hover: recompute the A* preview when the hovered cell changes.
pub fn hover_preview(
    mode: Res<InputMode>,
    focus: Res<Focus>,
    windows: Single<&Window, With<PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    map: Res<crate::mapload::TableMap>,
    cfg: Res<crate::config::TableConfig>,
    mut preview: ResMut<MovePreview>,
    mut flag: ResMut<PreviewChanged>,
    mut last_cell: Local<Option<Pos>>,
    mut last_sel: Local<Option<blackletter_protocol::ids::TokenId>>,
) {
    if *mode != InputMode::Table {
        return;
    }
    // None when the cursor is outside the cockpit window: hover must
    // CLEAR, not freeze at the last cell (a stale hover made `f`
    // reveal wherever the cursor last was, not where it is).
    let cell = pointer_cell(&windows, &cam);
    // Recompute on hover change OR focus change: selecting a
    // token while the cursor sits still must show its path too
    // (the last_cell gate alone left a fresh focus previewless
    // until the mouse moved).
    if *last_cell == cell && *last_sel == focus.token {
        return; // nothing moved: preview unchanged
    }
    *last_cell = cell;
    *last_sel = focus.token;
    flag.0 = true;
    preview.hover = cell;
    let (Some(cell), Some(sel)) = (cell, focus.token) else {
        preview.path.clear();
        preview.cost_ft = 0;
        preview.difficult.clear();
        return;
    };
    // Selected token's current cell from the mirror (translations
    // are cell CENTERS: floor back to the cell).
    let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) else {
        return;
    };
    let from = crate::mirror::world_to_cell(t.translation);
    let others: Vec<(TokenId, Pos)> = tokens
        .iter()
        .filter(|(v, _)| v.id != sel)
        .map(|(v, t)| (v.id, crate::mirror::world_to_cell(t.translation)))
        .collect();
    let grid = table_grid(&map, &others, from, cfg.diagonals);
    match find_path(&grid, cfg.diagonals, from, cell, u32::MAX) {
        Ok((path, cost)) => {
            preview.difficult = path[1..]
                .iter()
                .filter(|p| grid.cells.get(p).is_some_and(|c| c.difficult))
                .copied()
                .collect();
            preview.path = path;
            preview.cost_ft = cost;
        }
        Err(_) => {
            preview.path.clear();
            preview.cost_ft = 0;
            preview.difficult.clear();
        }
    }
}

/// Record the turn-start anchor when the focus changes: the
/// token's cell at the moment it becomes selected. Runs before
/// hover_preview/draw_preview so the overlay and pill see the
/// anchor the same frame the focus lands.
pub fn turn_anchor(
    mut focus: ResMut<Focus>,
    mut last: Local<Option<TokenId>>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
) {
    if *last == focus.token {
        return;
    }
    *last = focus.token;
    // ResMut + a Local change key (a Res AND a ResMut of the same
    // resource in one system panics the scheduler).
    let anchor = focus.token.and_then(|sel| {
        tokens
            .iter()
            .find(|(v, _)| v.id == sel)
            .map(|(_, t)| (sel, crate::mirror::world_to_cell(t.translation)))
    });
    focus.turn_start = anchor;
}

/// Click: on a token -> select it; on the ground with a focus ->
/// commit the previewed move as a MoveToken command through the
/// actor (which re-validates and broadcasts TokenMoved).
///
/// Deliberately NOT bevy-picking based: the picking backends have
/// too many blockers in a two-camera, layered, UI-chromed app (the
/// UI root node captures hits before sprites; the sprite backend
/// filters by render layers and alpha thresholds). We already have
/// exact pointer -> cell math from hover, so a click is resolved
/// geometrically: whichever token occupies the clicked cell wins,
/// else the cell is ground.
pub fn click_actions(
    mode: Res<InputMode>,
    mut focus: ResMut<Focus>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    mut preview: ResMut<MovePreview>,
    mut flag: ResMut<PreviewChanged>,
    session: Res<LocalSession>,
    table: Res<LocalTable>,
    inspector: Res<crate::chrome::InspectorOpen>,
    mut zones: ResMut<crate::zones::ZoneState>,
    log_open: Res<crate::log::LogOpen>,
    mut zone_click: crate::zone_badges::ZoneClickState,
) {
    if *mode != InputMode::Table {
        return;
    }
    // Press only, geometrically. Deliberately NOT also reading the
    // picking `PointerClick` message: that fires on RELEASE, so a
    // single click ran this twice — press selected the token,
    // release toggled it straight back off (and the release-time
    // cursor position made "drag to the destination" the only path
    // that ever committed a move). One click, one action, on press.
    if !buttons.just_pressed(MouseButton::Left) && !buttons.just_pressed(MouseButton::Right) {
        return;
    }
    let right = buttons.just_pressed(MouseButton::Right);
    // Which window took the click? The DM window (this system is
    // DM-side; players act through their own path later).
    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let size = window.size();
    // Chrome bands (top rail, left rail, bottom tray) sit over the
    // table; the chrome root is Pickable::IGNORE so the geometric
    // fallback would fire through them (a tray button click would
    // also click the table underneath). Treat those pixels as UI.
    if cursor.y < crate::chrome::TOP_BAR_PX + crate::chrome::RAIL_PX
        || cursor.y > size.y - crate::chrome::TRAY_PX
        || cursor.x < crate::chrome::INIT_RAIL_PX + crate::chrome::LEFT_RAIL_PX
        || (inspector.0 && cursor.x > size.x - crate::chrome::INSPECTOR_PX)
        // The table log floats over the table interior: a click on
        // a log row must not also select/deselect the token under
        // it or commit a move to the cell beneath the panel.
        || (log_open.0 && crate::log::cursor_in_panel(cursor, size))
    {
        return;
    }
    let cell = window_px_to_cell(cursor.x, cursor.y, size.x, size.y, cam.center, cam.zoom);
    // Zone badges are map-space chrome: a click on a badge belongs
    // to the badge, before any token/ground semantics (the same
    // band-guard philosophy one level up). Geometric hit test, on
    // press — the picking backend fires on release, the double-fire
    // trap the token clicks already documented.
    let world_px = crate::zone_badges::window_px_to_world(
        cursor.x, cursor.y, size.x, size.y, cam.center, cam.zoom,
    );
    if let Some((zone, remove, badge_center)) =
        crate::zone_badges::badge_hit(&zone_click.badges, world_px)
    {
        if right {
            // Right-click on a badge clears the zone selection
            // (the escape ladder's map-space rung).
            if zone_click.zone_focus.0 == Some(zone) {
                zone_click.zone_focus.0 = None;
                zone_click.badges_dirty.0 = true;
            }
            return;
        }
        if remove {
            // The `x` chip: end the zone (the actor's EndZone; the
            // mirror despawns quad + badge on the ZoneEnded body).
            session.send(crate::session::SessionIn::Command(
                session.dm_session,
                ClientCommand {
                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: CommandPayload::EndZone { zone },
                },
            ));
            return;
        }
        // The label chip: select (clicking the selected badge again
        // deselects — the token idiom) AND arm a tether drag. The
        // press is ambiguous by design: release without movement is
        // the click, movement past the threshold commits the drag
        // (tether.rs), so one gesture carries both intents with no
        // modifier key.
        zone_click.zone_focus.0 = if zone_click.zone_focus.0 == Some(zone) {
            None
        } else {
            Some(zone)
        };
        zone_click.badges_dirty.0 = true;
        crate::tether::arm_drag(&mut zone_click.tether, zone, badge_center, cursor);
        return;
    }
    // A click anywhere else on the table clears the zone selection
    // (single-selection semantics: focus follows the click).
    if zone_click.zone_focus.0.take().is_some() {
        zone_click.badges_dirty.0 = true;
    }
    // Right button: on a token, select it. On empty ground, clear
    // the focus and its path preview (escape hatch; Draft
    // mode's right-click commit lives in the draft system, and
    // this system is Table-mode only). The reaction menu no longer
    // opens here (the user: reactions target a ROLL, not a
    // selected token) — it opens from a roll row in the table log,
    // or with `x` against the newest roll.
    if right {
        // Right-click closes overlays top-down, same ladder as
        // Escape (user 2026-12-30): an open zone brush first, then
        // the distance finder; only with neither open does it fall
        // through to select/clear-token semantics.
        if zones.brush != crate::zones::ZoneBrush::Off {
            zones.brush = crate::zones::ZoneBrush::Off;
            return;
        }
        if zones.finder.open {
            zones.finder.open = false;
            return;
        }
        if let Some((view, _)) = tokens
            .iter()
            .find(|(_, t)| crate::mirror::world_to_cell(t.translation) == cell)
        {
            focus.token = Some(view.id);
        } else if focus.token.is_some() || !preview.path.is_empty() {
            clear_focus(&mut focus, &mut preview, &mut flag);
        }
        return;
    }
    // Zone brush active: the click places (modal-brush semantics —
    // same as Draft's brushes). Placement under a token is legal
    // (Spike Growth centered on a creature is a real 2014 play).
    if crate::zones::try_place_zone(&zones, &focus, cell, &session, &table) {
        return;
    }
    // Token occupying the clicked cell? (geometric hit test)
    if let Some((view, _)) = tokens
        .iter()
        .find(|(_, t)| crate::mirror::world_to_cell(t.translation) == cell)
    {
        // Re-clicking the selected token deselects it (the only
        // other way out was selecting a different token).
        focus.token = if focus.token == Some(view.id) {
            None
        } else {
            Some(view.id)
        };
        return;
    }
    // Ground click with a focus and a valid path.
    let (Some(sel), Some(hover)) = (focus.token, preview.hover) else {
        return;
    };
    // The path always ends at the hover cell (A* includes both
    // endpoints), so the old "hover == last" guard skipped EVERY
    // commit. Guard instead on: clicked cell is the hovered one,
    // a path exists, and it actually goes somewhere.
    if hover != cell || preview.path.len() < 2 {
        return;
    }
    let dest = preview.path[preview.path.len() - 1];
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: blackletter_protocol::ids::OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::MoveToken {
                token: sel,
                to: (dest.0, dest.1),
            },
        },
    ));
    // A committed move ends the focus: the path preview and
    // ring would otherwise linger on a token that has "finished
    // its turn". (Deselect client-side NOW — the mirror's TokenMoved
    // arrives after, and nothing else clears it.) Clear the preview
    // HERE too: hover_preview only recomputes when the hovered cell
    // *changes*, so after a commit the old path quads sat on the
    // board until the cursor moved to a new cell.
    focus.token = None;
    focus.turn_start = None;
    preview.path.clear();
    preview.cost_ft = 0;
    flag.0 = true;
    let _ = table;
}

/// Render the preview as an architectural movement vector (Typeset
/// Ledger): a slim 2px cased core line, hollow diamond nodes at turn
/// vertices, railroad-tie ticks on difficult-terrain segments, a
/// perpendicular speed tick where the path crosses the token's
/// speed (past it the line switches to dashed `warning` = Dash
/// range, and dashed `danger` past the Dash bound), and a hollow
/// destination ring instead of a solid dot. DM layer only — the
/// players' window never shows the DM's hover state. Rebuilt
/// wholesale on change (`despawn_all` is the 0.20 command idiom).
pub fn draw_preview(
    preview: Res<MovePreview>,
    theme: Res<crate::theme::ActiveTheme>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut flag: ResMut<PreviewChanged>,
) {
    if !flag.0 {
        return;
    }
    // Consume the flag: without this, draw_preview rebuilt every
    // path quad EVERY frame — each respawn churns sprite material
    // buckets and re-triggers shader specialization (the choke).
    flag.0 = false;
    commands.despawn_all::<With<PreviewQuad>>();
    if preview.path.is_empty() {
        return;
    }
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let casing = crate::chrome::col(p.bg);
    // Semantic line colors (grammar: solid = within normal limits,
    // dashed = projected/over-limit; difficult terrain is amber +
    // ticks so the doubled cost survives colorblind and light
    // themes).
    let ok_line = crate::chrome::col(m.preview_ok).with_alpha(0.95);
    let diff_line = crate::chrome::col(p.warning).with_alpha(0.95);
    let dash_line = crate::chrome::col(p.warning).with_alpha(0.9);
    let over_line = crate::chrome::col(p.danger).with_alpha(0.9);
    // Cumulative cost per path cell (feet): each cell is 5 ft,
    // difficult cells double. The threshold ticks and the
    // solid/dashed switch read this, not the total.
    let mut cost_at: Vec<u32> = Vec::with_capacity(preview.path.len());
    let mut cost = 0u32;
    for (i, &cell) in preview.path.iter().enumerate() {
        if i > 0 {
            cost += if preview.difficult.contains(&cell) {
                10
            } else {
                5
            };
        }
        cost_at.push(cost);
    }
    const DASH_FT: u32 = SPEED_FT * 2;
    // One cased segment per path step.
    for (i, pair) in preview.path.windows(2).enumerate() {
        let a = cell_to_world(pair[0]);
        let b = cell_to_world(pair[1]);
        let d = b - a;
        let len = d.length();
        if len <= 0.0 {
            continue;
        }
        let angle = d.y.atan2(d.x);
        let mid = (a + b) * 0.5;
        let end_cost = cost_at[i + 1];
        let difficult = preview.difficult.contains(&pair[1]);
        let (seg_col, dashed) = if end_cost > DASH_FT {
            (over_line, true)
        } else if end_cost > SPEED_FT {
            (dash_line, true)
        } else if difficult {
            (diff_line, false)
        } else {
            (ok_line, false)
        };
        // 2px core + 1px bg casing (grammar::PRIMARY + CASING):
        // the casing is a 4px-wide bg quad behind the 2px core, so
        // the line cuts cleanly over hatched fog and .uvtt art.
        let core = crate::grammar::PRIMARY_PX;
        if dashed {
            // Dashes ride as short quads along the segment (6px on,
            // 4px off): the line-style language is "dashed =
            // over-limit", readable without any shader.
            let n = (len / 10.0).max(1.0).ceil() as usize;
            let step = len / n as f32;
            for k in 0..n {
                let t = (k as f32 + 0.5) * step;
                let at = a + d.normalize_or_zero() * t;
                commands.spawn((
                    Mesh2d(meshes.add(Rectangle::new(step * 0.6 + 2.0, core + 2.0))),
                    MeshMaterial2d(materials.add(ColorMaterial::from(casing))),
                    Transform::from_xyz(at.x, at.y, crate::grammar::z::MOVEMENT_PATH)
                        .with_rotation(Quat::from_rotation_z(angle)),
                    PreviewQuad,
                    crate::app::DM_LAYER,
                ));
                commands.spawn((
                    Mesh2d(meshes.add(Rectangle::new(step * 0.6, core))),
                    MeshMaterial2d(materials.add(ColorMaterial::from(seg_col))),
                    Transform::from_xyz(at.x, at.y, crate::grammar::z::MOVEMENT_PATH + 0.1)
                        .with_rotation(Quat::from_rotation_z(angle)),
                    PreviewQuad,
                    crate::app::DM_LAYER,
                ));
            }
        } else {
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(len + 2.0, core + 2.0))),
                MeshMaterial2d(materials.add(ColorMaterial::from(casing))),
                Transform::from_xyz(mid.x, mid.y, crate::grammar::z::MOVEMENT_PATH)
                    .with_rotation(Quat::from_rotation_z(angle)),
                PreviewQuad,
                crate::app::DM_LAYER,
            ));
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(len + 2.0, core))),
                MeshMaterial2d(materials.add(ColorMaterial::from(seg_col))),
                Transform::from_xyz(mid.x, mid.y, crate::grammar::z::MOVEMENT_PATH + 0.1)
                    .with_rotation(Quat::from_rotation_z(angle)),
                PreviewQuad,
                crate::app::DM_LAYER,
            ));
        }
        // Difficult terrain: perpendicular railroad-tie ticks at
        // the segment midpoint (the doubled cost reads in shape,
        // not just color).
        if difficult && end_cost <= DASH_FT {
            let tie = crate::chrome::col(p.warning).with_alpha(0.9);
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(crate::grammar::HAIRLINE_PX, core + 8.0))),
                MeshMaterial2d(materials.add(ColorMaterial::from(tie))),
                Transform::from_xyz(mid.x, mid.y, crate::grammar::z::MOVEMENT_PATH + 0.2)
                    .with_rotation(Quat::from_rotation_z(angle + std::f32::consts::FRAC_PI_2)),
                PreviewQuad,
                crate::app::DM_LAYER,
            ));
        }
        // Speed / Dash threshold ticks: a perpendicular hairline at
        // the cell where the cumulative cost crosses the bound.
        for (bound, tick_col) in [
            (SPEED_FT, crate::chrome::col(p.accent)),
            (DASH_FT, crate::chrome::col(p.warning)),
        ] {
            if cost_at[i] < bound && end_cost >= bound {
                commands.spawn((
                    Mesh2d(meshes.add(Rectangle::new(crate::grammar::HAIRLINE_PX, core + 10.0))),
                    MeshMaterial2d(materials.add(ColorMaterial::from(tick_col))),
                    Transform::from_xyz(b.x, b.y, crate::grammar::z::MOVEMENT_PATH + 0.2)
                        .with_rotation(Quat::from_rotation_z(angle + std::f32::consts::FRAC_PI_2)),
                    PreviewQuad,
                    crate::app::DM_LAYER,
                ));
            }
        }
    }
    // Hollow diamond nodes at turn vertices (clean corner joins, no
    // miter spikes): a 4px rotated square with a bg casing square.
    for i in 1..preview.path.len().saturating_sub(1) {
        let prev = cell_to_world(preview.path[i - 1]);
        let here = cell_to_world(preview.path[i]);
        let next = cell_to_world(preview.path[i + 1]);
        let d1 = (here - prev).normalize_or_zero();
        let d2 = (next - here).normalize_or_zero();
        if (d2 - d1).length() < 0.01 {
            continue; // straight run: no node
        }
        let at = here.xy();
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(7.0, 7.0))),
            MeshMaterial2d(materials.add(ColorMaterial::from(casing))),
            Transform::from_xyz(at.x, at.y, crate::grammar::z::MOVEMENT_PATH + 0.2)
                .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4)),
            PreviewQuad,
            crate::app::DM_LAYER,
        ));
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(5.0, 5.0))),
            MeshMaterial2d(materials.add(ColorMaterial::from(ok_line))),
            Transform::from_xyz(at.x, at.y, crate::grammar::z::MOVEMENT_PATH + 0.3)
                .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4)),
            PreviewQuad,
            crate::app::DM_LAYER,
        ));
    }
    // Destination: a thin hollow ring at the token footprint (1x1:
    // the token disc radius), not a solid dot — the ring reads as
    // "you land here" and stays legible over any art.
    if let Some(&dest) = preview.path.last() {
        let at = cell_to_world(dest);
        // The ring matches the token footprint (the body disc is
        // CELL_PX*0.8 diameter: radius 20), so a landing preview
        // reads as "this creature occupies this square".
        let body_r = CELL_PX * 0.4;
        commands.spawn((
            Mesh2d(meshes.add(bevy::mesh::primitives::AnnulusMeshBuilder::new(
                body_r - 4.0,
                body_r + 1.0,
                48,
            ))),
            MeshMaterial2d(materials.add(ColorMaterial::from(casing))),
            Transform::from_xyz(at.x, at.y, crate::grammar::z::MOVEMENT_PATH + 0.2),
            PreviewQuad,
            crate::app::DM_LAYER,
        ));
        commands.spawn((
            Mesh2d(meshes.add(bevy::mesh::primitives::AnnulusMeshBuilder::new(
                body_r - 3.0,
                body_r - 1.0,
                48,
            ))),
            MeshMaterial2d(materials.add(ColorMaterial::from(
                crate::chrome::col(m.ping).with_alpha(0.95),
            ))),
            Transform::from_xyz(at.x, at.y, crate::grammar::z::MOVEMENT_PATH + 0.3),
            PreviewQuad,
            crate::app::DM_LAYER,
        ));
    }
}

/// Marker for preview quads.
#[derive(Component)]
pub struct PreviewQuad;

/// Change flag so `draw_preview` only rebuilds when the preview
/// actually changed (event-driven windows: no per-frame churn).
#[derive(Resource, Default)]
pub struct PreviewChanged(pub bool);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_px_maps_to_cells_at_zoom_1() {
        // 1920x1080 window, camera at origin: center px -> cell (0,0).
        assert_eq!(
            window_px_to_cell(960., 540., 1920., 1080., Vec2::ZERO, 1.0),
            Pos(0, 0)
        );
        // One cell right of center.
        assert_eq!(
            window_px_to_cell(960. + CELL_PX, 540., 1920., 1080., Vec2::ZERO, 1.0),
            Pos(1, 0)
        );
        // Window y is top-down: below center is grid -y (south).
        assert_eq!(
            window_px_to_cell(960., 540. + CELL_PX, 1920., 1080., Vec2::ZERO, 1.0),
            Pos(0, -1)
        );
    }

    #[test]
    fn zoom_and_pan_shift_the_mapping() {
        // Zoom 2: one window px is half a world px.
        assert_eq!(
            window_px_to_cell(960. + CELL_PX / 2.0, 540., 1920., 1080., Vec2::ZERO, 2.0),
            Pos(1, 0)
        );
        // Pan the camera 2 cells right: screen center now shows cell 2.
        assert_eq!(
            window_px_to_cell(960., 540., 1920., 1080., Vec2::new(2.0 * CELL_PX, 0.0), 1.0),
            Pos(2, 0)
        );
    }

    #[test]
    fn five_five_five_prefers_the_single_diagonal() {
        // The reported bug: under 5-10-5 a diagonal (10) ties two
        // orthogonal steps (5+5), so A* often routes the long way.
        // Under the default 5-5-5 the single diagonal is strictly
        // cheaper (5 < 10) and must win.
        let grid = table_grid(
            &crate::mapload::TableMap::sketch(),
            &[],
            Pos(0, 0),
            DiagonalMode::FiveFiveFive,
        );
        let (path, cost) = find_path(
            &grid,
            DiagonalMode::FiveFiveFive,
            Pos(0, 0),
            Pos(1, 1),
            u32::MAX,
        )
        .unwrap();
        assert_eq!(cost, 5);
        assert_eq!(
            path,
            vec![Pos(0, 0), Pos(1, 1)],
            "one diagonal, not two orthogonals"
        );
    }

    #[test]
    fn preview_path_respects_speed_and_other_tokens() {
        // Straight line of 3 cells = 15 ft (within the 30-ft speed).
        let grid = table_grid(
            &crate::mapload::TableMap::sketch(),
            &[],
            Pos(0, 0),
            DiagonalMode::FiveTenFive,
        );
        let (path, cost) = find_path(
            &grid,
            DiagonalMode::FiveTenFive,
            Pos(0, 0),
            Pos(3, 0),
            u32::MAX,
        )
        .unwrap();
        assert_eq!(cost, 15);
        assert_eq!(path.len(), 4);
        // Another token's cell is difficult (SRD: another creature's
        // space counts as difficult terrain): straight through it
        // costs 5+10+5 = 20; A* may route around at 15 — either is
        // legal, both are within speed.
        let grid = table_grid(
            &crate::mapload::TableMap::sketch(),
            &[(TokenId::new_v4(), Pos(1, 0))],
            Pos(0, 0),
            DiagonalMode::FiveTenFive,
        );
        let (_, cost) = find_path(
            &grid,
            DiagonalMode::FiveTenFive,
            Pos(0, 0),
            Pos(2, 0),
            u32::MAX,
        )
        .unwrap();
        assert!(cost <= 15, "A* routes around the difficult cell: {cost}");
    }

    #[test]
    fn token_occupied_cells_land_in_the_amber_list() {
        // Regression: moves over another token render amber. The
        // difficult flag lives only in the per-preview grid, so the
        // amber list must be harvested from THAT grid, not TableMap
        // (draw_preview used to read map.cells and stayed blank).
        let other = TokenId::new_v4();
        let grid = table_grid(
            &crate::mapload::TableMap::sketch(),
            &[(other, Pos(1, 0))],
            Pos(0, 0),
            DiagonalMode::FiveTenFive,
        );
        let (path, _) = find_path(
            &grid,
            DiagonalMode::FiveTenFive,
            Pos(0, 0),
            Pos(2, 0),
            u32::MAX,
        )
        .unwrap();
        let difficult: Vec<Pos> = path[1..]
            .iter()
            .filter(|p| grid.cells.get(p).is_some_and(|c| c.difficult))
            .copied()
            .collect();
        if path.contains(&Pos(1, 0)) {
            assert!(
                difficult.contains(&Pos(1, 0)),
                "the token's cell reads amber"
            );
        }
        // TableMap itself never carries the flag — proof the old
        // draw-time lookup could not have found it.
        assert!(
            !crate::mapload::TableMap::sketch()
                .cells
                .get(&Pos(1, 0))
                .is_some_and(|c| c.difficult)
        );
    }
}

/// `u` = universal undo (sends the Undo command; the actor pops its
/// stack). DM-side: gated on the input owner, and the actor's
/// `dm_session` guard is the second line of defense on the wire.
pub fn undo_key(mode: Res<InputMode>, keys: Res<ButtonInput<KeyCode>>, session: Res<LocalSession>) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::KeyU) {
        // Shift+U redoes the last undone group; plain U undoes.
        let redo = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        session.send(crate::session::SessionIn::Command(
            session.dm_session,
            ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: if redo {
                    CommandPayload::Redo {}
                } else {
                    CommandPayload::Undo {}
                },
            },
        ));
    }
}

/// `c` = camera pull, focus-routed like `camera_input` (NOT gated
/// on the input owner: the player window answers `c` too — it
/// rejoins the DM's anchored view; the DM window's `c` pulls the
/// broadcast view onto the DM's focus).
pub fn pull_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<Focus>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    cams: Res<crate::chrome::TableCameras>,
    live: Query<(), With<Camera>>,
    player_windows: Query<&Window, With<crate::player_window::PlayerWindow>>,
    mut dm: ResMut<crate::cam::DmCamera>,
    mut broadcast: ResMut<crate::cam::TableCamera>,
    mut anchor: ResMut<crate::cam::FocusAnchor>,
) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::KeyC) {
        // Pull, by window focus:
        // - DM window: center the DM view on the focus (if
        //   any), record that as the scene's focus anchor, and
        //   broadcast it to the players.
        // - Player window (or solo, DM camera gone): snap the
        //   shared view back to the anchor — rejoin the scene.
        let player_focused = player_windows.single().is_ok_and(|w| w.focused);
        let dm_alive = live.get(cams.dm).is_ok();
        if !player_focused && dm_alive {
            if let Some(sel) = focus.token {
                if let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) {
                    dm.center = Vec2::new(t.translation.x, t.translation.y);
                }
            }
            anchor.center = dm.center;
            anchor.zoom = dm.zoom;
        }
        broadcast.center = anchor.center;
        broadcast.zoom = anchor.zoom;
    }
}

/// `l` cycles the selected token's light through the SRD presets
/// (off -> torch 0/20 -> hooded lantern 30/30 -> light spell
/// 20/20 -> off). The command rides the actor like every mutation:
/// WAL, undo, and the TokenLight broadcast come free.
pub fn light_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<Focus>,
    tokens: Query<&crate::mirror::TokenView>,
    session: Res<LocalSession>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyL) {
        return;
    }
    let Some(token) = focus.token else { return };
    // The cycle order is client-side (a display preference); the
    // actor stores whatever radii arrive, clamped. The current
    // radii come from the mirror (the client's view of the token).
    // SRD 2014 radii, (bright, dim-outer): "dim for an additional
    // N feet" means the dim ring extends past the bright ring, so
    // the outer radius is bright + N.
    //   torch:          bright 20 + dim 20 more  -> (20, 40)
    //   hooded lantern: bright 30 + dim 30 more  -> (30, 60)
    //   light cantrip:  bright 20 + dim 20 more  -> (20, 40)
    const PRESETS: [Option<(u16, u16)>; 4] = [None, Some((20, 40)), Some((30, 60)), Some((20, 40))];
    let cur = tokens.iter().find(|v| v.id == token).and_then(|v| v.light);
    let next = PRESETS
        .iter()
        .position(|p| *p == cur)
        .map_or(0, |i| (i + 1) % PRESETS.len());
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: blackletter_protocol::ids::OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::SetTokenLight {
                token,
                radii_ft: PRESETS[next],
            },
        },
    ));
}
pub fn ping_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    preview: Res<MovePreview>,
    session: Res<LocalSession>,
) {
    // `p` (Table mode): the Draft polygon brush also uses `p`, but
    // that handler is Draft-mode-only, so the two never collide.
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyP) {
        return;
    }
    if let Some(cell) = preview.hover {
        session.send(crate::session::SessionIn::Command(
            session.dm_session,
            ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::Ping {
                    cell: (cell.0, cell.1),
                },
            },
        ));
    }
}
