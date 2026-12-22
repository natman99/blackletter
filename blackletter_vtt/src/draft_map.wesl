//! Laser-Cut draft map (plan §3.3 tier 1): one quad pass over the
//! R16Float SDF baked by `blackletter_map::sdf`. Zero `time`
//! uniforms — 0% GPU at rest under desktop_app() semantics.
//!
//! The SDF is signed distance in TEXELS (negative inside floor),
//! sampled LINEAR (the field is smooth, so interpolation gives
//! sub-texel boundary placement for free). Layers, back to front:
//!
//! 1. floor interior: transparent (the backdrop/sketch shows
//!    through), with a faint accent dot grid at `dot_spacing` world
//!    px;
//! 2. just outside the boundary: the laser-cut wall band — solid
//!    `wall_color` from the boundary out to `wall_half` world px;
//! 3. ON the boundary: a 1px `accent` hairline (the cut line).

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniforms 2..6.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var sdf_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var sdf_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> params: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> wall_color: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> dot_color: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> accent: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> quad_rect: vec4<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Bevy's Rectangle mesh puts uv.y=0 at the quad's TOP edge; the
    // SDF texture's row 0 is the map's BOTTOM. Flip v.
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let d_texel = textureSample(sdf_texture, sdf_sampler, uv).r;

    // World px per texel, dot spacing, wall band half-width.
    let px_per_texel = params.x;
    let dot_spacing = params.y;
    let wall_half = params.z;

    // World position of this fragment (uv -> quad rect; uv.y was
    // flipped to match the texture, but world y grows up, and
    // quad_rect.y0 is the quad's BOTTOM edge).
    let world = vec2<f32>(
        quad_rect.x + uv.x * quad_rect.z,
        quad_rect.y + uv.y * quad_rect.w,
    );

    // Distance in world px from the boundary (negative = inside).
    let d_px = d_texel * px_per_texel;

    // 1px accent hairline ON the boundary (screen px via fwidth of
    // the distance field: |grad d| ~ 1 per texel).
    let px = abs(d_texel) < fwidth(d_texel) * 0.75;
    if (px) {
        return accent;
    }

    // Laser-cut wall band: from the boundary outward to wall_half.
    if (d_px > 0.0 && d_px < wall_half) {
        // Soft outer edge keeps the band from aliasing at zoom-out.
        let t = 1.0 - smoothstep(wall_half * 0.6, wall_half, d_px);
        return vec4<f32>(wall_color.rgb, wall_color.a * t);
    }

    // Floor interior: faint dot grid (the plan's dot-grid floor
    // treatment), transparent elsewhere.
    if (d_px < 0.0) {
        let g = fract(world / dot_spacing) - 0.5;
        let r = 0.14; // dot radius in spacing units
        let dd = length(g);
        let a = (1.0 - smoothstep(r - 0.06, r + 0.06, dd)) * dot_color.a;
        if (a > 0.01) {
            return vec4<f32>(dot_color.rgb, a);
        }
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    // Outside the wall band: fully transparent.
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
