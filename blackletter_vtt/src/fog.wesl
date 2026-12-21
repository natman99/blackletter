//! Fog-of-war fragment shader (plan §Phase 2: shared-texture `.wesl`
//! `Material2d`). The mesh2d vertex stage supplies `in.uv`; the fog
//! texture is one texel per grid cell (white = revealed, black =
//! fogged), sampled nearest so cell edges stay crisp.

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive, which gives each
// #[uniform(n)] field its own binding: texture 0, sampler 1,
// uniform 2 (fog_alpha), uniform 3 (fog_color).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var fog_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> fog_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> fog_color: vec3<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // One texel per cell: sample at the cell center. The quad spans
    // the whole map, so uv maps the whole texture.
    let fogged = textureSample(fog_texture, fog_sampler, in.uv).r;
    // fogged texel = 0 -> full fog; revealed texel = 1 -> clear.
    let alpha = (1.0 - fogged) * fog_alpha;
    return vec4<f32>(fog_color, alpha);
}
