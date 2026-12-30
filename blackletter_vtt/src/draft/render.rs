//! The live SDF/elevation textures and the draft quad: build at
//! boot, sync on every draft change.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use blackletter_map::sdf::{self as mapsdf, SdfBaker};
use blackletter_table::grid::Pos;

use super::material::DraftMaterial;
use super::state::*;
use crate::mapload::TableMap;
use crate::mirror::CELL_PX;
use crate::theme;

#[derive(Resource)]
pub struct DraftBaker {
    pub baker: SdfBaker,
    pub image: Handle<Image>,
    /// The cell-resolution elevation texture (hachure source).
    pub elev_image: Handle<Image>,
    pub material: Handle<DraftMaterial>,
    #[allow(dead_code)]
    pub quad: Entity,
}

/// R16Float texel bytes from the baker field (half via `half::f16`).
#[must_use]
pub fn sdf_texel_data(field: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len() * 2);
    for &d in field {
        out.extend_from_slice(&half::f16::from_f32(d).to_le_bytes());
    }
    out
}

/// Build the SDF image (R16Float, LINEAR sampling — the field is
/// already smooth, linear gets free sub-texel distance).
#[must_use]
pub fn sdf_image(baker: &SdfBaker) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: baker.width() as u32,
            height: baker.height() as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        sdf_texel_data(baker.field()),
        TextureFormat::R16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = bevy::image::ImageSampler::linear();
    img
}

/// Cell-resolution elevation image: one texel per draft cell,
/// R8Unorm holding `z + 64` (NEAREST — levels are per-cell, never
/// interpolated). The shader decodes `(texel * 255) - 64`.
#[must_use]
pub fn elev_image(elev: &std::collections::HashMap<Pos, i16>) -> Image {
    let data = elev_texel_data(elev);
    let mut img = Image::new(
        Extent3d {
            width: TEX_CELLS as u32,
            height: TEX_CELLS as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = bevy::image::ImageSampler::nearest();
    img
}

/// Texel -> cell floor division (texels per cell = SDF_PX_PER_CELL;
/// matches the carver's `covers` mapping, which floors
/// (texel + 0.5) / SDF_PX_PER_CELL — identical for integer texels).
#[must_use]
fn div_f(texel: i32, per_cell: i32) -> i32 {
    texel.div_euclid(per_cell)
}

/// Spawn the draft quad (layer 1: DM cockpit only).
pub fn spawn_draft_quad(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<DraftMaterial>>,
    theme: Res<crate::theme::ActiveTheme>,
    table_map: Res<TableMap>,
) {
    let mut baker = SdfBaker::new(TEX_CELLS * SDF_PX_PER_CELL, TEX_CELLS * SDF_PX_PER_CELL);
    // Seed the SDF from the loaded map's blocked cells: imported
    // walls then render with the same architectural mass as carved
    // ones (solid cap + bevel + hairline) instead of reading as flat
    // backdrop texture. The carver's own coverage composites on top
    // of this baseline (a carve over an imported wall replaces it by
    // design, per the module header).
    let blocked: Vec<(i32, i32)> = table_map
        .cells
        .iter()
        .filter(|(_, c)| c.blocked)
        .map(|(p, _)| (p.0, p.1))
        .collect();
    let blocked: std::collections::HashSet<(i32, i32)> = blocked.into_iter().collect();
    baker.bake_dirty(|x, y| {
        let cell = (
            TEX_ORIGIN + div_f(x, SDF_PX_PER_CELL),
            TEX_ORIGIN + div_f(y, SDF_PX_PER_CELL),
        );
        blocked.contains(&cell)
    });

    let span = TEX_CELLS as f32 * CELL_PX;
    let lo = TEX_ORIGIN as f32 * CELL_PX;
    let img = images.add(sdf_image(&baker));
    let elev_img = images.add(elev_image(&std::collections::HashMap::new()));
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let mat = materials.add(DraftMaterial {
        sdf: img.clone(),
        params: Vec4::new(
            CELL_PX / SDF_PX_PER_CELL as f32,
            DOT_SPACING_PX,
            WALL_HALF_PX,
            BEVEL_HALF_PX,
        ),
        wall_top: theme::rgb_vec4(m.wall_light, 1.0),
        wall_bevel: theme::rgb_vec4(m.wall_dark, 1.0),
        hairline: theme::rgb_vec4(p.text_dim, 1.0),
        floor_fill: theme::rgb_vec4(m.room_fill, 1.0),
        dot_color: theme::rgb_vec4(p.border, 0.4),
        quad_rect: Vec4::new(lo, lo, span, span),
        elev: elev_img.clone(),
        // One elevation texel = one cell = 1/TEX_CELLS of the quad.
        elev_params: Vec4::new(
            CELL_PX,
            1.0 / TEX_CELLS as f32,
            CELL_PX * 0.34, // tick length: a third of a cell
            CELL_PX * 0.25, // tick spacing: four ticks per cell edge
        ),
    });
    let quad = commands
        .spawn((
            Mesh2d(meshes.add(Rectangle::new(span, span))),
            MeshMaterial2d(mat.clone()),
            // Above the backdrop (-1), below tokens/previews (>= 1).
            Transform::from_xyz(lo + span / 2.0, lo + span / 2.0, 0.5),
            bevy::picking::Pickable::IGNORE,
            crate::app::DM_LAYER,
        ))
        .id();
    info!(
        "draft quad spawned ({span}x{span} px, {}x{} SDF texels)",
        baker.width(),
        baker.height()
    );
    commands.insert_resource(DraftBaker {
        baker,
        image: img,
        elev_image: elev_img,
        material: mat,
        quad,
    });
}

/// Re-bake the SDF over the carving's dirty bounds and push the
/// texture (change-gated by `DraftState::dirty`).
pub fn sync_draft_texture(
    mut draft: ResMut<DraftState>,
    mut baker: ResMut<DraftBaker>,
    mut images: ResMut<Assets<Image>>,
) {
    if !draft.dirty {
        return;
    }
    draft.dirty = false;

    // Dirty region: new bounds ∪ previously baked bounds, in
    // texels (undo shrinks the carving; the old area must re-bake
    // to outside).
    let px = |c: i32| (c - TEX_ORIGIN) * SDF_PX_PER_CELL;
    let (nx0, ny0, nx1, ny1) = draft.carver.bounds().unwrap_or((0, 0, 0, 0));
    let (ox0, oy0, ox1, oy1) = draft.baked_bounds.unwrap_or((0, 0, 0, 0));
    draft.baked_bounds = draft.carver.bounds();
    let clamp = |v: i32| v.clamp(TEX_ORIGIN, TEX_ORIGIN + TEX_CELLS);
    if nx0 < TEX_ORIGIN
        || ny0 < TEX_ORIGIN
        || nx1 > TEX_ORIGIN + TEX_CELLS
        || ny1 > TEX_ORIGIN + TEX_CELLS
    {
        warn!("carving beyond the {TEX_CELLS}-cell draft texture extent — clamped");
    }
    let region = mapsdf::Rect {
        x0: px(clamp(nx0.min(ox0))),
        y0: px(clamp(ny0.min(oy0))),
        x1: px(clamp(nx1.max(ox1))),
        y1: px(clamp(ny1.max(oy1))),
    };
    baker.baker.mark_dirty(region);
    let carver = &draft.carver;
    let covers = |x: i32, y: i32| {
        carver.covers(
            (TEX_ORIGIN as f64) + (f64::from(x) + 0.5) / f64::from(SDF_PX_PER_CELL),
            (TEX_ORIGIN as f64) + (f64::from(y) + 0.5) / f64::from(SDF_PX_PER_CELL),
        )
    };
    baker.baker.bake_dirty(covers);
    if let Some(mut img) = images.get_mut(&baker.image) {
        img.data = Some(sdf_texel_data(baker.baker.field()));
    }
    // The elevation map is 48x48 texels total — cheaper to rewrite
    // wholesale than to track a dirty region for it.
    if let Some(mut img) = images.get_mut(&baker.elev_image) {
        img.data = Some(elev_texel_data(&draft.elev));
    }
}

/// R8Unorm texel bytes for the elevation map (z + 64 biased).
#[must_use]
pub fn elev_texel_data(elev: &std::collections::HashMap<Pos, i16>) -> Vec<u8> {
    let mut data = vec![64u8; (TEX_CELLS as usize) * (TEX_CELLS as usize)];
    for (&Pos(x, y), &z) in elev {
        let cx = x - TEX_ORIGIN;
        let cy = y - TEX_ORIGIN;
        if (0..TEX_CELLS).contains(&cx) && (0..TEX_CELLS).contains(&cy) {
            // Row-major from the texture's bottom row (uv.y is
            // flipped in the shader, matching the SDF convention).
            data[(cy as usize) * TEX_CELLS as usize + cx as usize] =
                (i16::from(z) + 64).clamp(0, 255) as u8;
        }
    }
    data
}
