//! Draft Mode (plan §3.3 tier 1, Phase 2): `InputMode::Draft` —
//! fast architectural drawing over the headless `blackletter_map`
//! carver. The Bevy side is an input shell + one render quad; all
//! geometry lives in `blackletter_map::csg` (tested headless).
//!
//! Keymap (plan): `b` enters Draft from Table, `Esc` exits straight
//! back; `r` Room, `c` Corridor (`[`/`]` width), `p` Polygon (click
//! points, `Enter`/right-click closes, `Backspace` pops), `d` Portal
//! Snap (single door cell), `z` Zone paint, `i` Eyedropper (sample
//! the hover cell: portal kind / zone / floor becomes the brush
//! state; walls and empty cells report in the pill only); `Alt`-drag
//! subtracts (pillars/alcoves); `u` undoes the last carve. 5-ft grid
//! snap is the cell — every brush works in whole cells
//! (freeform/2.5-ft snapping is plan polish and needs sub-cell
//! pointer math).
//!
//! On every commit: the carver re-bakes the SDF over dirty bounds,
//! and the carving folds into `TableMap.cells` — walls land in A*
//! collision immediately (the plan's "Esc exits immediately baking
//! walls into fog, A*, cover" — fog/cover already read the cell
//! map). Undo folds too: cells inside the carving's PREVIOUS bounds
//! that the undo removed reset to open (draft only touches its own
//! bounds; imported walls under a carve are replaced by design).
//!
//! Rendering: ONE `draft_map.wesl` quad (layer 1, DM cockpit only —
//! players see carved walls through the fog/cell model, not the
//! DM's in-progress drafting) sampling the R16Float SDF: laser-cut
//! wall band outside the boundary, accent hairline ON the boundary,
//! dot grid inside floor. Zero `time` uniforms — 0% GPU at rest.
//!
//! SDF resolution: the plan says ~8 px/tile; at 50 px cells that
//! makes the laser-cut hairline blocky, so we bake 32 px/cell
//! (1536² R16Float ≈ 4.5 MB). The texture is fixed-extent (cells
//! -24..24, covering the dev sketch field); carves beyond it warn
//! and clamp.

use bevy::prelude::*;

mod fold;
mod geometry;
mod ghost;
mod material;
mod render;
mod state;

pub use fold::*;
pub use geometry::*;
pub use ghost::*;
pub use material::*;
pub use render::*;
pub use state::*;

/// Owns the draft-map tier: the material plugin, the embedded SDF
/// shader, the draft state resources, and the startup quad spawn
/// (after `load_map` fills the blocked cells the SDF seeds from).
pub struct DraftPlugin;

impl bevy::app::Plugin for DraftPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        register_draft_shader(app);
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<DraftMaterial>::default())
            .add_systems(Startup, spawn_draft_quad.in_set(crate::app::Boot::Draft))
            .init_resource::<DraftState>()
            .init_resource::<DraftChanged>();
    }
}

#[cfg(test)]
mod tests;
