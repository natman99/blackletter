//! Non-destructive imported-map grading (plan §3.3, v2 fold): the
//! backdrop quad's material exposes a per-scene 3-mode toggle —
//! Original / Tactical Mute / Ink Plate — without touching source
//! image files. Colors ride in from `blackletter_theme` tokens.

use bevy::asset::{Asset, AssetPath, embedded_path};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

/// Grading mode (matches the WESL `mode` uniform).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradeMode {
    #[default]
    Original,
    /// Desaturate ~22% and compress highlights so tokens/AoEs pop.
    TacticalMute,
    /// Remap luminance into the active palette (bg -> room_fill ->
    /// text): scanned book maps read as native plates.
    InkPlate,
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct BackdropMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub map: Handle<Image>,
    /// 0 = Original, 1 = Tactical Mute, 2 = Ink Plate.
    #[uniform(2)]
    pub mode: u32,
    /// Ink Plate ramp: dark, mid, light (palette bg / room_fill /
    /// text). Unused in modes 0-1. One binding so the WESL side can
    /// index it as `array<vec4<f32>, 3>` (same pattern as bevy_pbr's
    /// `[Vec4; 3]` uniforms).
    #[uniform(3)]
    pub ramp: [Vec4; 3],
}

impl Material2d for BackdropMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("../assets/shaders/grade.wesl"))
            .with_source("embedded")
            .into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// Owns the imported-map grading pass: the material plugin, the
/// embedded shader, and the env-seeded grade state (plan §3.3).
pub struct GradePlugin;

impl bevy::app::Plugin for GradePlugin {
    fn build(&self, app: &mut bevy::app::App) {
        register_grade_shader(app);
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<BackdropMaterial>::default())
            .insert_resource(GradeState::from_env());
    }
}

/// Register the embedded grading shader (call from app setup).
pub fn register_grade_shader(app: &mut bevy::app::App) {
    bevy::asset::embedded_asset!(app, "../assets/shaders/grade.wesl");
}

/// Map theme tokens into the Ink Plate ramp (Vec4 sRGB, alpha 1).
#[must_use]
pub fn ramp_srgb(c: blackletter_theme::Rgb) -> Vec4 {
    // Linearized: the Ink Plate ramp composites in the renderer's
    // linear working space (see theme::rgb_vec3).
    let v = crate::theme::rgb_vec3(c);
    Vec4::new(v.x, v.y, v.z, 1.0)
}

#[must_use]
pub fn mode_code(mode: GradeMode) -> u32 {
    match mode {
        GradeMode::Original => 0,
        GradeMode::TacticalMute => 1,
        GradeMode::InkPlate => 2,
    }
}

/// The scene's grading choice (per-scene per plan §2.3: one toggle
/// drives every backdrop quad in the scene).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct GradeState {
    pub mode: GradeMode,
}

impl GradeState {
    /// Startup mode from `BLACKLETTER_GRADE=original|mute|ink`
    /// (dev/probe hook: lets headless runs pin a mode for pixel
    /// diffs; `g` still cycles at runtime).
    #[must_use]
    pub fn from_env() -> Self {
        let mode = match std::env::var("BLACKLETTER_GRADE").ok().as_deref() {
            Some("mute") => GradeMode::TacticalMute,
            Some("ink") => GradeMode::InkPlate,
            _ => GradeMode::Original,
        };
        Self { mode }
    }
}

/// `g` cycles Original -> Tactical Mute -> Ink Plate and pushes the
/// new mode onto every backdrop material (change-gated by the key).
pub fn grade_toggle(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<GradeState>,
    mut materials: ResMut<Assets<BackdropMaterial>>,
    backdrops: Query<&MeshMaterial2d<BackdropMaterial>>,
) {
    if *mode != crate::input::InputMode::Table || !keys.just_pressed(KeyCode::KeyG) {
        return;
    }
    state.mode = match state.mode {
        GradeMode::Original => GradeMode::TacticalMute,
        GradeMode::TacticalMute => GradeMode::InkPlate,
        GradeMode::InkPlate => GradeMode::Original,
    };
    let code = mode_code(state.mode);
    let mut n = 0;
    for mat in backdrops.iter() {
        if let Some(mut m) = materials.get_mut(mat) {
            m.mode = code;
            n += 1;
        }
    }
    // A Tactical Sketch session (no map file) has no backdrop quad:
    // grading has nothing to grade. Log it so `g` is self-diagnosing.
    if n == 0 {
        bevy::log::warn!(
            "backdrop grading: {:?} — but no backdrop quad exists \
             (sketch fallback: no map file loaded?)",
            state.mode
        );
    } else {
        bevy::log::info!("backdrop grading: {:?} ({n} quad(s))", state.mode);
    }
}
