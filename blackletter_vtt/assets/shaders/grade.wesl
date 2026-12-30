//! Imported-map grading (plan §3.3, v2 fold): per-scene 3-mode
//! toggle over the backdrop texture, source files untouched.

import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

struct BackdropMaterial {
    mode: u32,
    ramp: array<vec4<f32>, 3>,
};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniform 2 (mode), uniform 3 (ramp).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var map_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var map_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> mode_only: u32;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> ramp: array<vec4<f32>, 3>;

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let src = textureSample(map_texture, map_sampler, in.uv);
    if (mode_only == 0u) {
        return src; // Original
    }
    if (mode_only == 1u) {
        // Tactical Mute: ~22% desaturation + highlight compression.
        let l = luminance(src.rgb);
        var muted = mix(vec3<f32>(l), src.rgb, 0.78);
        // Compress highlights toward mid so tokens/AoEs pop.
        muted = mix(muted, vec3<f32>(min(l, 0.72)), 0.35);
        return vec4<f32>(muted, src.a);
    }
    // Ink Plate: luminance -> palette ramp (bg -> room_fill -> text).
    let l = clamp(luminance(src.rgb), 0.0, 1.0);
    let dark = ramp[0].rgb;
    let mid = ramp[1].rgb;
    let light = ramp[2].rgb;
    var out = mix(dark, mid, smoothstep(0.0, 0.5, l));
    out = mix(out, light, smoothstep(0.5, 1.0, l));
    return vec4<f32>(out, src.a);
}
