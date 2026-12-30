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

use bevy::asset::{Asset, AssetPath, RenderAssetUsages, embedded_path};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

use blackletter_map::csg::FloorCarver;
use blackletter_map::sdf::{self as mapsdf, SdfBaker};
use blackletter_table::grid::Pos;

use crate::chrome::TableCameras;
use crate::input::InputMode;
use crate::mapload::TableMap;
use crate::mirror::CELL_PX;
use crate::theme;

/// SDF texels per grid cell (see module docs for the deviation
/// from the plan's ~8).
pub const SDF_PX_PER_CELL: i32 = 32;
/// Texture extent in cells (square), anchored at cell
/// (TEX_ORIGIN, TEX_ORIGIN). Covers the dev sketch field (-20..20).
pub const TEX_CELLS: i32 = 48;
pub const TEX_ORIGIN: i32 = -24;

/// Laser-cut wall band half-width, world px (the extruded cap:
/// plan §2.2's 4-6px architectural cap).
const WALL_HALF_PX: f32 = 5.0;
/// The bevel face's strip width inside the band, world px.
const BEVEL_HALF_PX: f32 = 2.0;
/// Dot-grid spacing inside floor, world px (half a cell).
const DOT_SPACING_PX: f32 = 10.0;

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
    undo: Vec<DraftSnapshot>,
    /// Snapshots for `y` (redo; cleared by any new commit).
    redo: Vec<DraftSnapshot>,
    /// Bounds folded into `TableMap.cells` on the last commit — the
    /// next fold resets these first so undo removes its walls.
    last_bounds: Option<(i32, i32, i32, i32)>,
    /// Zone cells folded on the last commit (reset before re-fold,
    /// so undoing a zone paint clears the difficult flag).
    last_zones: Vec<Pos>,
    /// Elevation cells folded on the last commit (reset before
    /// re-fold, so undoing a raise clears the level).
    last_elev: Vec<Pos>,
    /// Bounds baked into the SDF texture — the next bake dirties the
    /// union so undo re-bakes the area it removed.
    baked_bounds: Option<(i32, i32, i32, i32)>,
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
struct DraftSnapshot {
    carver: FloorCarver,
    zones: Vec<Pos>,
    elev: std::collections::HashMap<Pos, i16>,
    portals: Vec<Portal>,
}

impl DraftState {
    fn snapshot(&self) -> DraftSnapshot {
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
    fn commit(&mut self, f: impl FnOnce(&mut FloorCarver)) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        f(&mut self.carver);
        self.dirty = true;
    }

    /// A zone-only mutation: same snapshot semantics, no carver
    /// touch (so the SDF bake stays clean).
    fn commit_zones(&mut self, f: impl FnOnce(&mut Vec<Pos>)) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        f(&mut self.zones);
        self.dirty = true;
    }

    /// An elevation-only mutation: same snapshot semantics, no
    /// carver touch.
    fn commit_elev(&mut self, f: impl FnOnce(&mut std::collections::HashMap<Pos, i16>)) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        f(&mut self.elev);
        self.dirty = true;
    }

    /// A portal commit: punch the cell AND record the kind (the
    /// marker + the uvtt door object ride the record).
    fn commit_portal(&mut self, p: Portal) {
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

    fn undo_last(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.carver = prev.carver;
            self.zones = prev.zones;
            self.elev = prev.elev;
            self.portals = prev.portals;
            self.dirty = true;
        }
    }

    fn redo_last(&mut self) {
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

/// Cells spanned by an inclusive corner-to-corner rectangle.
#[must_use]
pub fn rect_cells(a: Pos, b: Pos) -> Vec<Pos> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| Pos(x, y)))
        .collect()
}

/// Corridor cells: the dominant-axis span, `width` cells thick,
/// centered on the start cell's row/column.
#[must_use]
pub fn corridor_cells(start: Pos, end: Pos, width: i32) -> Vec<Pos> {
    let width = width.max(1);
    let dx = (end.0 - start.0).abs();
    let dy = (end.1 - start.1).abs();
    if dx >= dy {
        let (x0, x1) = (start.0.min(end.0), start.0.max(end.0));
        let y0 = start.1 - width / 2;
        (y0..y0 + width)
            .flat_map(|y| (x0..=x1).map(move |x| Pos(x, y)))
            .collect()
    } else {
        let (y0, y1) = (start.1.min(end.1), start.1.max(end.1));
        let x0 = start.0 - width / 2;
        (y0..=y1)
            .flat_map(|y| (x0..x0 + width).map(move |x| Pos(x, y)))
            .collect()
    }
}

/// What the eyedropper (`i`) reads at a cell. Pure (draft state +
/// folded grid in, decision out) so the priority order is testable
/// without a window. Priority: portal > zone > carved floor >
/// imported wall > empty — a portal cell is also carved floor, and a
/// zone may sit on floor, so the most specific reading wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// A committed portal of this kind: adopt Door + the kind.
    Portal(DoorKind),
    /// Painted difficult terrain: adopt Zone.
    Zone,
    /// Carved floor: adopt Room.
    Floor,
    /// Blocked cell (imported wall or the carving's wall ring):
    /// no brush reproduces a wall directly (walls are the carve
    /// perimeter) — keep the current brush, report only.
    Wall,
    /// Nothing there: keep the current brush, report only.
    Empty,
}

impl Pick {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Pick::Portal(k) => k.label(),
            Pick::Zone => "zone",
            Pick::Floor => "floor",
            Pick::Wall => "wall",
            Pick::Empty => "empty",
        }
    }
}

#[must_use]
pub fn sample_cell(cell: Pos, draft: &DraftState, map: &TableMap) -> Pick {
    if let Some(p) = draft.portals.iter().find(|p| p.cell == cell) {
        return Pick::Portal(p.kind);
    }
    if draft.zones.contains(&cell) {
        return Pick::Zone;
    }
    if draft
        .carver
        .covers(f64::from(cell.0) + 0.5, f64::from(cell.1) + 0.5)
    {
        return Pick::Floor;
    }
    if map.cells.get(&cell).is_some_and(|c| c.blocked) {
        return Pick::Wall;
    }
    Pick::Empty
}

/// The provisional polygon (vertices + hover, closed) filled to
/// cells.
///
/// Vertices are the CLICKED CELLS; the polygon runs through their
/// centers, and a cell is filled iff its center is inside OR on the
/// boundary. So clicking the four corners of a 5×5 area fills all 25
/// cells — the boundary cells count, which is what "click corners,
/// the middle fills" means. The commit carves exactly these cells
/// (as unit rects), so preview == commit by construction.
#[must_use]
pub fn poly_fill_cells(poly: &[Pos], hover: Pos) -> Vec<Pos> {
    match poly.len() {
        // One vertex: nothing encloses yet — show the clicked cell
        // and the hover cell (the old code returned an empty ghost,
        // which read as "the brush does nothing until the 2nd click").
        0 => Vec::new(),
        1 => vec![poly[0], hover],
        // Two or more vertices + hover close to a fillable polygon.
        _ => {
            let mut verts: Vec<Pos> = poly.iter().copied().collect();
            // Hover equal to the last vertex (pointer parked on it):
            // a duplicate vertex makes a zero-length edge.
            if verts.last() != Some(&hover) {
                verts.push(hover);
            }
            fill_cells(&verts)
        }
    }
}

/// Rasterize: cells whose centers are inside-or-on the polygon
/// through the clicked cells' centers.
fn fill_cells(verts: &[Pos]) -> Vec<Pos> {
    // Contour through cell CENTERS (integer cell + 0.5).
    let contour: Vec<[f64; 2]> = verts
        .iter()
        .map(|p| [f64::from(p.0) + 0.5, f64::from(p.1) + 0.5])
        .collect();
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for p in verts {
        x0 = x0.min(p.0);
        y0 = y0.min(p.1);
        x1 = x1.max(p.0);
        y1 = y1.max(p.1);
    }
    let mut out = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            if winding_inside(&contour, cx, cy) || on_boundary(&contour, cx, cy) {
                out.push(Pos(x, y));
            }
        }
    }
    out
}

/// Point-on-segment test (epsilon-tolerant): a cell center lying
/// exactly on a polygon edge counts as inside, so the clicked
/// boundary cells fill. Without this the half-open winding rule
/// drops some boundary cells and keeps others — the asymmetric
/// "it filled half the ring" bug.
fn on_boundary(contour: &[[f64; 2]], x: f64, y: f64) -> bool {
    let n = contour.len();
    for i in 0..n {
        let [ax, ay] = contour[i];
        let [bx, by] = contour[(i + 1) % n];
        let cross = (bx - ax) * (y - ay) - (x - ax) * (by - ay);
        if cross.abs() > 1e-9 {
            continue;
        }
        let dot = (x - ax) * (bx - ax) + (y - ay) * (by - ay);
        let len2 = (bx - ax) * (bx - ax) + (by - ay) * (by - ay);
        if dot >= -1e-9 && dot <= len2 + 1e-9 {
            return true;
        }
    }
    false
}

/// Winding-number point-in-polygon (nonzero rule), closed contour.
fn winding_inside(contour: &[[f64; 2]], x: f64, y: f64) -> bool {
    let mut w = 0i32;
    let n = contour.len();
    for i in 0..n {
        let [x0, y0] = contour[i];
        let [x1, y1] = contour[(i + 1) % n];
        if y0 <= y {
            if y1 > y && left_of(&[x0, y0], &[x1, y1], x, y) > 0.0 {
                w += 1;
            }
        } else if y1 <= y && left_of(&[x0, y0], &[x1, y1], x, y) < 0.0 {
            w -= 1;
        }
    }
    w != 0
}

fn left_of(a: &[f64; 2], b: &[f64; 2], x: f64, y: f64) -> f64 {
    (b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])
}

// ---- input ----

/// Draft-mode input: brush keys, drags, polygon clicks, undo, Esc.
pub fn draft_input(
    mut mode: ResMut<InputMode>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Single<&Window, With<bevy::window::PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    mut draft: ResMut<DraftState>,
    mut map: ResMut<TableMap>,
    mut changed: ResMut<DraftChanged>,
    // The ? cheat sheet owns Escape with top priority: while it is
    // open, Esc closes the help instead of leaving Draft.
    cheat: Res<crate::chrome::CheatSheet>,
) {
    if *mode != InputMode::Draft {
        return;
    }
    let size = windows.size();
    // Chrome bands (top bar, rails, tray) sit over the table: a
    // click on a tray brush button must not also punch a brush at
    // the cell under the tray. Same geometric guard as Table mode.
    let over_chrome = windows.cursor_position().is_some_and(|c| {
        c.y < crate::chrome::TOP_BAR_PX + crate::chrome::RAIL_PX
            || c.y > size.y - crate::chrome::TRAY_PX
            || c.x < crate::chrome::INIT_RAIL_PX + crate::chrome::LEFT_RAIL_PX
    });
    let hover_now = windows
        .cursor_position()
        .map(|c| crate::input::window_px_to_cell(c.x, c.y, size.x, size.y, cam.center, cam.zoom));
    if hover_now != draft.hover {
        draft.hover = hover_now;
        changed.0 = true;
    }

    // Brush selection. Every branch sets the change flag: the ghost
    // quads and the brush pill rebuild only when DraftChanged is
    // raised, so switching brushes with a stationary cursor used to
    // leave the pill reading the OLD brush (and the ghost the old
    // shape) until the mouse moved. An explicit brush key also
    // clears the eyedropper note (it describes the last pick, not
    // the current brush).
    if keys.just_pressed(KeyCode::KeyR) {
        draft.brush = Brush::Room;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyC) {
        draft.brush = Brush::Corridor;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyP) {
        draft.brush = Brush::Polygon;
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyD) {
        draft.brush = Brush::Door;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    // Tab cycles the portal kind while the door brush is active
    // (the plan's Portal Snap set).
    if keys.just_pressed(KeyCode::Tab) && draft.brush == Brush::Door {
        draft.door_kind = draft.door_kind.next();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyZ) {
        draft.brush = Brush::Zone;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        draft.brush = Brush::Elevate;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    // `i` Eyedropper (plan §3.3): sample the hover cell and adopt
    // what's there as brush state (portal kind, zone, or room).
    // Walls/empty report only — no brush paints a wall directly
    // (walls are the carve perimeter). `i` is the Table-mode
    // inspector toggle; Draft mode claims it here first (the mode
    // gate above returns early outside Draft).
    if keys.just_pressed(KeyCode::KeyI) {
        if let Some(hover) = draft.hover {
            let pick = sample_cell(hover, &draft, &map);
            draft.pick_note = Some(pick.label());
            match pick {
                Pick::Portal(kind) => {
                    draft.brush = Brush::Door;
                    draft.door_kind = kind;
                }
                Pick::Zone => draft.brush = Brush::Zone,
                Pick::Floor => draft.brush = Brush::Room,
                Pick::Wall | Pick::Empty => {}
            }
            draft.poly.clear();
            changed.0 = true;
        }
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        draft.width_cells = (draft.width_cells - 1).max(1);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        draft.width_cells = (draft.width_cells + 1).min(6);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyU) {
        draft.undo_last();
        fold_into_table(&mut map, &mut draft);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyY) {
        draft.redo_last();
        fold_into_table(&mut map, &mut draft);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::Escape) && !cheat.0 {
        *mode = InputMode::Table;
        draft.drag = None;
        draft.poly.clear();
        // Consume so Esc does not also hit other handlers.
        keys.reset(KeyCode::Escape);
        return;
    }

    let Some(hover) = draft.hover else { return };
    if over_chrome {
        // A press that started over chrome never starts a brush
        // drag; an in-flight drag ending over chrome commits at its
        // last table cell (hover still tracks the grid).
        return;
    }
    let subtract = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    match draft.brush {
        Brush::Zone => {
            // Drag a rectangle of difficult terrain; Alt-drag
            // erases. Zones never touch the carver (no SDF bake).
            if buttons.just_pressed(MouseButton::Left) {
                draft.drag = Some(Drag {
                    start: hover,
                    subtract,
                });
            } else if draft.drag.is_some() && buttons.just_released(MouseButton::Left) {
                let drag_state = draft.drag.take().expect("checked above");
                let cells = rect_cells(drag_state.start, hover);
                draft.commit_zones(|z| {
                    if drag_state.subtract {
                        z.retain(|p| !cells.contains(p));
                    } else {
                        for p in cells {
                            if !z.contains(&p) {
                                z.push(p);
                            }
                        }
                    }
                });
                fold_into_table(&mut map, &mut draft);
                changed.0 = true;
            }
        }
        Brush::Elevate => {
            if buttons.just_pressed(MouseButton::Left) {
                draft.drag = Some(Drag {
                    start: hover,
                    subtract,
                });
            } else if draft.drag.is_some() && buttons.just_released(MouseButton::Left) {
                let drag_state = draft.drag.take().expect("checked above");
                let cells = rect_cells(drag_state.start, hover);
                // Alt-drag lowers one level; plain drag raises. A
                // level that returns to 0 is removed (the cell is
                // back on the table plane, not stored at z=0).
                let delta: i16 = if drag_state.subtract { -1 } else { 1 };
                draft.commit_elev(move |e| {
                    for p in cells {
                        let nz = *e.get(&p).unwrap_or(&0) + delta;
                        if nz == 0 {
                            e.remove(&p);
                        } else {
                            e.insert(p, nz);
                        }
                    }
                });
                fold_into_table(&mut map, &mut draft);
                changed.0 = true;
            }
        }
        Brush::Room | Brush::Corridor | Brush::Door => {
            if buttons.just_pressed(MouseButton::Left) {
                draft.drag = Some(Drag {
                    start: hover,
                    subtract,
                });
            } else if draft.drag.is_some() && buttons.just_released(MouseButton::Left) {
                let drag_state = draft.drag.take().expect("checked above");
                let start = drag_state.start;
                let sub = drag_state.subtract;
                if draft.brush == Brush::Door {
                    let kind = draft.door_kind;
                    draft.commit_portal(Portal { cell: hover, kind });
                } else {
                    let cells = if draft.brush == Brush::Corridor {
                        corridor_cells(start, hover, draft.width_cells)
                    } else {
                        rect_cells(start, hover)
                    };
                    let (x0, y0, x1, y1) =
                        cells
                            .iter()
                            .fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |acc, p| {
                                (
                                    acc.0.min(p.0),
                                    acc.1.min(p.1),
                                    acc.2.max(p.0),
                                    acc.3.max(p.1),
                                )
                            });
                    draft.commit(move |c| {
                        let (a, b) = (f64::from(x0), f64::from(y0));
                        let (e, f) = (f64::from(x1 + 1), f64::from(y1 + 1));
                        if sub {
                            c.subtract_polygon(&vec![[a, b], [e, b], [e, f], [a, f]]);
                        } else {
                            c.union_rect(a, b, e, f);
                        }
                    });
                }
                fold_into_table(&mut map, &mut draft);
                changed.0 = true;
            }
        }
        Brush::Polygon => {
            if buttons.just_pressed(MouseButton::Left) {
                draft.poly.push(hover);
                changed.0 = true;
            }
            if keys.just_pressed(KeyCode::Enter) || buttons.just_pressed(MouseButton::Right) {
                if draft.poly.len() >= 3 {
                    let cells = std::mem::take(&mut draft.poly);
                    // Rasterize with the ghost's own rule, then
                    // carve those cells as unit rects: preview ==
                    // commit by construction (the polygon is
                    // cell-snapped, so the rect raster IS the
                    // polygon — no continuous/raster boundary drift).
                    let filled = fill_cells(&cells);
                    draft.commit(move |c| {
                        for p in filled {
                            c.union_rect(
                                f64::from(p.0),
                                f64::from(p.1),
                                f64::from(p.0 + 1),
                                f64::from(p.1 + 1),
                            );
                        }
                    });
                    fold_into_table(&mut map, &mut draft);
                } else {
                    draft.poly.clear();
                }
                changed.0 = true;
            }
            if keys.just_pressed(KeyCode::Backspace) {
                draft.poly.pop();
                changed.0 = true;
            }
        }
    }
}

/// Fold the carving into the pathfinder grid: reset the previously
/// folded bounds to open, then write the carving's cells. Draft
/// only touches its own bounds; imported walls inside a carve are
/// replaced by design (the plan: the carving IS the wall).
fn fold_into_table(map: &mut TableMap, draft: &mut DraftState) {
    if let Some((x0, y0, x1, y1)) = draft.last_bounds.take() {
        // Match to_cells' grown scan box (bounds grown one cell).
        for y in y0 - 1..=y1 {
            for x in x0 - 1..=x1 {
                map.cells
                    .insert(Pos(x, y), blackletter_table::grid::Cell::default());
            }
        }
    }
    // Zone cells outside the carver's bounds never get reset by the
    // scan box above: clear the previously folded zones first so
    // undoing a paint (or an erase) lands correctly everywhere.
    for p in draft.last_zones.drain(..) {
        if let Some(c) = map.cells.get_mut(&p) {
            c.difficult = false;
        }
    }
    let cells = draft.carver.to_cells();
    draft.last_bounds = draft.carver.bounds();
    for (p, cell) in cells {
        map.cells.insert(p, cell);
    }
    // Zones ride on top of the carved floor: difficult terrain
    // (A* crossing cost x2, SRD). Painted over walls stays painted
    // (a zone on a blocked cell is inert until the wall moves).
    for p in &draft.zones {
        if let Some(c) = map.cells.get_mut(p) {
            c.difficult = true;
        }
    }
    draft.last_zones = draft.zones.clone();
    // Elevation rides on top of the carved floor too: the level is
    // a property of the cell, and the relative-Δz step cost makes
    // raised spans plateaus and their edges cliffs (A* routes to
    // gaps/stairs on its own). Reset the previously folded cells
    // first so undoing a raise clears the level even outside the
    // carver's scan box.
    for p in draft.last_elev.drain(..) {
        if let Some(c) = map.cells.get_mut(&p) {
            c.z = 0;
        }
    }
    for (&p, &z) in &draft.elev {
        if let Some(c) = map.cells.get_mut(&p) {
            c.z = z;
        }
    }
    draft.last_elev = draft.elev.keys().copied().collect();
    // Portals: the punched cell is open floor for door/double/
    // secret/archway; window and portcullis block movement (they
    // pass light, not tokens — the fog mask keeps them open).
    for q in &draft.portals {
        if let Some(c) = map.cells.get_mut(&q.cell) {
            c.blocked = q.kind.blocks_movement();
        }
    }
}

// ---- render ----

/// The draft quad material: SDF + theme colors. Uniform layout
/// mirrors `draft_map.wesl`.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct DraftMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub sdf: Handle<Image>,
    /// (world px per SDF texel, dot spacing px, wall half px,
    /// bevel strip half px)
    #[uniform(2)]
    pub params: Vec4,
    /// The raised top face of the extruded wall cap.
    #[uniform(3)]
    pub wall_top: Vec4,
    /// The darker bevel face hugging the cut edge.
    #[uniform(4)]
    pub wall_bevel: Vec4,
    /// The 1px hairline cut edge ON the boundary (pale ink).
    #[uniform(5)]
    pub hairline: Vec4,
    /// Floor interior fill (`room_fill`).
    #[uniform(6)]
    pub floor_fill: Vec4,
    /// Dot grid over the floor (`border()` at 40%).
    #[uniform(7)]
    pub dot_color: Vec4,
    /// Quad rect in world px: (x0, y0, w, h) — the shader recovers
    /// world coords from uv for the dot grid.
    #[uniform(8)]
    pub quad_rect: Vec4,
    /// Cell-resolution elevation map (48x48, R8Unorm, z + 64
    /// biased): NEAREST, sampled for the drop-off hachures.
    #[texture(9)]
    #[sampler(10)]
    pub elev: Handle<Image>,
    /// (cell size in world px, uv step per elevation texel,
    /// hachure tick length px, hachure tick spacing px)
    #[uniform(11)]
    pub elev_params: Vec4,
}

impl Material2d for DraftMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("draft_map.wesl"))
            .with_source("embedded")
            .into()
    }
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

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

pub fn register_draft_shader(app: &mut bevy::app::App) {
    bevy::asset::embedded_asset!(app, "draft_map.wesl");
}

/// The live SDF texture + quad (inserted at Startup).
#[derive(Resource)]
pub struct DraftBaker {
    pub baker: SdfBaker,
    pub image: Handle<Image>,
    /// The cell-resolution elevation texture (hachure source).
    pub elev_image: Handle<Image>,
    pub material: Handle<DraftMaterial>,
    #[allow(dead_code)]
    pub quad: Entity,
}

/// R16Float texel bytes from the baker field (half via `half::f16`).
#[must_use]
pub fn sdf_texel_data(field: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len() * 2);
    for &d in field {
        out.extend_from_slice(&half::f16::from_f32(d).to_le_bytes());
    }
    out
}

/// Build the SDF image (R16Float, LINEAR sampling — the field is
/// already smooth, linear gets free sub-texel distance).
#[must_use]
pub fn sdf_image(baker: &SdfBaker) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: baker.width() as u32,
            height: baker.height() as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        sdf_texel_data(baker.field()),
        TextureFormat::R16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = bevy::image::ImageSampler::linear();
    img
}

/// Cell-resolution elevation image: one texel per draft cell,
/// R8Unorm holding `z + 64` (NEAREST — levels are per-cell, never
/// interpolated). The shader decodes `(texel * 255) - 64`.
#[must_use]
pub fn elev_image(elev: &std::collections::HashMap<Pos, i16>) -> Image {
    let data = elev_texel_data(elev);
    let mut img = Image::new(
        Extent3d {
            width: TEX_CELLS as u32,
            height: TEX_CELLS as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = bevy::image::ImageSampler::nearest();
    img
}

/// Texel -> cell floor division (texels per cell = SDF_PX_PER_CELL;
/// matches the carver's `covers` mapping, which floors
/// (texel + 0.5) / SDF_PX_PER_CELL — identical for integer texels).
#[must_use]
fn div_f(texel: i32, per_cell: i32) -> i32 {
    texel.div_euclid(per_cell)
}

/// Spawn the draft quad (layer 1: DM cockpit only).
pub fn spawn_draft_quad(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<DraftMaterial>>,
    theme: Res<crate::theme::ActiveTheme>,
    table_map: Res<TableMap>,
) {
    let mut baker = SdfBaker::new(TEX_CELLS * SDF_PX_PER_CELL, TEX_CELLS * SDF_PX_PER_CELL);
    // Seed the SDF from the loaded map's blocked cells: imported
    // walls then render with the same architectural mass as carved
    // ones (solid cap + bevel + hairline) instead of reading as flat
    // backdrop texture. The carver's own coverage composites on top
    // of this baseline (a carve over an imported wall replaces it by
    // design, per the module header).
    let blocked: Vec<(i32, i32)> = table_map
        .cells
        .iter()
        .filter(|(_, c)| c.blocked)
        .map(|(p, _)| (p.0, p.1))
        .collect();
    let blocked: std::collections::HashSet<(i32, i32)> = blocked.into_iter().collect();
    baker.bake_dirty(|x, y| {
        let cell = (
            TEX_ORIGIN + div_f(x, SDF_PX_PER_CELL),
            TEX_ORIGIN + div_f(y, SDF_PX_PER_CELL),
        );
        blocked.contains(&cell)
    });

    let span = TEX_CELLS as f32 * CELL_PX;
    let lo = TEX_ORIGIN as f32 * CELL_PX;
    let img = images.add(sdf_image(&baker));
    let elev_img = images.add(elev_image(&std::collections::HashMap::new()));
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let mat = materials.add(DraftMaterial {
        sdf: img.clone(),
        params: Vec4::new(
            CELL_PX / SDF_PX_PER_CELL as f32,
            DOT_SPACING_PX,
            WALL_HALF_PX,
            BEVEL_HALF_PX,
        ),
        wall_top: theme::rgb_vec4(m.wall_light, 1.0),
        wall_bevel: theme::rgb_vec4(m.wall_dark, 1.0),
        hairline: theme::rgb_vec4(p.text_dim, 1.0),
        floor_fill: theme::rgb_vec4(m.room_fill, 1.0),
        dot_color: theme::rgb_vec4(p.border, 0.4),
        quad_rect: Vec4::new(lo, lo, span, span),
        elev: elev_img.clone(),
        // One elevation texel = one cell = 1/TEX_CELLS of the quad.
        elev_params: Vec4::new(
            CELL_PX,
            1.0 / TEX_CELLS as f32,
            CELL_PX * 0.34, // tick length: a third of a cell
            CELL_PX * 0.25, // tick spacing: four ticks per cell edge
        ),
    });
    let quad = commands
        .spawn((
            Mesh2d(meshes.add(Rectangle::new(span, span))),
            MeshMaterial2d(mat.clone()),
            // Above the backdrop (-1), below tokens/previews (>= 1).
            Transform::from_xyz(lo + span / 2.0, lo + span / 2.0, 0.5),
            bevy::picking::Pickable::IGNORE,
            crate::app::DM_LAYER,
        ))
        .id();
    info!(
        "draft quad spawned ({span}x{span} px, {}x{} SDF texels)",
        baker.width(),
        baker.height()
    );
    commands.insert_resource(DraftBaker {
        baker,
        image: img,
        elev_image: elev_img,
        material: mat,
        quad,
    });
}

/// Re-bake the SDF over the carving's dirty bounds and push the
/// texture (change-gated by `DraftState::dirty`).
pub fn sync_draft_texture(
    mut draft: ResMut<DraftState>,
    mut baker: ResMut<DraftBaker>,
    mut images: ResMut<Assets<Image>>,
) {
    if !draft.dirty {
        return;
    }
    draft.dirty = false;

    // Dirty region: new bounds ∪ previously baked bounds, in
    // texels (undo shrinks the carving; the old area must re-bake
    // to outside).
    let px = |c: i32| (c - TEX_ORIGIN) * SDF_PX_PER_CELL;
    let (nx0, ny0, nx1, ny1) = draft.carver.bounds().unwrap_or((0, 0, 0, 0));
    let (ox0, oy0, ox1, oy1) = draft.baked_bounds.unwrap_or((0, 0, 0, 0));
    draft.baked_bounds = draft.carver.bounds();
    let clamp = |v: i32| v.clamp(TEX_ORIGIN, TEX_ORIGIN + TEX_CELLS);
    if nx0 < TEX_ORIGIN
        || ny0 < TEX_ORIGIN
        || nx1 > TEX_ORIGIN + TEX_CELLS
        || ny1 > TEX_ORIGIN + TEX_CELLS
    {
        warn!("carving beyond the {TEX_CELLS}-cell draft texture extent — clamped");
    }
    let region = mapsdf::Rect {
        x0: px(clamp(nx0.min(ox0))),
        y0: px(clamp(ny0.min(oy0))),
        x1: px(clamp(nx1.max(ox1))),
        y1: px(clamp(ny1.max(oy1))),
    };
    baker.baker.mark_dirty(region);
    let carver = &draft.carver;
    let covers = |x: i32, y: i32| {
        carver.covers(
            (TEX_ORIGIN as f64) + (f64::from(x) + 0.5) / f64::from(SDF_PX_PER_CELL),
            (TEX_ORIGIN as f64) + (f64::from(y) + 0.5) / f64::from(SDF_PX_PER_CELL),
        )
    };
    baker.baker.bake_dirty(covers);
    if let Some(mut img) = images.get_mut(&baker.image) {
        img.data = Some(sdf_texel_data(baker.baker.field()));
    }
    // The elevation map is 48x48 texels total — cheaper to rewrite
    // wholesale than to track a dirty region for it.
    if let Some(mut img) = images.get_mut(&baker.elev_image) {
        img.data = Some(elev_texel_data(&draft.elev));
    }
}

/// R8Unorm texel bytes for the elevation map (z + 64 biased).
#[must_use]
pub fn elev_texel_data(elev: &std::collections::HashMap<Pos, i16>) -> Vec<u8> {
    let mut data = vec![64u8; (TEX_CELLS as usize) * (TEX_CELLS as usize)];
    for (&Pos(x, y), &z) in elev {
        let cx = x - TEX_ORIGIN;
        let cy = y - TEX_ORIGIN;
        if (0..TEX_CELLS).contains(&cx) && (0..TEX_CELLS).contains(&cy) {
            // Row-major from the texture's bottom row (uv.y is
            // flipped in the shader, matching the SDF convention).
            data[(cy as usize) * TEX_CELLS as usize + cx as usize] =
                (i16::from(z) + 64).clamp(0, 255) as u8;
        }
    }
    data
}

// ---- ghost preview + pill ----

/// Marker for draft ghost quads (rebuilt on any draft change).
#[derive(Component)]
pub struct DraftGhost;

/// Marker for the draft readout pill.
#[derive(Component)]
pub struct DraftPill;

/// Change flag: draft input sets it, `draw_draft_ghost` consumes.
#[derive(Resource, Default)]
pub struct DraftChanged(pub bool);

/// Ghost cells for the current brush/hover/drag (pure; tested).
#[must_use]
pub fn ghost_cells(draft: &DraftState) -> Vec<Pos> {
    let Some(hover) = draft.hover else {
        return Vec::new();
    };
    match draft.brush {
        Brush::Room => match draft.drag {
            Some(d) => rect_cells(d.start, hover),
            None => vec![hover],
        },
        Brush::Corridor => match draft.drag {
            Some(d) => corridor_cells(d.start, hover, draft.width_cells),
            None => corridor_cells(hover, hover, draft.width_cells),
        },
        Brush::Polygon => {
            if draft.poly.is_empty() {
                vec![hover]
            } else {
                poly_fill_cells(&draft.poly, hover)
            }
        }
        Brush::Door => vec![hover],
        Brush::Zone | Brush::Elevate => match draft.drag {
            Some(d) => rect_cells(d.start, hover),
            None => vec![hover],
        },
    }
}

/// Rebuild ghost quads + the draft pill on change (event-driven:
/// only when hover/brush/drag state moved).
pub fn draw_draft_ghost(
    mode: Res<InputMode>,
    draft: Res<DraftState>,
    mut flag: ResMut<DraftChanged>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<TableCameras>,
    windows: Single<&Window, With<bevy::window::PrimaryWindow>>,
    mut commands: Commands,
    mut was_draft: Local<bool>,
) {
    if *mode != InputMode::Draft {
        // Leaving Draft: ghosts and the floating brush pill go on
        // the transition edge (the pill is a standalone UI root,
        // not chrome — nothing else despawns it; gating on the
        // change flag left it floating when Esc arrived without a
        // hover change).
        if *was_draft {
            commands.despawn_all::<With<DraftGhost>>();
            commands.despawn_all::<With<DraftPill>>();
        }
        *was_draft = false;
        flag.0 = false;
        return;
    }
    *was_draft = true;
    if !flag.0 {
        return;
    }
    flag.0 = false;
    commands.despawn_all::<With<DraftGhost>>();
    let p = &theme.palette;
    // Zone ghosts read in `warning` (the rubrication vocabulary:
    // warn = difficult terrain); other brushes keep accent/danger.
    let zone_ghost = draft.brush == Brush::Zone;
    let fill = if draft.drag.is_some_and(|d| d.subtract) {
        crate::chrome::col(p.danger).with_alpha(0.30)
    } else if zone_ghost {
        crate::chrome::col(p.warning).with_alpha(0.30)
    } else {
        crate::chrome::col(p.accent).with_alpha(0.30)
    };
    // Already-painted zones stay visible while drafting (dim amber
    // quads under the ghost) so erasing is aimable.
    for cell in &draft.zones {
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.85),
                crate::chrome::col(p.warning).with_alpha(0.14),
                crate::chrome::col(p.bg),
            ),
            // 1.6: casing child lands at 0.6, just above the draft
            // quad (0.5) — no z-fight; the ghost (2.0) stays on top.
            Transform::from_translation(crate::mirror::cell_to_world(*cell) + Vec3::splat(1.6)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }
    // Committed elevation levels: stacked cardstock steps (plan
    // §2.2) — each level steps the quad up in z and lightens the
    // surface fill one step, so plateaus read as raised cardstock
    // over the floor. Drop-off edges get their hachures in the
    // draft shader; here the level itself is the readable cue.
    for (&cell, &z) in &draft.elev {
        let step = z.unsigned_abs() as f32;
        let raised = z > 0;
        // One lightness step per level on the theme Rgb directly
        // (raised plateaus step toward the lighter surface, pits
        // toward bg) — no Bevy color-space API needed.
        let base = if raised { p.surface } else { p.bg };
        let shift = (0.10 * step * 255.0) as i16;
        let mix = |v: u8| -> u8 {
            if raised {
                (i16::from(v) + shift).min(255) as u8
            } else {
                (i16::from(v) - shift).max(0) as u8
            }
        };
        let stepped = blackletter_theme::Rgb(mix(base.0), mix(base.1), mix(base.2));
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.92),
                crate::chrome::col(stepped).with_alpha(0.55),
                crate::chrome::col(p.border),
            ),
            // 1.5: under the zone quads (1.6) and ghost (2.0).
            Transform::from_translation(crate::mirror::cell_to_world(cell) + Vec3::splat(1.5)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }
    // Committed portals: gold hairline squares (rubrication: gold
    // = interactive door) with the kind initial in mono.
    for q in &draft.portals {
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.9),
                crate::chrome::col(p.accent).with_alpha(0.18),
                crate::chrome::col(p.bg),
            ),
            Transform::from_translation(crate::mirror::cell_to_world(q.cell) + Vec3::splat(1.7)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
        commands.spawn((
            Text2d(q.kind.label()[..1].to_uppercase()),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(11.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.accent)),
            Transform::from_translation(crate::mirror::cell_to_world(q.cell) + Vec3::splat(2.4)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }
    for cell in ghost_cells(&draft) {
        commands.spawn((
            crate::overlay::cased_quad(Vec2::splat(CELL_PX * 0.9), fill, crate::chrome::col(p.bg)),
            // Above the draft quad (0.5): parent 2, casing child 1.
            Transform::from_translation(crate::mirror::cell_to_world(cell) + Vec3::splat(2.0)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }

    // Draft pill: brush + live dimensions (the plan's `30 × 20 ft`
    // readout). Rebuilt with the ghosts (same change cadence).
    let dims = draft
        .drag
        .and_then(|d| draft.drag_span(draft.hover.unwrap_or(d.start)))
        .map_or_else(String::new, |(x0, y0, x1, y1)| {
            let w = (x1 - x0 + 1) * 5;
            let h = (y1 - y0 + 1) * 5;
            format!(" \u{b7} {w} \u{d7} {h} ft \u{b7} {} sq ft", w * h)
        });
    let brush = match draft.brush {
        Brush::Room => "room".to_string(),
        Brush::Corridor => "corridor".to_string(),
        Brush::Polygon => "polygon".to_string(),
        Brush::Door => draft.door_kind.label().to_string(),
        Brush::Zone => "zone".to_string(),
        Brush::Elevate => {
            // Live level readout: the hover cell's resulting level
            // (the drag's Alt state decides the verb).
            let lvl = draft.hover.map_or(0, |h| {
                let d = if draft.drag.is_some_and(|d| d.subtract) {
                    -1
                } else {
                    1
                };
                *draft.elev.get(&h).unwrap_or(&0) + if draft.drag.is_some() { d } else { 0 }
            });
            let verb = if draft.drag.is_some_and(|d| d.subtract) {
                "lower"
            } else {
                "raise"
            };
            format!("{verb} \u{b7} lvl {lvl}")
        }
    };
    // Eyedropper feedback: the pill reads `picked: <what>` next to
    // the brush until the next brush change or pick.
    let picked = draft
        .pick_note
        .map_or_else(String::new, |n| format!(" \u{b7} picked: {n}"));
    commands.despawn_all::<With<DraftPill>>();
    let Some(cursor) = windows.cursor_position() else {
        return;
    };
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(cursor.x + 14.0),
            top: Val::Px(cursor.y + 44.0),
            padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(crate::chrome::col(p.surface_alt)),
        BorderColor::all(crate::chrome::col(p.border_strong)),
        UiTargetCamera(cams.dm),
        DraftPill,
        bevy::picking::Pickable::IGNORE,
        children![(
            Text::new(format!("{brush}{dims}{picked}")),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.text)),
        )],
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_map() -> TableMap {
        TableMap {
            cells_x: 0,
            cells_y: 0,
            origin: Pos(0, 0),
            cells: std::collections::HashMap::new(),
            format: None,
        }
    }

    #[test]
    fn eyedropper_priority_is_portal_then_zone_then_floor() {
        let mut draft = DraftState::default();
        let mut map = empty_map();
        // Carve a 3x3 floor at (0..3, 0..3), paint a zone at (1,1),
        // portal at (2,2).
        draft.carver.union_rect(0.0, 0.0, 3.0, 3.0);
        draft.zones.push(Pos(1, 1));
        draft.portals.push(Portal {
            cell: Pos(2, 2),
            kind: DoorKind::Secret,
        });
        fold_into_table(&mut map, &mut draft);

        assert_eq!(
            sample_cell(Pos(2, 2), &draft, &map),
            Pick::Portal(DoorKind::Secret)
        );
        assert_eq!(sample_cell(Pos(1, 1), &draft, &map), Pick::Zone);
        assert_eq!(sample_cell(Pos(0, 0), &draft, &map), Pick::Floor);
        // The wall ring just outside the carve (to_cells grows the
        // scan box one cell): blocked, so Wall.
        assert_eq!(sample_cell(Pos(3, 3), &draft, &map), Pick::Wall);
        // Far outside everything.
        assert_eq!(sample_cell(Pos(10, 10), &draft, &map), Pick::Empty);
    }

    #[test]
    fn elevation_brush_raises_folds_and_undoes() {
        let mut d = DraftState::default();
        let mut map = empty_map();
        // Carve a 4x4 room first so the cells exist to fold onto.
        d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
        fold_into_table(&mut map, &mut d);
        // Raise a 2x2 span one level.
        d.commit_elev(|e| {
            for p in rect_cells(Pos(1, 1), Pos(2, 2)) {
                *e.entry(p).or_insert(0) += 1;
            }
        });
        fold_into_table(&mut map, &mut d);
        assert_eq!(map.cells[&Pos(1, 1)].z, 1);
        assert_eq!(map.cells[&Pos(0, 0)].z, 0);
        // Undo: the level is gone from the grid AND the state.
        d.undo_last();
        fold_into_table(&mut map, &mut d);
        assert_eq!(map.cells[&Pos(1, 1)].z, 0);
        assert!(d.elev.is_empty());
        // Redo puts it back.
        d.redo_last();
        fold_into_table(&mut map, &mut d);
        assert_eq!(map.cells[&Pos(2, 2)].z, 1);
    }

    #[test]
    fn elev_texels_bias_z_by_64_and_wrap_at_the_extent() {
        let mut e = std::collections::HashMap::new();
        e.insert(Pos(TEX_ORIGIN, TEX_ORIGIN), 2); // first texel
        e.insert(
            Pos(TEX_ORIGIN + TEX_CELLS - 1, TEX_ORIGIN + TEX_CELLS - 1),
            -3,
        ); // last
        e.insert(Pos(TEX_ORIGIN - 1, 0), 5); // outside: dropped
        let d = elev_texel_data(&e);
        assert_eq!(d.len(), (TEX_CELLS as usize) * (TEX_CELLS as usize));
        assert_eq!(d[0], 64 + 2);
        assert_eq!(d[d.len() - 1], 64 - 3);
        assert_eq!(d[1], 64); // untouched texels read level 0
    }

    #[test]
    fn elevation_cliff_lands_in_the_grid_for_the_a_star() {
        // The end-to-end contract: an elevation drag lands in
        // TableMap.cells with z set, so the table's relative-Δz A*
        // (tested in blackletter_table) sees the cliff.
        let mut d = DraftState::default();
        let mut map = empty_map();
        d.commit(|c| c.union_rect(0.0, 0.0, 3.0, 3.0));
        d.commit_elev(|e| {
            for y in 0..3 {
                e.insert(Pos(1, y), 4); // a 20-ft cliff wall at x=1
            }
        });
        fold_into_table(&mut map, &mut d);
        assert_eq!(map.cells[&Pos(1, 0)].z, 4);
        assert_eq!(map.cells[&Pos(1, 1)].z, 4);
    }

    #[test]
    fn eyedropper_reads_imported_walls_without_draft_state() {
        let draft = DraftState::default();
        let mut map = empty_map();
        map.cells.insert(
            Pos(4, 4),
            blackletter_table::grid::Cell {
                blocked: true,
                ..default()
            },
        );
        assert_eq!(sample_cell(Pos(4, 4), &draft, &map), Pick::Wall);
    }

    #[test]
    fn rect_cells_is_inclusive() {
        let c = rect_cells(Pos(2, 3), Pos(0, 1));
        assert_eq!(c.len(), 9);
        assert!(c.contains(&Pos(0, 1)) && c.contains(&Pos(2, 3)));
    }

    #[test]
    fn corridor_is_width_thick_on_the_dominant_axis() {
        let c = corridor_cells(Pos(0, 5), Pos(6, 6), 3);
        // dx=6 > dy=1: horizontal, 3 rows centered on y=5.
        assert!(c.iter().all(|p| (4..=6).contains(&p.1)));
        assert_eq!(c.iter().filter(|p| p.1 == 4).count(), 7);
        // Vertical corridor.
        let c = corridor_cells(Pos(5, 0), Pos(6, 7), 2);
        assert!(c.iter().all(|p| (4..=5).contains(&p.0)));
    }

    #[test]
    fn ghost_tracks_brush_state() {
        let mut d = DraftState::default();
        d.hover = Some(Pos(3, 3));
        assert_eq!(ghost_cells(&d), vec![Pos(3, 3)]);
        d.brush = Brush::Corridor;
        d.width_cells = 3;
        assert_eq!(ghost_cells(&d).len(), 3);
        d.brush = Brush::Polygon;
        d.poly = vec![Pos(0, 0), Pos(4, 0), Pos(4, 4)];
        d.hover = Some(Pos(2, 2));
        let g = ghost_cells(&d);
        // The provisional polygon fills its interior from the FIRST
        // preview (hover joins the contour), not just the last line.
        assert!(g.contains(&Pos(1, 1)) && g.contains(&Pos(3, 1)));
        assert!(g.contains(&Pos(0, 0)), "clicked cells are inside");
        assert!(!g.contains(&Pos(0, 4)), "outside the hypotenuse");
        // One vertex: the clicked cell + hover (no empty ghost).
        d.poly = vec![Pos(7, 7)];
        assert_eq!(ghost_cells(&d), vec![Pos(7, 7), Pos(2, 2)]);
    }

    #[test]
    fn polygon_ghost_matches_the_commit() {
        // The ghost fill (cell centers inside the EXPANDED contour)
        // must equal what the commit carves (to_cells floor cells).
        let poly = [Pos(0, 0), Pos(4, 0), Pos(4, 4), Pos(0, 4)];
        // Hover parked on the last vertex: deduped, so the ghost
        // contour == the commit contour exactly.
        let ghost: std::collections::HashSet<Pos> =
            poly_fill_cells(&poly, Pos(0, 4)).into_iter().collect();
        let mut c = FloorCarver::empty();
        for p in fill_cells(&poly) {
            c.union_rect(
                f64::from(p.0),
                f64::from(p.1),
                f64::from(p.0 + 1),
                f64::from(p.1 + 1),
            );
        }
        let carved: std::collections::HashSet<Pos> = c
            .to_cells()
            .iter()
            .filter(|(_, cell)| !cell.blocked)
            .map(|(p, _)| *p)
            .collect();
        assert_eq!(ghost, carved, "preview == commit");
        // Clicking the four corners of a 5x5 area fills all 25
        // cells: the polygon runs through the clicked cells'
        // centers and boundary cells count.
        assert_eq!(ghost.len(), 25, "a 5x5 cell interior");
        assert!(ghost.contains(&Pos(4, 4)) && ghost.contains(&Pos(0, 0)));
        assert!(
            !ghost.contains(&Pos(-1, 0)) && !ghost.contains(&Pos(5, 0)),
            "outside stays wall"
        );
    }

    #[test]
    fn undo_restores_the_carving() {
        let mut d = DraftState::default();
        d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
        assert!(!d.carver.is_empty());
        d.undo_last();
        assert!(d.carver.is_empty());
    }

    #[test]
    fn fold_then_undo_leaves_no_walls() {
        let mut map = TableMap::sketch();
        let mut d = DraftState::default();
        d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
        fold_into_table(&mut map, &mut d);
        assert!(!map.cells[&Pos(0, 0)].blocked, "interior floor");
        assert!(
            map.cells[&Pos(-1, 0)].blocked,
            "wall ring outside the perimeter"
        );
        d.undo_last();
        fold_into_table(&mut map, &mut d);
        assert!(
            !map.cells[&Pos(-1, 0)].blocked,
            "undo reset the folded bounds"
        );
    }

    #[test]
    fn zone_paint_folds_difficult_and_undo_clears_it() {
        let mut map = TableMap::sketch();
        let mut d = DraftState::default();
        // Paint a 2x1 zone, then carve a room under it.
        d.commit_zones(|z| z.extend([Pos(3, 3), Pos(4, 3)]));
        d.commit(|c| c.union_rect(0.0, 0.0, 6.0, 6.0));
        fold_into_table(&mut map, &mut d);
        assert!(map.cells[&Pos(3, 3)].difficult && map.cells[&Pos(4, 3)].difficult);
        assert!(
            !map.cells[&Pos(0, 0)].difficult,
            "unpainted floor stays normal"
        );
        // Undo the room carve (zones survive: they were committed
        // first, and undo pops the newest snapshot).
        d.undo_last();
        fold_into_table(&mut map, &mut d);
        assert!(
            map.cells[&Pos(3, 3)].difficult,
            "the zone outlives the carve undo"
        );
        assert!(
            !map.cells[&Pos(3, 3)].blocked,
            "the carve's bounds reset to open"
        );
        // Undo the zone paint too.
        d.undo_last();
        fold_into_table(&mut map, &mut d);
        assert!(!map.cells[&Pos(3, 3)].difficult, "undo cleared the zone");
        // Redo puts the zone back.
        d.redo_last();
        fold_into_table(&mut map, &mut d);
        assert!(map.cells[&Pos(3, 3)].difficult, "redo restored the zone");
    }

    #[test]
    fn door_kinds_cycle_and_block_movement_per_kind() {
        // Tab cycle order covers the plan's Portal Snap set.
        let mut k = DoorKind::default();
        let mut seen = vec![k.label()];
        for _ in 0..5 {
            k = k.next();
            seen.push(k.label());
        }
        assert_eq!(
            seen,
            vec![
                "door",
                "double",
                "window",
                "portcullis",
                "secret",
                "archway"
            ]
        );
        assert_eq!(k.next(), DoorKind::Door, "wraps");
        // Foundry semantics: windows/portcullises stop tokens, not
        // sight; the rest are passable.
        assert!(DoorKind::Window.blocks_movement() && DoorKind::Portcullis.blocks_movement());
        assert!(!DoorKind::Door.blocks_movement() && !DoorKind::Secret.blocks_movement());
    }

    #[test]
    fn portal_commit_punches_folds_and_undoes() {
        let mut map = TableMap::sketch();
        let mut d = DraftState::default();
        // Carve a room, then punch a door in its wall.
        d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
        d.commit_portal(Portal {
            cell: Pos(-1, 1),
            kind: DoorKind::Door,
        });
        fold_into_table(&mut map, &mut d);
        assert!(
            !map.cells[&Pos(-1, 1)].blocked,
            "a door opens the wall cell"
        );
        // A window in the same cell flips it back to blocked.
        d.commit_portal(Portal {
            cell: Pos(-1, 1),
            kind: DoorKind::Window,
        });
        fold_into_table(&mut map, &mut d);
        assert!(map.cells[&Pos(-1, 1)].blocked, "window blocks movement");
        assert_eq!(d.portals.len(), 1, "re-punching a cell updates the kind");
        // Undo the window, then the door: the cell returns to wall.
        d.undo_last();
        fold_into_table(&mut map, &mut d);
        assert!(!map.cells[&Pos(-1, 1)].blocked, "back to the punched door");
        d.undo_last();
        fold_into_table(&mut map, &mut d);
        assert!(map.cells[&Pos(-1, 1)].blocked, "portal undone: wall again");
    }

    #[test]
    fn sdf_texels_are_r16float() {
        let data = sdf_texel_data(&[0.0, 1.0, -2.5]);
        assert_eq!(data.len(), 6);
        assert_eq!(
            half::f16::from_bits(u16::from_le_bytes([data[2], data[3]])).to_f32(),
            1.0
        );
        assert_eq!(
            half::f16::from_bits(u16::from_le_bytes([data[4], data[5]])).to_f32(),
            -2.5
        );
    }
}
