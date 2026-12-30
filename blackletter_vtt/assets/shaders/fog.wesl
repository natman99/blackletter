//! Player/table fog veil (plan §3.3, the player quad; Typeset
//! Ledger pass). The fog texture is one texel per grid cell with
//! three states: 0 = unexplored, 128 = explored, 255 = in view.
//! Sampled nearest so cell bands stay exact; every BOUNDARY is then
//! re-drawn in screen space: a tight 2-3px alpha transition and a
//! 1px contour hairline along the sightline edge, so players see
//! exact cover cutoffs instead of guessing where a blur ends.
//!
//! Cartographic states (drafting-table vocabulary, zero volumetrics):
//! - Unexplored: solid `fog` void with an ultra-faint (4%) world-
//!   space dot grid — blank vellum/charcoal stock, not an
//!   unrendered screen.
//! - Explored shroud: a low-alpha charcoal wash (the overlay
//!   approximation of the Ink Plate desaturation: the veil sits
//!   over the map, so it cannot re-grade the pixels under it — a
//!   flat wash at shroud alpha reads the same) plus 45-degree
//!   architectural hatching: crisp 1px `border`-colored ink lines
//!   at ~18% alpha, world-anchored with zoom-octave fading so they
//!   never swim on pan or moire on zoom-out. "Mapped, not currently
//!   observed."
//! - In view: clear.

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniform 2 (explored_alpha), uniform 3 (fog_color),
// uniform 4 (hatch_color), uniform 5 (contour_color),
// uniform 6 (quad_rect: x0, y0, w, h in world px).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var fog_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> explored_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> fog_color: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> hatch_color: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> contour_color: vec3<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> quad_rect: vec4<f32>;

// World-space hatch spacing (px) and the screen-space line weight.
const HATCH_SPACING: f32 = 9.0;
const HATCH_ALPHA: f32 = 0.18;
// The sightline edge: a 1px hairline inside a 2.5px alpha ramp.
const EDGE_RAMP_PX: f32 = 2.5;

// Anti-aliased world-space hatching: lines live in world space so
// they stay pinned to the floor on pan; fwidth keeps them a crisp
// 1px at any zoom; the density fade crossfades to the half-frequency
// octave before lines get denser than ~2.5px apart (no moire).
fn world_hatch(world_pos: vec2<f32>, angle_rad: f32, spacing_world: f32) -> f32 {
    let dir = vec2<f32>(cos(angle_rad), sin(angle_rad));
    let p = dot(world_pos, dir) / spacing_world;
    let fw = max(fwidth(p), 1e-5); // cycles per screen pixel
    let dist_px = abs(fract(p) - 0.5) / fw;
    let density_fade = smoothstep(0.45, 0.2, fw);
    let line = 1.0 - smoothstep(0.0, 1.0, dist_px);
    return line * density_fade;
}

// Two-octave hatch: the base spacing, crossfaded to spacing*2 as
// the base octave fades out.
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
    // Bevy's Rectangle mesh puts uv.y=0 at the quad's TOP edge,
    // while the fog texture's row 0 is the map's BOTTOM (origin.y):
    // flip v so rows land where they belong.
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let size = vec2<f32>(textureDimensions(fog_texture));
    let ts = 1.0 / size; // one texel in uv space
    // R8Unorm bands; nearest sampling keeps bands exact.
    let here = textureSample(fog_texture, fog_sampler, uv).r;
    let here_band = band(here);

    // World position of this fragment (for the world-anchored
    // patterns) and position within the current texel.
    let world = vec2<f32>(
        quad_rect.x + uv.x * quad_rect.z,
        quad_rect.y + uv.y * quad_rect.w,
    );
    let texel = uv * size;
    let frac = texel - floor(texel);
    // Screen px per texel (the cell's on-screen size): fwidth of the
    // texel coordinate converts texel distances to px.
    let px_per_texel = 1.0 / max(fwidth(texel).x, 1e-6);
    // Below ~4 screen px per cell the per-cell contour would paint
    // the whole shroud: fade the edge treatment out with zoom.
    let edge_gate = smoothstep(2.0, 4.0, px_per_texel);

    // Signed distance (px) to the nearest texel edge whose neighbor
    // is in a DIFFERENT band: positive inside this texel. This is
    // the screen-space handle for the tight edge transition and the
    // contour hairline — no soft feathering, no blur.
    let left = band(textureSample(fog_texture, fog_sampler, uv - vec2<f32>(ts.x, 0.0)).r);
    let right = band(textureSample(fog_texture, fog_sampler, uv + vec2<f32>(ts.x, 0.0)).r);
    let down = band(textureSample(fog_texture, fog_sampler, uv - vec2<f32>(0.0, ts.y)).r);
    let up = band(textureSample(fog_texture, fog_sampler, uv + vec2<f32>(0.0, ts.y)).r);
    var edge_px = 1e9;
    if (left != here_band) { edge_px = min(edge_px, frac.x * px_per_texel); }
    if (right != here_band) { edge_px = min(edge_px, (1.0 - frac.x) * px_per_texel); }
    if (down != here_band) { edge_px = min(edge_px, frac.y * px_per_texel); }
    if (up != here_band) { edge_px = min(edge_px, (1.0 - frac.y) * px_per_texel); }

    if (here_band == 2.0) {
        // In view: clear, with the 1px contour hairline hugging the
        // sightline edge (exact cover cutoffs, readable at any zoom).
        let contour = (1.0 - smoothstep(0.5, 1.5, edge_px)) * edge_gate;
        if (contour > 0.0) {
            return vec4<f32>(contour_color, contour);
        }
        return vec4<f32>(fog_color, 0.0);
    }

    if (here_band == 1.0) {
        // Explored shroud: charcoal wash + 45-degree hatch. The
        // wash ramps to clear over EDGE_RAMP_PX at the in-view edge
        // (the tight 2-3px transition replacing soft feathering).
        let toward_view = select(1.0, smoothstep(0.0, EDGE_RAMP_PX, edge_px),
                                 left == 2.0 || right == 2.0 || down == 2.0 || up == 2.0);
        let wash = explored_alpha * toward_view;
        let hatch = hatch_octaves(world, 0.7853981634) * HATCH_ALPHA;
        // The contour hairline also reads from the explored side.
        let contour = 1.0 - smoothstep(0.5, 1.5, edge_px);
        let a = wash + hatch * (1.0 - wash) + contour * (1.0 - wash - hatch);
        let rgb = mix(mix(fog_color, hatch_color, hatch), contour_color, contour);
        return vec4<f32>(rgb, clamp(a, 0.0, 1.0));
    }

    // Unexplored: opaque void with the faint drafting-board dot
    // grid (world-anchored, so the void feels like blank stock).
    let g = fract(world / 10.0) - 0.5;
    let dd = length(g);
    let dot_a = (1.0 - smoothstep(0.10, 0.16, dd)) * 0.04;
    return vec4<f32>(fog_color + hatch_color * dot_a, 1.0);
}
