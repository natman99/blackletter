//! Zone rendering (Typeset Ledger): one quad + one SDF pass per
//! live zone. The shape SDF is analytic (circle / box) in world px
//! — negative inside, 0 on the edge — so every zone type renders
//! from the same shader with the same 3-part perimeter:
//!
//! 1. 1px `bg` knock-out casing just outside `d = 0`;
//! 2. 1.5px semantic border right on `d = 0` (dashed angular ring
//!    for moving auras, so a moving aura reads differently from a
//!    static ground zone at a glance);
//! 3. a subtle 0.5px inner margin hairline inset 4px (the
//!    engraved-plate look).
//!
//! Interiors are pattern-coded, not flat fills: `+` stipple for
//! difficult terrain (no color tint), 45-degree hatch over a 10%
//! wash for hazards, crosshatch for arcane control, near-clear for
//! auras. Each zone carries its own hatch angle (rotated by index),
//! so overlapping zones form a crisp crosshatch instead of muddy
//! blended fills. All patterns are world-anchored with zoom-octave
//! fading: pinned to the floor on pan, razor-sharp at any zoom.

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive.
// shape: (kind: 0 circle / 1 box, half_x, half_y, hatch_angle_rad)
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> shape: vec4<f32>;
// Zone center in world px (the quad is centered on the shape).
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> center: vec2<f32>;
// Quad size in world px (shape extent + margin for the casing).
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> quad_size: vec2<f32>;
// 0 stipple, 1 hatch, 2 crosshatch, 3 aura (see grammar.rs).
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> pattern: u32;
// Semantic border color (danger / warning / arcane / aoe_stroke).
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> border: vec4<f32>;
// Flat interior wash color (low alpha applied in-shader).
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> wash: vec3<f32>;
// Stipple ink (the theme's hatch token: monochrome drafting ink).
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> ink: vec3<f32>;
// Knock-out casing (the theme's bg token).
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var<uniform> casing: vec3<f32>;
// (hatch spacing world px, hatch line px, dash count, dash duty)
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var<uniform> params: vec4<f32>;
// Optional cone overlay (the spell-cone preview):
// (half-angle rad, range world px, facing rad, enabled 0/1). The
// apex is the shape center. Composited with max(), never added: a
// cone over a filled zone must not stack to double opacity.
@group(constants::MATERIAL_BIND_GROUP) @binding(9) var<uniform> cone: vec4<f32>;

// Analytic zone SDF in world px (negative inside).
fn sdf(local: vec2<f32>) -> f32 {
    if (shape.x < 0.5) {
        return length(local) - shape.y;
    }
    let e = vec2<f32>(shape.y, shape.z);
    let q = abs(local) - e;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

// Crisp 1px screen-space border + bg knock-out casing from the SDF.
fn sdf_cased_stroke(d: f32, stroke_px: f32, casing_px: f32) -> vec2<f32> {
    let fw = max(fwidth(d), 1e-5);
    let d_px = d / fw;
    let stroke = 1.0 - smoothstep(stroke_px * 0.5 - 0.5, stroke_px * 0.5 + 0.5, abs(d_px));
    let total = stroke_px * 0.5 + casing_px;
    let casing_a = 1.0 - smoothstep(total - 0.5, total + 0.5, abs(d_px));
    return vec2<f32>(stroke, max(casing_a - stroke, 0.0));
}

// Anti-aliased world-space hatching with density fade.
fn world_hatch(world_pos: vec2<f32>, angle_rad: f32, spacing_world: f32) -> f32 {
    let dir = vec2<f32>(cos(angle_rad), sin(angle_rad));
    let p = dot(world_pos, dir) / spacing_world;
    let fw = max(fwidth(p), 1e-5);
    let dist_px = abs(fract(p) - 0.5) / fw;
    let density_fade = smoothstep(0.45, 0.2, fw);
    let line = 1.0 - smoothstep(0.0, 1.0, dist_px);
    return line * density_fade;
}

// Two-octave hatch (base spacing crossfaded to spacing*2 on
// zoom-out) so hazard fills stay sharp without moire.
fn hatch_octaves(world_pos: vec2<f32>, angle_rad: f32) -> f32 {
    let p = dot(world_pos, vec2<f32>(cos(angle_rad), sin(angle_rad))) / params.x;
    let fw = max(fwidth(p), 1e-5);
    let w1 = smoothstep(0.45, 0.2, fw);
    let base = world_hatch(world_pos, angle_rad, params.x);
    let half = world_hatch(world_pos, angle_rad, params.x * 2.0);
    return max(base, half * (1.0 - w1));
}

// Angular dash mask for moving auras (circle shapes only).
fn radial_dash(local_pos: vec2<f32>) -> f32 {
    let angle = atan2(local_pos.y, local_pos.x);
    let t = (angle / 6.2831853 + 0.5) * params.z;
    let fw = max(fwidth(t), 1e-4);
    let f = fract(t);
    return smoothstep(0.0, fw, f) * (1.0 - smoothstep(params.w - fw, params.w, f));
}

// Cone overlay SDF (apex at the shape center, facing cone.z, half
// angle cone.x, range cone.y). Negative inside. The wedge sides use
// the exact distance (ad * r), so the two flanks stay straight and
// the arc stays round at any zoom.
fn cone_sdf(local: vec2<f32>) -> f32 {
    let r = length(local);
    let a = atan2(local.y, local.x) - cone.z;
    let wrapped = atan2(sin(a), cos(a)); // -pi..pi
    let ad = abs(wrapped) - cone.x; // >0 outside the wedge sides
    return max(r - cone.y, ad * max(r, 1.0));
}

// Monochrome `+` stipple (difficult terrain / rubble): drafting
// plus-marks on a world grid, faded out when cells shrink below a
// few screen px.
fn stipple(world_pos: vec2<f32>) -> f32 {
    let s = 10.0;
    let cell_px = s / max(fwidth(world_pos).x, 1e-5);
    let fade = smoothstep(2.0, 4.0, cell_px);
    let p = world_pos - floor(world_pos / s) * s - vec2<f32>(s * 0.5, s * 0.5);
    let arm = s * 0.22;
    let hx = (1.0 - smoothstep(arm - 0.5, arm + 0.5, abs(p.x)))
           * (1.0 - smoothstep(0.5, 1.5, abs(p.y)));
    let hy = (1.0 - smoothstep(arm - 0.5, arm + 0.5, abs(p.y)))
           * (1.0 - smoothstep(0.5, 1.5, abs(p.x)));
    return max(hx, hy) * fade;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // uv -> local world offset from the shape center (uv.y flipped:
    // the Rectangle mesh puts uv.y=0 at the quad's TOP edge).
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let local = (uv - vec2<f32>(0.5, 0.5)) * quad_size;
    let world = center + local;
    let d = sdf(local);

    // Premultiplied accumulation: interior first, then casing,
    // then border, then the margin hairline.
    var rgb = vec3<f32>(0.0);
    var a = 0.0;

    let in_cone = cone.w > 0.5 && cone_sdf(local) < 0.0;

    if (d < 0.0 || in_cone) {
        var fill_rgb = wash;
        var fill_a = 0.0;
        switch (pattern) {
            case 0u: { // difficult terrain: monochrome + stipple, no tint
                fill_rgb = ink;
                fill_a = stipple(world) * 0.22;
            }
            case 1u: { // hazard: 45-degree hatch over a 10% wash
                fill_a = hatch_octaves(world, shape.w) * 0.25 + 0.10;
            }
            case 2u: { // arcane control: crosshatch over a faint wash
                let x = max(hatch_octaves(world, shape.w),
                            hatch_octaves(world, shape.w + 1.5707963268));
                fill_a = x * 0.18 + 0.06;
            }
            default: { // aura: near-clear so tokens inside stay legible
                fill_a = 0.05;
            }
        }
        // The cone overlay shares the zone's hatch rhythm and is
        // composited with max(), never added: where the cone lies
        // over an already-filled zone the two coverages are the same
        // ink at the same strength, so the overlap reads as ONE
        // hatched area (20% over 20% stays 20%, not 40%).
        if (in_cone) {
            let cone_a = hatch_octaves(world, shape.w) * 0.25 + 0.10;
            if (cone_a > fill_a) {
                fill_a = cone_a;
                fill_rgb = border.rgb;
            }
        }
        rgb = fill_rgb * fill_a;
        a = fill_a;
    }

    // 3-part perimeter. Auras get the dashed angular ring. The zone
    // edge and the cone edge are unioned by max() before compositing
    // (never two separate over-blends): where the cone's flank
    // crosses the zone's rim, one line draws, not two stacked.
    var sc = sdf_cased_stroke(d, 1.5, 1.0);
    if (pattern == 3u && shape.x < 0.5) {
        sc.x = sc.x * radial_dash(local);
    }
    if (cone.w > 0.5) {
        let cs = sdf_cased_stroke(cone_sdf(local), 1.5, 1.0);
        sc = max(sc, cs);
    }
    // Casing (bg knock-out) first, then the semantic border.
    let ca = sc.y;
    rgb = rgb * (1.0 - ca) + casing * ca;
    a = a * (1.0 - ca) + ca;
    let sa = sc.x;
    rgb = rgb * (1.0 - sa) + border.rgb * border.a * sa;
    a = a * (1.0 - sa) + border.a * sa;

    // Inner margin hairline inset 4px (0.5px, engraved-plate look).
    let fw = max(fwidth(d), 1e-5);
    let d_px = d / fw;
    let margin = (1.0 - smoothstep(0.0, 1.0, abs(d_px + 4.0 / fw))) * 0.3 * border.a;
    rgb = rgb * (1.0 - margin) + border.rgb * border.a * margin;
    a = a * (1.0 - margin) + margin;

    if (a <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return vec4<f32>(rgb / a, a);
}
