//! Fog of war (plan §3.3: "one shared fog mask `Handle<Image>`
//! sampled by two map-sized `.wesl` `Material2d` quads — translucent
//! tint + contours on the DM camera, opaque/mist on the Player
//! camera"). One texture, one texel per cell, three states:
//!
//! ```text
//! 0   unexplored   never revealed — players see opaque void
//! 128 explored     revealed, not currently viewed (the survey)
//! 255 in-view      the DM's current view circle (`v` toggles)
//! ```
//!
//! The PLAYER quad (layer 0, both windows) renders unexplored as
//! opaque `fog` void and explored as clear. The DM quad (layer 1,
//! cockpit camera only) renders unexplored as a translucent scrim
//! (`fog_dm_scrim`), explored as a lighter veil, and draws the 1px
//! `accent` survey contour along the explored/unexplored boundary —
//! the DM sees the shape of what has been mapped even where the
//! table-side veil hides it.
//!
//! Hidden tokens stay on layer 1, so the player window is
//! spoiler-free by construction; the DM's scrim keeps the map
//! readable underneath.

use bevy::asset::{Asset, AssetPath, RenderAssetUsages, embedded_path};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

use blackletter_table::grid::Pos;

use crate::mirror::CELL_PX;

/// Half-extent of the dev table in cells (matches input's grid).
pub const MAP_HALF: i32 = 20;

/// Texel encodings (R8): see module docs.
pub const UNEXPLORED: u8 = 0;
pub const EXPLORED: u8 = 128;
pub const IN_VIEW: u8 = 255;

/// Authoritative-ish fog state (DM-authored reveals; vision from
/// token line-of-sight lands with Phase 3's lighting work). Sized to
/// the loaded map (or the dev table's default extent).
#[derive(Resource)]
pub struct FogState {
    pub size: u32,
    /// World cell at the texture's (0,0) texel.
    pub origin: Pos,
    /// Row-major, index = (y - origin.y) * size + (x - origin.x).
    /// true = never revealed (unexplored).
    pub fogged: Vec<bool>,
    /// true = currently in the DM's view circle (toggle with `v`).
    pub sight: Vec<bool>,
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
        let n = (size * size) as usize;
        Self {
            fogged: vec![true; n],
            sight: vec![false; n],
            size,
            origin,
        }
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

    /// Reveal: cells become explored, and join the current view.
    pub fn reveal(&mut self, center: Pos, radius_cells: i32) {
        let hi = self.size as i32;
        for y in (center.1 - radius_cells).max(self.origin.1)
            ..=(center.1 + radius_cells).min(self.origin.1 + hi - 1)
        {
            for x in (center.0 - radius_cells).max(self.origin.0)
                ..=(center.0 + radius_cells).min(self.origin.1 + hi - 1)
            {
                // Circular reveal.
                let dx = x - center.0;
                let dy = y - center.1;
                if dx * dx + dy * dy > radius_cells * radius_cells {
                    continue;
                }
                if let Some(i) = self.idx(Pos(x, y)) {
                    self.fogged[i] = false;
                    self.sight[i] = true;
                }
            }
        }
    }

    /// Toggle for `v`: the current-view circle on or off.
    pub fn set_sight(&mut self, on: bool) {
        self.sight.iter_mut().for_each(|s| *s = on);
    }

    /// Cell visibility (used by the player readout's infosec gate
    /// and the Phase 3 vision pass).
    #[must_use]
    pub fn is_fogged(&self, p: Pos) -> bool {
        self.idx(p).is_none_or(|i| self.fogged[i])
    }
}

/// The player-side fog material: the void + the explored hatch
/// shroud + the screen-space sightline contour.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct FogMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub fog: Handle<Image>,
    /// Veil alpha over explored-but-not-in-view cells.
    #[uniform(2)]
    pub explored_alpha: f32,
    /// Veil color from the active theme's `fog` token.
    #[uniform(3)]
    pub fog_color: Vec3,
    /// Hatch/void-dot color: the theme's `hatch` token.
    #[uniform(4)]
    pub hatch_color: Vec3,
    /// Sightline contour hairline: the theme's `accent` token.
    #[uniform(5)]
    pub contour_color: Vec3,
    /// Quad rect in world px: (x0, y0, w, h) — the shader recovers
    /// world coords from uv for the world-anchored patterns.
    #[uniform(6)]
    pub quad_rect: Vec4,
}

impl Material2d for FogMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("../assets/shaders/fog.wesl"))
            .with_source("embedded")
            .into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// The DM-side fog material: scrim over unexplored, light veil over
/// explored, the drafting hatch over both shroud states (~25%: the
/// DM reads staged content under it), and the 1px `accent` contour
/// hairlines — the survey boundary and the exact player sightline.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct FogDmMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub fog: Handle<Image>,
    /// Scrim alpha over unexplored cells.
    #[uniform(2)]
    pub unexplored_alpha: f32,
    /// Veil alpha over explored cells.
    #[uniform(3)]
    pub explored_alpha: f32,
    /// Scrim color: the theme's `fog_dm_scrim` token.
    #[uniform(4)]
    pub scrim_color: Vec3,
    /// Contour color: the theme's `accent` token.
    #[uniform(5)]
    pub accent: Vec3,
    /// Shroud hatch color: the theme's `hatch` token.
    #[uniform(6)]
    pub hatch_color: Vec3,
    /// Quad rect in world px: (x0, y0, w, h).
    #[uniform(7)]
    pub quad_rect: Vec4,
}

impl Material2d for FogDmMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("../assets/shaders/fog_dm.wesl"))
            .with_source("embedded")
            .into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// Owns the fog: both material plugins, the embedded shaders, the
/// fog state/dirty resources, and the startup quad spawn (after
/// `load_map` resizes the fog to the loaded map).
pub struct FogPlugin;

impl bevy::app::Plugin for FogPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        register_fog_shader(app);
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<FogMaterial>::default())
            .add_plugins(bevy::sprite_render::Material2dPlugin::<FogDmMaterial>::default())
            .add_systems(Startup, spawn_fog.in_set(crate::app::Boot::Fog))
            .insert_resource(FogState::new_all_fogged())
            .init_resource::<FogDirty>();
    }
}

/// Register the embedded fog shaders (call from app setup).
pub fn register_fog_shader(app: &mut bevy::app::App) {
    bevy::asset::embedded_asset!(app, "../assets/shaders/fog.wesl");
    bevy::asset::embedded_asset!(app, "../assets/shaders/fog_dm.wesl");
}

/// Build the fog image from state (R8: one byte per cell).
#[must_use]
pub fn fog_image(state: &FogState) -> Image {
    Image::new(
        Extent3d {
            width: state.size,
            height: state.size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        fog_texel_data(state),
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Texel bytes for the current state (shared by image build and
/// the dirty-sync push).
#[must_use]
pub fn fog_texel_data(state: &FogState) -> Vec<u8> {
    state
        .fogged
        .iter()
        .zip(state.sight.iter())
        .map(|(&fogged, &sight)| match (fogged, sight) {
            (true, _) => UNEXPLORED,
            (false, true) => IN_VIEW,
            (false, false) => EXPLORED,
        })
        .collect()
}

/// Marks a fog quad; its shared image handle is refreshed on
/// reveal/sight change.
#[derive(Component)]
pub struct FogQuad {
    pub image: Handle<Image>,
}

/// Spawn both fog quads (player + DM) over the map extent, sharing
/// one texture.
pub fn spawn_fog(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FogMaterial>>,
    mut dm_materials: ResMut<Assets<FogDmMaterial>>,
    state: Res<FogState>,
    theme: Res<crate::theme::ActiveTheme>,
    map: Res<crate::mapload::TableMap>,
) {
    let img = images.add(fog_image(&state));
    // Nearest sampling: crisp cell edges, no blur.
    if let Some(mut img) = images.get_mut(&img) {
        img.sampler = bevy::image::ImageSampler::nearest();
    }
    // The quads cover exactly the fog texture's cell extent, anchored
    // at the fog origin (map cells run origin..origin+size).
    let span_x = map.cells_x as f32 * CELL_PX;
    let span_y = map.cells_y as f32 * CELL_PX;
    let x0 = state.origin.0 as f32 * CELL_PX;
    let y0 = state.origin.1 as f32 * CELL_PX;
    let cx = x0 + span_x / 2.0;
    let cy = y0 + span_y / 2.0;
    // World rect for the shaders' world-anchored hatch/dot patterns.
    let quad_rect = Vec4::new(x0, y0, span_x, span_y);
    let mat = materials.add(FogMaterial {
        fog: img.clone(),
        explored_alpha: 0.18,
        fog_color: crate::theme::rgb_vec3(theme.map_tokens.fog),
        hatch_color: crate::theme::rgb_vec3(theme.map_tokens.hatch),
        contour_color: crate::theme::rgb_vec3(theme.palette.accent),
        quad_rect,
    });
    let dm_mat = dm_materials.add(fog_dm_material(&img, &theme, quad_rect));
    let mesh = meshes.add(Rectangle::new(span_x, span_y));
    bevy::log::info!(
        "fog quads spawned ({span_x}x{span_y} px, {}x{} texels, shared texture)",
        state.size,
        state.size
    );
    // Player/table veil: layer 0+2 — the player camera sees it, the
    // DM cockpit camera excludes layer 2 and gets only the scrim
    // quad below.
    commands.spawn((
        Mesh2d(mesh.clone()),
        MeshMaterial2d(mat),
        Transform::from_xyz(cx, cy, crate::grammar::z::FOG_VEIL), // above tokens, below UI
        // The fog veil must never eat pointer events for the tokens
        // under it.
        bevy::picking::Pickable::IGNORE,
        crate::app::PLAYER_LAYER,
        FogQuad { image: img.clone() },
    ));
    // DM cockpit treatment: layer 1, cockpit camera only (its mask
    // includes layer 1; the player camera's does not).
    commands.spawn((
        Mesh2d(mesh),
        MeshMaterial2d(dm_mat),
        Transform::from_xyz(cx, cy, crate::grammar::z::FOG_VEIL + 1.0),
        bevy::picking::Pickable::IGNORE,
        crate::app::DM_LAYER,
        FogQuad { image: img },
    ));
}

/// Build the DM material from the theme (shared by spawn and
/// retheme).
#[must_use]
pub fn fog_dm_material(
    img: &Handle<Image>,
    theme: &crate::theme::ActiveTheme,
    quad_rect: Vec4,
) -> FogDmMaterial {
    FogDmMaterial {
        fog: img.clone(),
        unexplored_alpha: 0.55,
        explored_alpha: 0.12,
        scrim_color: crate::theme::rgb_vec3(theme.map_tokens.fog_dm_scrim),
        accent: crate::theme::rgb_vec3(theme.palette.accent),
        hatch_color: crate::theme::rgb_vec3(theme.map_tokens.hatch),
        quad_rect,
    }
}

/// Push fog changes to the shared GPU image (change-gated: only
/// after a reveal or sight toggle, not per frame).
pub fn sync_fog_texture(
    state: Res<FogState>,
    mut dirty: ResMut<FogDirty>,
    mut images: ResMut<Assets<Image>>,
    quads: Query<&FogQuad>,
) {
    if !dirty.0 {
        return;
    }
    // Consume the flag: otherwise the fog texture re-uploads every
    // frame (a per-frame GPU write forever).
    dirty.0 = false;
    let data = fog_texel_data(&state);
    for quad in quads.iter() {
        if let Some(mut img) = images.get_mut(&quad.image) {
            img.data = Some(data.clone());
        }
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

/// `v` toggles the current-view circle (in-view cells vs. plain
/// explored): DM sees where the survey currently reaches.
pub fn sight_toggle_key(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<FogState>,
    mut dirty: ResMut<FogDirty>,
) {
    if *mode != crate::input::InputMode::Table || !keys.just_pressed(KeyCode::KeyV) {
        return;
    }
    let on = !state.sight.iter().any(|&s| s);
    state.set_sight(on);
    dirty.0 = true;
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
        assert!(
            s.is_fogged(Pos(99, 99)), // off-map reads as fogged
            "outside the map is fog"
        );
        s.reveal(Pos(0, 0), 2);
        assert!(!s.is_fogged(Pos(0, 0)));
        assert!(!s.is_fogged(Pos(2, 0)));
        assert!(!s.is_fogged(Pos(1, 1)), "diagonal within radius clears");
        assert!(
            s.is_fogged(Pos(2, 2)),
            "circular: corner outside radius stays fogged"
        );
    }

    #[test]
    fn reveal_marks_explored_and_in_view() {
        let mut s = FogState::new_all_fogged();
        s.reveal(Pos(0, 0), 1);
        let i = s.idx(Pos(0, 0)).unwrap();
        assert!(!s.fogged[i] && s.sight[i]);
        s.set_sight(false);
        assert!(
            !s.fogged[i] && !s.sight[i],
            "explored survives the sight toggle"
        );
    }

    #[test]
    fn texels_encode_three_states() {
        let mut s = FogState::new_all_fogged();
        s.reveal(Pos(0, 0), 1);
        let data = fog_texel_data(&s);
        assert_eq!(data[s.idx(Pos(0, 0)).unwrap()], IN_VIEW);
        // Revealed but sight off -> explored.
        s.set_sight(false);
        let data = fog_texel_data(&s);
        assert_eq!(data[s.idx(Pos(0, 0)).unwrap()], EXPLORED);
        // Never revealed -> unexplored.
        assert_eq!(data[s.idx(Pos(10, 10)).unwrap()], UNEXPLORED);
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
        // Center texel in view, a far corner still unexplored.
        let center = ((MAP_HALF) as u32 * expect + MAP_HALF as u32) as usize;
        assert_eq!(data[center], IN_VIEW);
        assert_eq!(data[0], UNEXPLORED);
    }
}
