//! Laser-Cut draft map (plan §3.3 tier 1, §2.2 laser-cut 2.1D): one
//! quad pass over the R16Float SDF baked by `blackletter_map::sdf`.
//! Zero `time` uniforms — 0% GPU at rest under desktop_app()
//! semantics.
//!
//! The SDF is signed distance in TEXELS (negative inside floor),
//! sampled LINEAR (the field is smooth, so interpolation gives
//! sub-texel boundary placement for free). Layers, back to front:
//!
//! 1. floor interior: solid `floor_fill` (the plan's `room_fill`
//!    surface step) with a `border()`-colored dot grid at 40%
//!    (mockup guardrail #2: dots, not full square lines);
//! 2. just outside the boundary: the laser-cut wall band — the
//!    extruded cap. The inner strip (facing the floor) is the
//!    darker bevel face, the outer strip the raised top face: two
//!    flat matte surface steps, zero soft shadows;
//! 3. ON the boundary: a 1px hairline cut edge (pale ink).
//!
//! Strictly monochrome (plan §2.2): the wall/floor/prop layer reads
//! as charcoal surface steps + pale ink hairlines; color enters the
//! canvas only through the rubrication layer (tokens, zones, doors).

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniforms 2..8.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var sdf_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var sdf_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> params: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> wall_top: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> wall_bevel: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> hairline: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> floor_fill: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var<uniform> dot_color: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var<uniform> quad_rect: vec4<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Bevy's Rectangle mesh puts uv.y=0 at the quad's TOP edge; the
    // SDF texture's row 0 is the map's BOTTOM. Flip v.
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let d_texel = textureSample(sdf_texture, sdf_sampler, uv).r;

    // World px per texel, dot spacing, wall band half-width, bevel
    // strip width (the 4th component).
    let px_per_texel = params.x;
    let dot_spacing = params.y;
    let wall_half = params.z;
    let bevel_half = params.w;

    // World position of this fragment (uv -> quad rect; uv.y was
    // flipped to match the texture, but world y grows up, and
    // quad_rect.y0 is the quad's BOTTOM edge).
    let world = vec2<f32>(
        quad_rect.x + uv.x * quad_rect.z,
        quad_rect.y + uv.y * quad_rect.w,
    );

    // Distance in world px from the boundary (negative = inside).
    let d_px = d_texel * px_per_texel;

    // 1px hairline cut edge ON the boundary (screen px via fwidth
    // of the distance field: |grad d| ~ 1 per texel).
    let px = abs(d_texel) < fwidth(d_texel) * 0.75;
    if (px) {
        return hairline;
    }

    // Laser-cut wall band: from the boundary outward to wall_half.
    if (d_px > 0.0 && d_px < wall_half) {
        // Two matte surface steps: the bevel face hugs the cut
        // edge (darker), the raised top face runs to the outer
        // edge. The outer edge keeps a soft tail so the band does
        // not alias at zoom-out; the inner edge stays crisp.
        let outer_tail = 1.0 - smoothstep(wall_half * 0.75, wall_half, d_px);
        if (d_px < bevel_half) {
            return vec4<f32>(wall_bevel.rgb, wall_bevel.a);
        }
        return vec4<f32>(wall_top.rgb, wall_top.a * outer_tail);
    }

    // Floor interior: the room_fill surface step + the dot grid.
    if (d_px < 0.0) {
        let g = fract(world / dot_spacing) - 0.5;
        let r = 0.14; // dot radius in spacing units
        let dd = length(g);
        let a = 1.0 - smoothstep(r - 0.06, r + 0.06, dd);
        // Dots composite over the floor fill (both opaque-ish).
        return mix(floor_fill, dot_color, a * dot_color.a);
    }

    // Outside the wall band: fully transparent.
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
