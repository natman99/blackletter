//! Zone rendering (Typeset Ledger): one SDF-material quad per live
//! zone (`zone.wesl`). The shape SDF is analytic in world px, so
//! circles, squares, and rects all render through one shader with
//! the same 3-part perimeter (1px `bg` casing, 1.5px semantic
//! border, 0.5px inner margin hairline) and pattern-coded interiors
//! (stipple / hatch / crosshatch / aura) — see `grammar::ZonePattern`
//! and the shader header.
//!
//! Tag -> role mapping is the authored-semantics bridge: the actor
//! resolved `ZoneTag`s from the corpus row, and the renderer maps
//! them to drafting patterns so a *Spike Growth* reads as hatched
//! hazard and a *Web* as crosshatched control without reading the
//! label. Colors come only from theme tokens (strict rubrication:
//! the theme cycle re-skins every live zone).

use bevy::asset::{Asset, AssetPath, embedded_path};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

use blackletter_protocol::commands::ZoneShape;
use blackletter_table::grid::Pos;

use crate::grammar::{ZonePattern, zone_hatch_angle};
use crate::mirror::CELL_PX;
use crate::theme::ActiveTheme;

/// The rendering role a zone's tags resolve to (pattern + semantic
/// border family). `Neutral` is the DM-authored fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneRole {
    /// Difficult terrain / rubble: `+` stipple, `warning` border.
    Terrain,
    /// Damage hazard: 45-degree hatch, `danger` border.
    Hazard,
    /// Obscurement / arcane control: crosshatch, `arcane` border.
    Control,
    /// Moving-token aura: near-clear interior, dashed ring.
    /// (Lands when the wire carries the concentration link; until
    /// then concentration-timed zones read as their tags.)
    Aura,
    /// Authored/uncategorized: hatch, `aoe_stroke` border.
    Neutral,
}

/// Corpus tags (kebab-case strings on the wire) -> render role.
/// First match wins, hazard over terrain (a *Spike Growth* carries
/// both tags and must read as the hazard it is).
#[must_use]
pub fn role_for_tags(tags: &[String]) -> ZoneRole {
    let has = |t: &str| tags.iter().any(|s| s == t);
    // A moving aura reads as an aura first (dashed ring, near-clear
    // interior): the motion is the read that matters at the table,
    // whatever the zone also does (Spirit Guardians is both
    // movement-hazard and aura).
    if has("moving-aura") {
        ZoneRole::Aura
    } else if has("movement-hazard") || has("turn-trigger") {
        ZoneRole::Hazard
    } else if has("light-obscurement") || has("heavy-obscurement") {
        ZoneRole::Control
    } else if has("difficult-terrain") {
        ZoneRole::Terrain
    } else {
        ZoneRole::Neutral
    }
}

impl ZoneRole {
    #[must_use]
    pub const fn pattern(self) -> ZonePattern {
        match self {
            ZoneRole::Terrain => ZonePattern::Stipple,
            ZoneRole::Hazard | ZoneRole::Neutral => ZonePattern::Hatch,
            ZoneRole::Control => ZonePattern::Crosshatch,
            ZoneRole::Aura => ZonePattern::Aura,
        }
    }
}

/// The zone quad material: analytic SDF params + theme colors.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct ZoneMaterial {
    /// (kind: 0 circle / 1 box, half_x, half_y, hatch angle rad)
    #[uniform(0)]
    pub shape: Vec4,
    /// Shape center in world px.
    #[uniform(1)]
    pub center: Vec2,
    /// Quad size in world px (shape extent + casing margin).
    #[uniform(2)]
    pub quad_size: Vec2,
    /// Interior pattern code (`ZonePattern::code`).
    #[uniform(3)]
    pub pattern: u32,
    /// Semantic border color (theme token, alpha applied in-shader).
    #[uniform(4)]
    pub border: Vec4,
    /// Interior wash color.
    #[uniform(5)]
    pub wash: Vec3,
    /// Stipple ink (`hatch` token: monochrome drafting ink).
    #[uniform(6)]
    pub ink: Vec3,
    /// Knock-out casing (`bg` token).
    #[uniform(7)]
    pub casing: Vec3,
    /// (hatch spacing world px, hatch line px, dash count, dash duty)
    #[uniform(8)]
    pub params: Vec4,
    /// Optional cone overlay (the spell-cone preview):
    /// (half-angle rad, range world px, facing rad, enabled 0/1).
    /// Apex at `center`. Composited with `max()` in the shader, so a
    /// cone over a filled zone never stacks to double opacity.
    #[uniform(9)]
    pub cone: Vec4,
}

/// The SRD's standard cone angle: 60 degrees total (30 degrees each
/// side of the facing), the same wedge *Burning Hands* and
/// *Cone of Cold* draw.
pub const CONE_HALF_ANGLE_RAD: f32 = std::f32::consts::FRAC_PI_6;

impl Material2d for ZoneMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("../assets/shaders/zone.wesl"))
            .with_source("embedded")
            .into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// Register the embedded zone shader (call from the zone plugin).
pub fn register_zone_shader(app: &mut bevy::app::App) {
    bevy::asset::embedded_asset!(app, "../assets/shaders/zone.wesl");
}

/// Shape geometry in world px: (kind, half_x, half_y, center).
/// Circles and squares center on a cell center; Rect corners are
/// inclusive cell corners spanning (max-min+1) cells.
#[must_use]
pub fn shape_geom(shape: &ZoneShape) -> (Vec4, Vec2) {
    match *shape {
        ZoneShape::Circle { center, radius_ft } => {
            let half = f32::from(radius_ft) / 5.0 * CELL_PX;
            let c = cell_center(center.0, center.1);
            (Vec4::new(0.0, half, half, 0.0), c)
        }
        ZoneShape::Square { center, side_ft } => {
            let half = f32::from(side_ft) / 5.0 * CELL_PX / 2.0;
            let c = cell_center(center.0, center.1);
            (Vec4::new(1.0, half, half, 0.0), c)
        }
        ZoneShape::Rect { min, max } => {
            let hx = (max.0 - min.0 + 1) as f32 * CELL_PX / 2.0;
            let hy = (max.1 - min.1 + 1) as f32 * CELL_PX / 2.0;
            let c = Vec2::new(
                (min.0 + max.0 + 1) as f32 / 2.0 * CELL_PX,
                (min.1 + max.1 + 1) as f32 / 2.0 * CELL_PX,
            );
            (Vec4::new(1.0, hx, hy, 0.0), c)
        }
    }
}

#[must_use]
fn cell_center(x: i32, y: i32) -> Vec2 {
    crate::mirror::cell_to_world(Pos(x, y)).xy()
}

/// Build the material for one zone (theme colors + role semantics +
/// the index-rotated hatch angle so overlaps crosshatch).
#[must_use]
pub fn zone_material(
    shape: &ZoneShape,
    role: ZoneRole,
    index: usize,
    theme: &ActiveTheme,
) -> ZoneMaterial {
    let (mut geom, center) = shape_geom(shape);
    geom.w = zone_hatch_angle(index);
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let (border_rgb, wash_rgb) = match role {
        ZoneRole::Terrain => (p.warning, p.warning),
        ZoneRole::Hazard => (p.danger, p.danger),
        ZoneRole::Control => (p.arcane, p.arcane),
        ZoneRole::Aura => (p.arcane, p.arcane),
        ZoneRole::Neutral => (m.aoe_stroke, m.aoe_fill),
    };
    let border = crate::theme::rgb_vec4(border_rgb, 0.95);
    ZoneMaterial {
        shape: geom,
        center,
        // Casing + margin headroom beyond the shape edge.
        quad_size: Vec2::new(geom.y * 2.0 + 16.0, geom.z * 2.0 + 16.0),
        pattern: role.pattern().code(),
        border,
        wash: crate::theme::rgb_vec3(wash_rgb),
        ink: crate::theme::rgb_vec3(m.hatch),
        casing: crate::theme::rgb_vec3(p.bg),
        // 9px hatch spacing (the fog shroud's spacing: one drafting
        // rhythm across the board); 16 angular dashes at 55% duty.
        params: Vec4::new(9.0, 1.0, 16.0, 0.55),
        // No cone by default (the finder opts in).
        cone: Vec4::ZERO,
    }
}

/// Spawn a zone's single SDF quad (replaces the old three-disc
/// ColorMaterial stack). Hidden zones ride the DM layer only.
pub fn spawn_zone(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ZoneMaterial>,
    theme: &ActiveTheme,
    view: &crate::mirror::ZoneViewData,
    index: usize,
) {
    let (geom, center) = shape_geom(&view.shape);
    let mat = materials.add(zone_material(&view.shape, view.role, index, theme));
    let layers = if view.hidden {
        crate::app::DM_LAYER
    } else {
        crate::app::TABLE_LAYER
    };
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(mat),
        Transform::from_xyz(center.x, center.y, crate::grammar::z::GROUND_ZONES)
            .with_scale(Vec3::new(geom.y * 2.0 + 16.0, geom.z * 2.0 + 16.0, 1.0)),
        crate::mirror::ZoneView {
            id: view.id,
            role: view.role,
        },
        layers,
        bevy::picking::Pickable::IGNORE,
    ));
}

/// Theme swap: re-push every live zone's colors from its role (the
/// strict-rubrication rule — no zone keeps a stale palette).
pub fn zone_theme_sync(
    changed: Res<crate::theme::ThemeChanged>,
    theme: Res<ActiveTheme>,
    mut materials: ResMut<Assets<ZoneMaterial>>,
    views: Query<(&crate::mirror::ZoneView, &MeshMaterial2d<ZoneMaterial>)>,
) {
    if !changed.0 {
        return;
    }
    let p = &theme.palette;
    let m = &theme.map_tokens;
    for (view, handle) in views.iter() {
        let Some(mut mat) = materials.get_mut(handle) else {
            continue;
        };
        let (border_rgb, wash_rgb) = match view.role {
            ZoneRole::Terrain => (p.warning, p.warning),
            ZoneRole::Hazard => (p.danger, p.danger),
            ZoneRole::Control => (p.arcane, p.arcane),
            ZoneRole::Aura => (p.arcane, p.arcane),
            ZoneRole::Neutral => (m.aoe_stroke, m.aoe_fill),
        };
        mat.border = crate::theme::rgb_vec4(border_rgb, 0.95);
        mat.wash = crate::theme::rgb_vec3(wash_rgb);
        mat.ink = crate::theme::rgb_vec3(m.hatch);
        mat.casing = crate::theme::rgb_vec3(p.bg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tag_roles_match_the_srd_zones() {
        // Spike Growth: difficult-terrain + movement-hazard + hidden
        // -> the hazard wins (it is the damage, not just the cost).
        assert_eq!(
            role_for_tags(&tags(&["difficult-terrain", "movement-hazard", "hidden"])),
            ZoneRole::Hazard
        );
        // Web: difficult-terrain only (restraint is a status, not a
        // zone tag) -> terrain stipple.
        assert_eq!(
            role_for_tags(&tags(&["difficult-terrain"])),
            ZoneRole::Terrain
        );
        // Darkness: heavy obscurement -> arcane control crosshatch.
        assert_eq!(
            role_for_tags(&tags(&["heavy-obscurement"])),
            ZoneRole::Control
        );
        // DM-authored with no tags: neutral hatch.
        assert_eq!(role_for_tags(&tags(&[])), ZoneRole::Neutral);
    }

    #[test]
    fn roles_map_to_patterns() {
        assert_eq!(ZoneRole::Terrain.pattern(), ZonePattern::Stipple);
        assert_eq!(ZoneRole::Hazard.pattern(), ZonePattern::Hatch);
        assert_eq!(ZoneRole::Control.pattern(), ZonePattern::Crosshatch);
        assert_eq!(ZoneRole::Aura.pattern(), ZonePattern::Aura);
    }

    #[test]
    fn circle_geom_is_radius_in_world_px() {
        // 20-ft radius = 4 cells = 200 world px.
        let (geom, center) = shape_geom(&ZoneShape::Circle {
            center: (2, 3),
            radius_ft: 20,
        });
        assert_eq!(geom.x, 0.0, "circle kind code");
        assert_eq!(geom.y, 200.0);
        assert_eq!(geom.z, 200.0);
        assert_eq!(center, Vec2::new(2.5 * CELL_PX, 3.5 * CELL_PX));
    }

    #[test]
    fn rect_geom_spans_inclusive_cells() {
        let (geom, center) = shape_geom(&ZoneShape::Rect {
            min: (0, 0),
            max: (3, 1),
        });
        assert_eq!(geom.x, 1.0, "box kind code");
        assert_eq!(geom.y, 4.0 * CELL_PX / 2.0);
        assert_eq!(geom.z, 2.0 * CELL_PX / 2.0);
        assert_eq!(center, Vec2::new(2.0 * CELL_PX, 1.0 * CELL_PX));
    }

    #[test]
    fn material_rotates_hatch_by_index() {
        let theme = ActiveTheme::default();
        let shape = ZoneShape::Circle {
            center: (0, 0),
            radius_ft: 5,
        };
        let a = zone_material(&shape, ZoneRole::Hazard, 0, &theme);
        let b = zone_material(&shape, ZoneRole::Hazard, 1, &theme);
        assert_ne!(
            a.shape.w, b.shape.w,
            "overlapping zones must not share angles"
        );
        assert_eq!(a.pattern, ZonePattern::Hatch.code());
    }

    #[test]
    fn zone_material_defaults_to_no_cone() {
        let theme = ActiveTheme::default();
        let shape = ZoneShape::Circle {
            center: (0, 0),
            radius_ft: 5,
        };
        let m = zone_material(&shape, ZoneRole::Hazard, 0, &theme);
        assert_eq!(m.cone, Vec4::ZERO, "cones are opt-in");
    }
}
