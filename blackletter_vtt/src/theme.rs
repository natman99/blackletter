//! Active theme (plan §3.7): the `blackletter_theme` crate is pure
//! data; this is the app-side resource that pins *which* palette is
//! live so shaders, `bevy_ui` styles, and rails all read the same
//! tokens. Default is Charcoal & Gold; the theme-cycling UI lands
//! with the cockpit work.

use bevy::prelude::*;

use blackletter_theme::{MapTokens, Palette};

use crate::grade::{self, BackdropMaterial};

/// Named palette pair in effect for this scene.
#[derive(Resource, Debug, Clone)]
pub struct ActiveTheme {
    pub name: &'static str,
    pub palette: Palette,
    pub map_tokens: MapTokens,
}

/// `t` cycles the live palette and re-pushes the Ink Plate ramp into
/// every backdrop material (plan §2.3: `Ink Plate` remaps into the
/// *active* palette, so a theme change must re-tint graded maps).
pub fn theme_cycle(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut theme: ResMut<ActiveTheme>,
    mut materials: ResMut<Assets<BackdropMaterial>>,
    backdrops: Query<&MeshMaterial2d<BackdropMaterial>>,
) {
    if *mode != crate::input::InputMode::Table || !keys.just_pressed(KeyCode::KeyT) {
        return;
    }
    theme.cycle();
    let ramp = [
        grade::ramp_srgb(theme.palette.bg),
        grade::ramp_srgb(theme.map_tokens.room_fill),
        grade::ramp_srgb(theme.palette.text),
    ];
    for mat in backdrops.iter() {
        if let Some(mut m) = materials.get_mut(mat) {
            m.ramp = ramp;
        }
    }
    bevy::log::info!("theme: {}", theme.name);
}

impl Default for ActiveTheme {
    fn default() -> Self {
        let (palette, map_tokens) = blackletter_theme::charcoal_gold();
        Self { name: "charcoal_gold", palette, map_tokens }
    }
}

impl ActiveTheme {
    /// Cycle Charcoal & Gold -> Vellum Light -> High Contrast.
    pub fn cycle(&mut self) {
        let (name, pair) = match self.name {
            "charcoal_gold" => ("vellum_light", blackletter_theme::vellum_light()),
            "vellum_light" => ("high_contrast", blackletter_theme::high_contrast()),
            _ => ("charcoal_gold", blackletter_theme::charcoal_gold()),
        };
        self.name = name;
        (self.palette, self.map_tokens) = pair;
    }
}
