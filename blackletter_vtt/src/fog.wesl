//! Player/table fog veil (plan §3.3, the player quad). The fog
//! texture is one texel per grid cell with three states:
//! 0 = unexplored (opaque void), 128 = explored (light mist),
//! 255 = in the DM's current view (clear). Sampled nearest so cell
//! edges stay crisp.

import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};

// Bind indices match the Rust AsBindGroup derive: texture 0,
// sampler 1, uniform 2 (explored_alpha), uniform 3 (fog_color).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var fog_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> explored_alpha: f32;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> fog_color: vec3<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Bevy's Rectangle mesh puts uv.y=0 at the quad's TOP edge,
    // while the fog texture's row 0 is the map's BOTTOM (origin.y):
    // flip v so rows land where they belong.
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    // R8Unorm: 0 -> 0.0, 128 -> ~0.5, 255 -> 1.0. Band on the raw
    // value; nearest sampling keeps bands exact inside a texel.
    let fogged = textureSample(fog_texture, fog_sampler, uv).r;
    if (fogged < 0.25) {
        // Unexplored: opaque void. Players never see the shape of
        // what they have not surveyed.
        return vec4<f32>(fog_color, 1.0);
    }
    if (fogged < 0.75) {
        // Explored: remembered terrain under a light mist.
        return vec4<f32>(fog_color, explored_alpha);
    }
    // In view: clear.
    return vec4<f32>(fog_color, 0.0);
}
