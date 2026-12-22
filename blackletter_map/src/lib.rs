//! `blackletter_map` — the headless map compiler (VTT plan §3.3 tier
//! 1 + Phase 1): CSG floor carving, SDF baking, tile metadata, and
//! universal map-file I/O.
//!
//! Everything here is pure Rust with no rendering deps; the Bevy
//! draft mode (`blackletter_vtt`) is a thin interactive shell over
//! these types, and the pathfinder consumes the cell maps directly
//! (`blackletter_table::grid` is the shared geometry vocabulary).
//!
//! - `csg`: boolean floor carving (`i_overlay`) — union rooms/
//!   corridors, subtract pillars/alcoves; the outer perimeter *is*
//!   the `.uvtt` wall polyline.
//! - `sdf`: CPU signed-distance-field baking (exact separable EDT)
//!   for the `draft_map.wesl` quad — R16Float semantics, dirty-rect
//!   rebakes.
//! - `tile`: the R8 tile-metadata packing (4 bits `FloorStyle`,
//!   4 bits elevation in 5-ft steps).
//! - `io`: `.uvtt` / `.dd2vtt` / `.df2vtt` import *and export* (all
//!   three are the same JSON contract under different filenames,
//!   per the community standard).
//! - `watabou`: Watabou One Page Dungeon JSON import (rectangular
//!   rooms + doors).

pub mod csg;
pub mod donjon;
pub mod io;
pub mod sdf;
pub mod tile;
pub mod watabou;
