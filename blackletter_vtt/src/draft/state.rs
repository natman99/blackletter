//! Draft-mode state: the brush vocabulary, the CSG carver, and the
//! undo snapshots.

use bevy::prelude::*;

use blackletter_map::csg::FloorCarver;
use blackletter_table::grid::Pos;

/// from the plan's ~8).
pub const SDF_PX_PER_CELL: i32 = 32;
/// Texture extent in cells (square), anchored at cell
/// (TEX_ORIGIN, TEX_ORIGIN). Covers the dev sketch field (-20..20).
pub const TEX_CELLS: i32 = 48;
pub const TEX_ORIGIN: i32 = -24;

/// Laser-cut wall band half-width, world px (the extruded cap:
/// plan §2.2's 4-6px architectural cap).
pub(super) const WALL_HALF_PX: f32 = 5.0;
/// The bevel face's strip width inside the band, world px.
pub(super) const BEVEL_HALF_PX: f32 = 2.0;
/// Dot-grid spacing inside floor, world px (half a cell).
pub(super) const DOT_SPACING_PX: f32 = 10.0;

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brush {
    /// Drag a rectangle of floor (`r`).
    Room,
    /// Drag a corridor of fixed width (`c`).
    Corridor,
    /// Click points, close with Enter/right-click (`p`).
    Polygon,
    /// Single door cell: floor + portal marker (`d`).
    Door,
    /// Paint elevation (`e`): drag raises the span one 5-ft level,
    /// Alt-drag lowers. Levels fold into `Cell.z` (relative-Δz A*
    /// cost, cliff/gap routing) and render as cardstock surface
    /// steps with hairline drop-off hachures.
    Elevate,
    /// Paint difficult-terrain zones (`z`): drag paints, Alt-drag
    /// erases. Zones fold into `Cell::difficult` (A* cost x2) and
    /// export in the uvtt extension block.
    Zone,
}

/// Portal kinds (`d` + `Tab` cycles): the plan's Portal Snap set.
/// All punch a floor cell; the kind drives the marker glyph and the
/// exported uvtt door object (window/portcullis are walls that
/// pass light but not movement in Foundry; secret hides from
/// players; archway is an open gap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoorKind {
    #[default]
    Door,
    Double,
    Window,
    Portcullis,
    Secret,
    Archway,
}

impl DoorKind {
    const ALL: [DoorKind; 6] = [
        DoorKind::Door,
        DoorKind::Double,
        DoorKind::Window,
        DoorKind::Portcullis,
        DoorKind::Secret,
        DoorKind::Archway,
    ];
    #[must_use]
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|k| *k == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            DoorKind::Door => "door",
            DoorKind::Double => "double",
            DoorKind::Window => "window",
            DoorKind::Portcullis => "portcullis",
            DoorKind::Secret => "secret",
            DoorKind::Archway => "archway",
        }
    }
    /// Movement-blocking kinds (Foundry semantics): windows and
    /// portcullises stop tokens but not sight; a secret door is
    /// passable but hidden; archways are open.
    #[must_use]
    pub fn blocks_movement(self) -> bool {
        matches!(self, DoorKind::Window | DoorKind::Portcullis)
    }
}

/// A committed portal: cell + kind (exported as a uvtt door).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Portal {
    pub cell: Pos,
    pub kind: DoorKind,
}

/// An in-progress drag (start cell, subtract flag from Alt).
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    pub start: Pos,
    pub subtract: bool,
}

#[derive(Resource)]
pub struct DraftState {
    pub carver: FloorCarver,
    pub brush: Brush,
    /// Corridor width in cells (`[`/`]`).
    pub width_cells: i32,
    pub drag: Option<Drag>,
    /// Committed polygon vertices (cell coords) while `p` is active.
    pub poly: Vec<Pos>,
    /// Painted difficult-terrain zone cells (`z` brush). Folded
    /// into TableMap as Cell::difficult; exported in the uvtt
    /// extension block. Undo/redo snapshots cover these too.
    pub zones: Vec<Pos>,
    /// Painted elevation levels (`e` brush): cell -> 5-ft levels
    /// above the table plane. Only non-zero levels are stored;
    /// Alt-drag lowers (a level below 0 is a pit — negative
    /// `Cell.z`, and A* charges climbing out of it). Folded into
    /// `TableMap.cells`.
    pub elev: std::collections::HashMap<Pos, i16>,
    /// Current portal kind (`d` + `Tab` cycles).
    pub door_kind: DoorKind,
    /// Last eyedropper result (`i`), shown in the pill until the
    /// next brush change or pick.
    pub pick_note: Option<&'static str>,
    /// Committed portals (cell + kind): gold markers on the canvas,
    /// exported as uvtt door objects.
    pub portals: Vec<Portal>,
    pub hover: Option<Pos>,
    /// Snapshots for `u` (draft-local undo; the actor's `u` is
    /// Table-mode only).
    pub(super) undo: Vec<DraftSnapshot>,
    /// Snapshots for `y` (redo; cleared by any new commit).
    pub(super) redo: Vec<DraftSnapshot>,
    /// Bounds folded into `TableMap.cells` on the last commit — the
    /// next fold resets these first so undo removes its walls.
    pub(super) last_bounds: Option<(i32, i32, i32, i32)>,
    /// Zone cells folded on the last commit (reset before re-fold,
    /// so undoing a zone paint clears the difficult flag).
    pub(super) last_zones: Vec<Pos>,
    /// Elevation cells folded on the last commit (reset before
    /// re-fold, so undoing a raise clears the level).
    pub(super) last_elev: Vec<Pos>,
    /// Bounds baked into the SDF texture — the next bake dirties the
    /// union so undo re-bakes the area it removed.
    pub(super) baked_bounds: Option<(i32, i32, i32, i32)>,
    pub dirty: bool,
}

impl Default for DraftState {
    fn default() -> Self {
        Self {
            carver: FloorCarver::empty(),
            brush: Brush::Room,
            width_cells: 1,
            drag: None,
            poly: Vec::new(),
            zones: Vec::new(),
            elev: std::collections::HashMap::new(),
            door_kind: DoorKind::default(),
            pick_note: None,
            portals: Vec::new(),
            hover: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_bounds: None,
            last_zones: Vec::new(),
            last_elev: Vec::new(),
            baked_bounds: None,
            dirty: false,
        }
    }
}

/// One undo/redo snapshot of every mutable draft layer.
#[derive(Clone)]
pub(super) struct DraftSnapshot {
    pub(super) carver: FloorCarver,
    pub(super) zones: Vec<Pos>,
    pub(super) elev: std::collections::HashMap<Pos, i16>,
    pub(super) portals: Vec<Portal>,
}

impl DraftState {
    pub(super) fn snapshot(&self) -> DraftSnapshot {
        DraftSnapshot {
            carver: self.carver.clone(),
            zones: self.zones.clone(),
            elev: self.elev.clone(),
            portals: self.portals.clone(),
        }
    }

    /// Snapshot before a mutation, then run it. A new commit kills
    /// the redo branch (standard undo/redo semantics). Snapshots
    /// cover the zone and elevation cells too (the `z`/`e` brushes
    /// mutate only those, never the carver).
    pub(super) fn commit(&mut self, f: impl FnOnce(&mut FloorCarver)) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        f(&mut self.carver);
        self.dirty = true;
    }

    /// A zone-only mutation: same snapshot semantics, no carver
    /// touch (so the SDF bake stays clean).
    pub(super) fn commit_zones(&mut self, f: impl FnOnce(&mut Vec<Pos>)) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        f(&mut self.zones);
        self.dirty = true;
    }

    /// An elevation-only mutation: same snapshot semantics, no
    /// carver touch.
    pub(super) fn commit_elev(&mut self, f: impl FnOnce(&mut std::collections::HashMap<Pos, i16>)) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        f(&mut self.elev);
        self.dirty = true;
    }

    /// A portal commit: punch the cell AND record the kind (the
    /// marker + the uvtt door object ride the record).
    pub(super) fn commit_portal(&mut self, p: Portal) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        self.carver.union_rect(
            f64::from(p.cell.0),
            f64::from(p.cell.1),
            f64::from(p.cell.0 + 1),
            f64::from(p.cell.1 + 1),
        );
        if let Some(old) = self.portals.iter_mut().find(|q| q.cell == p.cell) {
            old.kind = p.kind;
        } else {
            self.portals.push(p);
        }
        self.dirty = true;
    }

    pub(super) fn undo_last(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.carver = prev.carver;
            self.zones = prev.zones;
            self.elev = prev.elev;
            self.portals = prev.portals;
            self.dirty = true;
        }
    }

    pub(super) fn redo_last(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.carver = next.carver;
            self.zones = next.zones;
            self.elev = next.elev;
            self.portals = next.portals;
            self.dirty = true;
        }
    }

    /// The inclusive cell rectangle spanned by the active drag
    /// ending at `end`.
    #[must_use]
    pub fn drag_span(&self, end: Pos) -> Option<(i32, i32, i32, i32)> {
        let start = self.drag?.start;
        Some((
            start.0.min(end.0),
            start.1.min(end.1),
            start.0.max(end.0),
            start.1.max(end.1),
        ))
    }
}
