//! Fog of war (plan §Phase 2: "shared-texture `.wesl` `Material2d`
//! fog-of-war quads"). One quad over the whole map, one texture with
//! one texel per cell (white = revealed, black = fogged): a single
//! draw call, and reveal changes touch texels, not entities. The fog
//! renders on layer 0 — BOTH windows show it (fog is spoiler-free by
//! construction: hidden tokens live on layer 1, so they are absent
//! under the fog for everyone; the DM's cockpit shows the same fog
//! and the DM knows what's under it).

use bevy::asset::{embedded_path, Asset, AssetPath, RenderAssetUsages};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

use blackletter_table::grid::Pos;

use crate::mirror::CELL_PX;

/// Half-extent of the dev table in cells (matches input's grid).
pub const MAP_HALF: i32 = 20;

/// Authoritative-ish fog state (DM-authored reveals; vision from
/// token line-of-sight lands with Phase 3's lighting work). Sized to
/// the loaded map (or the dev table's default extent).
#[derive(Resource)]
pub struct FogState {
    pub size: u32,
    /// World cell at the texture's (0,0) texel.
    pub origin: Pos,
    /// Row-major, index = (y - origin.y) * size + (x - origin.x).
    pub fogged: Vec<bool>,
}

impl FogState {
    /// The dev-table default: a square around the origin.
    #[must_use]
    pub fn new_all_fogged() -> Self {
        Self::all_fogged(2 * MAP_HALF + 1, Pos(-MAP_HALF, -MAP_HALF))
    }

    #[must_use]
    pub fn all_fogged(size: i32, origin: Pos) -> Self {
        let size = size.max(1) as u32;
        Self { size, origin, fogged: vec![true; (size * size) as usize] }
    }

    #[must_use]
    pub fn idx(&self, p: Pos) -> Option<usize> {
        let x = (p.0 - self.origin.0) as u32;
        let y = (p.1 - self.origin.1) as u32;
        if x >= self.size || y >= self.size {
            return None;
        }
        Some((y * self.size + x) as usize)
    }

    pub fn reveal(&mut self, center: Pos, radius_cells: i32) {
        let hi = self.size as i32;
        for y in (center.1 - radius_cells).max(self.origin.1)
            ..=(center.1 + radius_cells).min(self.origin.1 + hi - 1)
        {
            for x in (center.0 - radius_cells).max(self.origin.0)
                ..=(center.0 + radius_cells).min(self.origin.0 + hi - 1)
            {
                // Circular reveal.
                let dx = x - center.0;
                let dy = y - center.1;
                if dx * dx + dy * dy > radius_cells * radius_cells {
                    continue;
                }
                if let Some(i) = self.idx(Pos(x, y)) {
                    self.fogged[i] = false;
                }
            }
        }
    }

    /// Used by tests and the Phase 3 vision pass.
    #[must_use]
    #[allow(dead_code)]
    pub fn is_fogged(&self, p: Pos) -> bool {
        self.idx(p).is_none_or(|i| self.fogged[i])
    }
}

/// The fog material: one texture sampled per fragment; texel white =
/// clear, black = fog. Alpha scales the fog veil.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct FogMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub fog: Handle<Image>,
    #[uniform(2)]
    pub fog_alpha: f32,
    /// Veil color from the active theme's `fog` token (plan §3.7:
    /// dark themes near-black, Vellum a warm charcoal so fog edges
    /// stay unmistakable on paper).
    #[uniform(3)]
    pub fog_color: Vec3,
}

impl Material2d for FogMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("fog.wesl")).with_source("embedded").into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// Register the embedded fog shader (call from app setup).
pub fn register_fog_shader(app: &mut bevy::app::App) {
    bevy::asset::embedded_asset!(app, "fog.wesl");
}

/// Build the fog image from state (R8: one byte per cell).
#[must_use]
pub fn fog_image(state: &FogState) -> Image {
    let data: Vec<u8> = state.fogged.iter().map(|&f| if f { 0 } else { 255 }).collect();
    Image::new(
        Extent3d { width: state.size, height: state.size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Spawn the fog quad + camera-facing setup once the map exists.
pub fn spawn_fog(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FogMaterial>>,
    state: Res<FogState>,
    theme: Res<crate::theme::ActiveTheme>,
    map: Res<crate::mapload::TableMap>,
) {
    let img = images.add(fog_image(&state));
    // Nearest sampling: crisp cell edges, no blur.
    if let Some(mut img) = images.get_mut(&img) {
        img.sampler = bevy::image::ImageSampler::nearest();
    }
    let fog_color = crate::theme::rgb_vec3(theme.map_tokens.fog);
    let mat = materials.add(FogMaterial {
        fog: img.clone(),
        fog_alpha: 0.92,
        fog_color,
    });
    // The quad covers exactly the fog texture's cell extent, anchored
    // at the fog origin (map cells run origin..origin+size).
    let span_x = map.cells_x as f32 * CELL_PX;
    let span_y = map.cells_y as f32 * CELL_PX;
    let cx = (state.origin.0 as f32 + map.cells_x as f32 / 2.0) * CELL_PX;
    let cy = (state.origin.1 as f32 + map.cells_y as f32 / 2.0) * CELL_PX;
    bevy::log::info!(
        "fog quad spawned ({span_x}x{span_y} px, {}x{} texels)",
        state.size,
        state.size
    );
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(span_x, span_y))),
        MeshMaterial2d(mat),
        Transform::from_xyz(cx, cy, 500.0), // above tokens, below UI
        // The fog veil must never eat pointer events for the tokens
        // under it.
        bevy::picking::Pickable::IGNORE,
        crate::TABLE_LAYER,
        FogQuad { image: img },
    ));
}

/// Marks the fog quad; its image handle is refreshed on reveal.
#[derive(Component)]
pub struct FogQuad {
    pub image: Handle<Image>,
}

/// Push fog changes to the GPU image (change-gated: only after a
/// reveal, not per frame).
pub fn sync_fog_texture(
    state: Res<FogState>,
    dirty: Res<FogDirty>,
    mut images: ResMut<Assets<Image>>,
    fog: Single<&FogQuad>,
) {
    if !dirty.0 {
        return;
    }
    if let Some(mut img) = images.get_mut(&fog.image) {
        let data: Vec<u8> = state.fogged.iter().map(|&f| if f { 0 } else { 255 }).collect();
        img.data = Some(data);
    }
}

/// Reveal trigger (DM presses `f` over a cell, or token-vision lands
/// later): flips texels and marks the texture dirty.
pub fn reveal_keys(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    preview: Res<crate::input::MovePreview>,
    mut state: ResMut<FogState>,
    mut dirty: ResMut<FogDirty>,
) {
    if *mode != crate::input::InputMode::Table || !keys.just_pressed(KeyCode::KeyF) {
        return;
    }
    if let Some(cell) = preview.hover {
        state.reveal(cell, 4);
        dirty.0 = true;
    }
}

#[derive(Resource, Default)]
pub struct FogDirty(pub bool);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circular_reveal_and_fog_queries() {
        let mut s = FogState::new_all_fogged();
        assert!(s.is_fogged(Pos(0, 0)));
        assert!(s.is_fogged(Pos(99, 99)), // off-map reads as fogged
            "outside the map is fog");
        s.reveal(Pos(0, 0), 2);
        assert!(!s.is_fogged(Pos(0, 0)));
        assert!(!s.is_fogged(Pos(2, 0)));
        assert!(!s.is_fogged(Pos(1, 1)), "diagonal within radius clears");
        assert!(s.is_fogged(Pos(2, 2)), "circular: corner outside radius stays fogged");
    }

    #[test]
    fn fog_image_is_one_texel_per_cell() {
        let mut s = FogState::new_all_fogged();
        s.reveal(Pos(0, 0), 1);
        let img = fog_image(&s);
        let expect = (2 * MAP_HALF + 1) as u32;
        assert_eq!(img.size(), UVec2::new(expect, expect));
        let data = img.data.unwrap();
        assert_eq!(data.len(), (expect * expect) as usize);
        // Center texel revealed, a far corner still fogged.
        let center = ((MAP_HALF) as u32 * expect + MAP_HALF as u32) as usize;
        assert_eq!(data[center], 255);
        assert_eq!(data[0], 0);
    }
}
