//! DM cockpit fog treatment (plan §3.3, the DM quad): unexplored
//! cells get a translucent `fog_dm_scrim` veil (the DM can read the
//! map under it), explored cells a lighter veil, and the
//! explored/unexplored boundary gets the 1px `accent` survey
//! contour — the shape of what has been surveyed, even under the
//! veil.

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniform 2 (unexplored_alpha), uniform 3
// (explored_alpha), uniform 4 (scrim_color), uniform 5 (accent),
// uniform 6 (contour_texels).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var fog_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> unexplored_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> explored_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> scrim_color: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> accent: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> contour_texels: f32;

// Texel bands: 0 unexplored, ~0.5 explored, 1.0 in view.
fn is_unexplored(v: f32) -> bool {
    return v < 0.25;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(fog_texture));
    let ts = 1.0 / size; // one texel in uv space
    // Bevy's Rectangle mesh puts uv.y=0 at the quad's TOP edge,
    // while the fog texture's row 0 is the map's BOTTOM (origin.y):
    // flip v once, then sample consistently.
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let here = textureSample(fog_texture, fog_sampler, uv).r;

    // Position within the current texel, [0,1) per axis.
    let texel = uv * size;
    let frac = texel - floor(texel);

    // The contour hugs the explored side of the boundary: for each
    // side whose neighbor is unexplored, paint `contour_texels` of
    // this texel's edge with the accent.
    let left = textureSample(fog_texture, fog_sampler, uv - vec2<f32>(ts.x, 0.0)).r;
    let right = textureSample(fog_texture, fog_sampler, uv + vec2<f32>(ts.x, 0.0)).r;
    let down = textureSample(fog_texture, fog_sampler, uv - vec2<f32>(0.0, ts.y)).r;
    let up = textureSample(fog_texture, fog_sampler, uv + vec2<f32>(0.0, ts.y)).r;

    if (!is_unexplored(here)) {
        var on_contour = false;
        if (is_unexplored(left) && frac.x < contour_texels) { on_contour = true; }
        if (is_unexplored(right) && (1.0 - frac.x) < contour_texels) { on_contour = true; }
        if (is_unexplored(down) && frac.y < contour_texels) { on_contour = true; }
        if (is_unexplored(up) && (1.0 - frac.y) < contour_texels) { on_contour = true; }
        if (on_contour) {
            return vec4<f32>(accent, 1.0);
        }
        if (here < 0.75) {
            // Explored, not in view: light veil.
            return vec4<f32>(scrim_color, explored_alpha);
        }
        // In view: clear.
        return vec4<f32>(scrim_color, 0.0);
    }

    // Unexplored: translucent scrim — the DM reads the map beneath.
    return vec4<f32>(scrim_color, unexplored_alpha);
}
