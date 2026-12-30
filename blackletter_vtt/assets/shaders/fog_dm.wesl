//! DM cockpit fog treatment (plan §3.3, the DM quad; Typeset Ledger
//! pass): unexplored cells keep the translucent `fog_dm_scrim` veil
//! (the DM reads the map under it) but gain the same 45-degree
//! drafting hatch at ~25% alpha — no desaturation crush, so staged
//! monsters and traps stay readable while the exact player
//! sightline contour (1px `accent` hairline, screen-space) still
//! shows what the table can and cannot see.

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniform 2 (unexplored_alpha), uniform 3
// (explored_alpha), uniform 4 (scrim_color), uniform 5 (accent),
// uniform 6 (hatch_color), uniform 7 (quad_rect).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var fog_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> unexplored_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> explored_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> scrim_color: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> accent: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> hatch_color: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var<uniform> quad_rect: vec4<f32>;

// World-space hatch spacing (px) and the DM-preview hatch alpha
// (~25%: readable staged content, still unmistakably a shroud).
const HATCH_SPACING: f32 = 9.0;
const DM_HATCH_ALPHA: f32 = 0.25;

// Anti-aliased world-space hatching with zoom-octave fading (same
// building block as the player veil: pinned to the floor on pan,
// crisp 1px, no moire on zoom-out).
fn world_hatch(world_pos: vec2<f32>, angle_rad: f32, spacing_world: f32) -> f32 {
    let dir = vec2<f32>(cos(angle_rad), sin(angle_rad));
    let p = dot(world_pos, dir) / spacing_world;
    let fw = max(fwidth(p), 1e-5);
    let dist_px = abs(fract(p) - 0.5) / fw;
    let density_fade = smoothstep(0.45, 0.2, fw);
    let line = 1.0 - smoothstep(0.0, 1.0, dist_px);
    return line * density_fade;
}

fn hatch_octaves(world_pos: vec2<f32>, angle_rad: f32) -> f32 {
    let p = dot(world_pos, vec2<f32>(cos(angle_rad), sin(angle_rad))) / HATCH_SPACING;
    let fw = max(fwidth(p), 1e-5);
    let w1 = smoothstep(0.45, 0.2, fw);
    let base = world_hatch(world_pos, angle_rad, HATCH_SPACING);
    let half = world_hatch(world_pos, angle_rad, HATCH_SPACING * 2.0);
    return max(base, half * (1.0 - w1));
}

// Texel bands: 0 unexplored, ~0.5 explored, 1.0 in view.
fn band(v: f32) -> f32 {
    if (v < 0.25) { return 0.0; }
    if (v < 0.75) { return 1.0; }
    return 2.0;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let size = vec2<f32>(textureDimensions(fog_texture));
    let ts = 1.0 / size; // one texel in uv space
    let here = textureSample(fog_texture, fog_sampler, uv).r;
    let here_band = band(here);

    let world = vec2<f32>(
        quad_rect.x + uv.x * quad_rect.z,
        quad_rect.y + uv.y * quad_rect.w,
    );
    let texel = uv * size;
    let frac = texel - floor(texel);
    let px_per_texel = 1.0 / max(fwidth(texel).x, 1e-6);
    let edge_gate = smoothstep(2.0, 4.0, px_per_texel);

    let left = band(textureSample(fog_texture, fog_sampler, uv - vec2<f32>(ts.x, 0.0)).r);
    let right = band(textureSample(fog_texture, fog_sampler, uv + vec2<f32>(ts.x, 0.0)).r);
    let down = band(textureSample(fog_texture, fog_sampler, uv - vec2<f32>(0.0, ts.y)).r);
    let up = band(textureSample(fog_texture, fog_sampler, uv + vec2<f32>(0.0, ts.y)).r);

    // Signed screen-px distance to the nearest DIFFERENT-band texel
    // edge: the survey contour (unexplored boundary) and the
    // sightline contour (in-view boundary) both ride this.
    var edge_px = 1e9;
    if (left != here_band) { edge_px = min(edge_px, frac.x * px_per_texel); }
    if (right != here_band) { edge_px = min(edge_px, (1.0 - frac.x) * px_per_texel); }
    if (down != here_band) { edge_px = min(edge_px, frac.y * px_per_texel); }
    if (up != here_band) { edge_px = min(edge_px, (1.0 - frac.y) * px_per_texel); }
    let contour = (1.0 - smoothstep(0.5, 1.5, edge_px)) * edge_gate;

    if (here_band == 2.0) {
        // In view: clear except the sightline contour hairline.
        if (contour > 0.0) {
            return vec4<f32>(accent, contour);
        }
        return vec4<f32>(scrim_color, 0.0);
    }

    // Shrouded (explored or unexplored): the same hatch at ~25%,
    // no desaturation crush — the DM reads staged content under it.
    let hatch = hatch_octaves(world, 0.7853981634) * DM_HATCH_ALPHA;
    let veil = select(explored_alpha, unexplored_alpha, here_band == 0.0);
    // The survey contour hugs the explored side of the
    // unexplored boundary (the shape of what has been mapped).
    var on_survey_edge = false;
    if (here_band == 1.0) {
        on_survey_edge = left == 0.0 || right == 0.0 || down == 0.0 || up == 0.0;
    }
    let survey = select(0.0, contour, on_survey_edge);
    let a = clamp(veil + hatch * (1.0 - veil) + survey * (1.0 - veil - hatch), 0.0, 1.0);
    let rgb = mix(mix(scrim_color, hatch_color, hatch), accent, survey);
    return vec4<f32>(rgb, a);
}
