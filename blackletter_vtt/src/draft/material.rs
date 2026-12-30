//! The draft quad material (SDF + theme colors; uniform layout
//! mirrors `draft_map.wesl`) and the embedded shader registration.

use bevy::asset::{Asset, AssetPath, embedded_path};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct DraftMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub sdf: Handle<Image>,
    /// (world px per SDF texel, dot spacing px, wall half px,
    /// bevel strip half px)
    #[uniform(2)]
    pub params: Vec4,
    /// The raised top face of the extruded wall cap.
    #[uniform(3)]
    pub wall_top: Vec4,
    /// The darker bevel face hugging the cut edge.
    #[uniform(4)]
    pub wall_bevel: Vec4,
    /// The 1px hairline cut edge ON the boundary (pale ink).
    #[uniform(5)]
    pub hairline: Vec4,
    /// Floor interior fill (`room_fill`).
    #[uniform(6)]
    pub floor_fill: Vec4,
    /// Dot grid over the floor (`border()` at 40%).
    #[uniform(7)]
    pub dot_color: Vec4,
    /// Quad rect in world px: (x0, y0, w, h) — the shader recovers
    /// world coords from uv for the dot grid.
    #[uniform(8)]
    pub quad_rect: Vec4,
    /// Cell-resolution elevation map (48x48, R8Unorm, z + 64
    /// biased): NEAREST, sampled for the drop-off hachures.
    #[texture(9)]
    #[sampler(10)]
    pub elev: Handle<Image>,
    /// (cell size in world px, uv step per elevation texel,
    /// hachure tick length px, hachure tick spacing px)
    #[uniform(11)]
    pub elev_params: Vec4,
}

impl Material2d for DraftMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("../../assets/shaders/draft_map.wesl"))
            .with_source("embedded")
            .into()
    }
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

pub fn register_draft_shader(app: &mut bevy::app::App) {
    bevy::asset::embedded_asset!(app, "../../assets/shaders/draft_map.wesl");
}
