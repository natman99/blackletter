//! Map loading (plan §Phase 2: ".uvtt + Tactical Sketch + 2-point
//! image align"). The `.uvtt`/`.dd2vtt` parse itself lives in
//! `blackletter_map::io` (headless, tested); this module is
//! the app-side wiring: read the file next to the campaign, spawn
//! the backdrop image, resize the fog to the map, and hand the
//! blocked cells to the pathfinder grid. With no map file the table
//! falls back to the Tactical Sketch grid (the dev field).
//!
//! 2-point image align (drag two grid anchors onto the art) lands
//! with the cockpit UI work; the backdrop spawn here already carries
//! the offset/scale the align tool will adjust.

use std::path::PathBuf;

use bevy::prelude::*;

use blackletter_map::io::{self, ImportedMap};
use blackletter_table::grid::Cell as GridCell;
use blackletter_table::grid::Pos;

use crate::fog::FogState;
use crate::grade;
use crate::mirror::CELL_PX;
use crate::session::LocalTable;

/// Owns the table map resource (the sketch default; `load_map`
/// replaces it with the discovered map at boot, before fog/draft
/// build their textures from it).
pub struct MapLoadPlugin;

impl bevy::app::Plugin for MapLoadPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.insert_resource(TableMap::sketch())
            .add_systems(Startup, load_map.in_set(crate::app::Boot::Map));
    }
}

/// The loaded map (or the sketch fallback).
#[derive(Resource)]
pub struct TableMap {
    pub cells_x: i32,
    pub cells_y: i32,
    /// Grid coordinate of the map's (0,0) cell: the sketch field is
    /// centered on the origin (negative coords), imported maps run
    /// 0..cells.
    pub origin: Pos,
    pub cells: std::collections::HashMap<Pos, GridCell>,
    pub format: Option<&'static str>,
}

impl TableMap {
    /// World position of the map extent's center (cell-center
    /// convention).
    #[must_use]
    pub fn center_world(&self) -> Vec2 {
        Vec2::new(
            (self.origin.0 + self.cells_x / 2) as f32 * CELL_PX,
            (self.origin.1 + self.cells_y / 2) as f32 * CELL_PX,
        )
    }
}

impl TableMap {
    /// The Tactical Sketch fallback: an open dev field.
    #[must_use]
    pub fn sketch() -> Self {
        let mut cells = std::collections::HashMap::new();
        for x in -crate::fog::MAP_HALF..=crate::fog::MAP_HALF {
            for y in -crate::fog::MAP_HALF..=crate::fog::MAP_HALF {
                cells.insert(Pos(x, y), GridCell::default());
            }
        }
        Self {
            cells_x: 2 * crate::fog::MAP_HALF + 1,
            cells_y: 2 * crate::fog::MAP_HALF + 1,
            origin: Pos(-crate::fog::MAP_HALF, -crate::fog::MAP_HALF),
            cells,
            format: None,
        }
    }
}

/// Look for a map file at startup: `BLACKLETTER_MAP=path.uvtt` or
/// `scratch/vtt-local/map.(uvtt|dd2vtt)`, then the committed demo
/// fixture in `test-assets/` (scratch/ is gitignored, so a fresh
/// clone would otherwise always land in the sketch fallback — and
/// grading (`g`) has nothing to grade without a backdrop quad).
#[must_use]
pub fn discover_map() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BLACKLETTER_MAP") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    for dir in ["scratch/vtt-local", "test-assets"] {
        for name in ["map.uvtt", "map.dd2vtt"] {
            let p = PathBuf::from(dir).join(name);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Start both views centered on the map extent (tokens seed there
/// too, so frame one shows the table), zoomed so the map fills
/// ~75% of the viewport (reviewer: the map sat small in a black
/// void on load). Zoom is per-axis fit of the map's world span;
/// the larger axis governs (the map must fit whole).
fn center_cameras(
    table_cam: &mut crate::cam::TableCamera,
    dm_cam: &mut crate::cam::DmCamera,
    map: &TableMap,
    window: Option<&Window>,
    anchor: &mut crate::cam::FocusAnchor,
) {
    let c = map.center_world();
    table_cam.center = c;
    dm_cam.center = c;
    if let Some(w) = window {
        let span_x = map.cells_x as f32 * crate::mirror::CELL_PX;
        let span_y = map.cells_y as f32 * crate::mirror::CELL_PX;
        // Bevy zoom semantics: scale >1 zooms OUT. Fit each axis to
        // 75% of the viewport; the governing (larger) scale keeps
        // the whole map inside.
        let fit = (span_x / (w.width() * 0.75)).max(span_y / (w.height() * 0.75));
        let zoom = fit.clamp(0.25, 4.0);
        table_cam.zoom = zoom;
        dm_cam.zoom = zoom;
        anchor.center = c;
        anchor.zoom = zoom;
    }
}

/// Load + spawn: backdrop quad (if the image exists), fog resized to
/// the map extent, blocked cells into `TableMap`. Runs once.
pub fn load_map(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<grade::BackdropMaterial>>,
    theme: Res<crate::theme::ActiveTheme>,
    grade_state: Res<grade::GradeState>,
    mut fog: ResMut<FogState>,
    mut table_map: ResMut<TableMap>,
    mut table_cam: ResMut<crate::cam::TableCamera>,
    mut dm_cam: ResMut<crate::cam::DmCamera>,
    mut anchor: ResMut<crate::cam::FocusAnchor>,
    table: Res<LocalTable>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    let Some(path) = discover_map() else {
        info!(
            "no map file: Tactical Sketch fallback ({} cells)",
            table_map.cells.len()
        );
        let win = windows.single().ok();
        center_cameras(&mut table_cam, &mut dm_cam, &table_map, win, &mut anchor);
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            error!("map {path:?}: {e} — sketch fallback");
            return;
        }
    };
    let imported: ImportedMap = match io::parse(&text) {
        Ok(m) => m,
        Err(e) => {
            error!("map {path:?}: {e} — sketch fallback");
            return;
        }
    };
    info!(
        "map loaded: {:?} {}x{} cells @ {} px/cell, {} blocked",
        imported.format,
        imported.cells_x,
        imported.cells_y,
        imported.ppi,
        imported.blocked.len()
    );

    // Grid: fold the import into cells.
    table_map.cells_x = imported.cells_x;
    table_map.cells_y = imported.cells_y;
    table_map.origin = Pos(0, 0);
    table_map.cells = io::to_cells(&imported);
    table_map.format = Some(match imported.format {
        io::MapFormat::Dd2vtt => "dd2vtt",
        io::MapFormat::Uvtt => "uvtt",
    });

    // Fog covers the whole map, all fogged (BLACKLETTER_FOG=clear
    // starts fully revealed — dev/probe hook only).
    *fog = FogState::all_fogged(imported.cells_x.max(imported.cells_y), Pos(0, 0));
    if std::env::var("BLACKLETTER_FOG").as_deref() == Ok("clear") {
        fog.fogged.iter_mut().for_each(|f| *f = false);
    }

    // Backdrop: the image sits beside the .vtt file. Load it
    // directly from disk (the asset server resolves paths against
    // the binary's assets/ dir, which campaign-adjacent art is not).
    let img_path = path.parent().unwrap().join(&imported.image);
    if img_path.exists() {
        let buffer = match std::fs::read(&img_path) {
            Ok(b) => b,
            Err(e) => {
                error!("backdrop {img_path:?}: {e}");
                return;
            }
        };
        let img = match Image::from_buffer(
            &buffer,
            bevy::image::ImageType::Extension("png"),
            bevy::image::CompressedImageFormats::NONE, // PNG/JPG decode; no GPU-compressed formats
            true,
            bevy::image::ImageSampler::default(),
            bevy::asset::RenderAssetUsages::default(),
        ) {
            Ok(i) => i,
            Err(e) => {
                error!("backdrop decode {img_path:?}: {e}");
                return;
            }
        };
        let handle = images.add(img);
        let span_x = imported.cells_x as f32 * CELL_PX;
        let span_y = imported.cells_y as f32 * CELL_PX;
        // Graded backdrop (plan §2.3/§3.3): a material quad, not a
        // plain sprite, so the 3-mode toggle runs per fragment over
        // the source texture — the image file is never modified.
        let ramp = [
            grade::ramp_srgb(theme.palette.bg),
            grade::ramp_srgb(theme.map_tokens.room_fill),
            grade::ramp_srgb(theme.palette.text),
        ];
        let material = materials.add(grade::BackdropMaterial {
            map: handle,
            mode: grade::mode_code(grade_state.mode),
            ramp,
        });
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(span_x, span_y))),
            MeshMaterial2d(material),
            // Map cells run 0..cells: center the quad on the extent.
            Transform::from_xyz(span_x / 2.0, span_y / 2.0, -1.0),
            crate::app::TABLE_LAYER,
            Backdrop,
        ));
        info!("backdrop spawned from {img_path:?}");
    } else {
        warn!("map references {img_path:?} which does not exist: grid-only");
    }
    let win = windows.single().ok();
    center_cameras(&mut table_cam, &mut dm_cam, &table_map, win, &mut anchor);
    let _ = table.encounter;
}

/// Marks the backdrop sprite.
#[derive(Component)]
pub struct Backdrop;
