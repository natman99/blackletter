//! Active theme (plan §3.7): the `blackletter_theme` crate is pure
//! data; this is the app-side resource that pins *which* palette is
//! live so shaders, `bevy_ui` styles, and rails all read the same
//! tokens. Default is Charcoal & Gold; the theme-cycling UI lands
//! with the cockpit work.

use bevy::prelude::*;

use blackletter_theme::{MapTokens, Palette};

use crate::grade::{self, BackdropMaterial};

/// Theme token -> shader uniform color, **linearized**.
///
/// The WGSL pipelines (fog scrim, draft floor/walls, Ink Plate
/// ramp) composite these uniforms in the renderer's linear working
/// space. Feeding raw sRGB channels (0..1) makes every uniform read
/// far too bright once composited and re-encoded (measured: the fog
/// scrim over `bg` landed at #3C3F47 instead of ~#131418). Bevy's
/// `Color` path does this conversion for `ColorMaterial`; these
/// hand-rolled uniforms must do it too.
#[must_use]
pub fn rgb_vec3(c: blackletter_theme::Rgb) -> Vec3 {
    let srgb = bevy::color::Srgba::new(
        f32::from(c.0) / 255.0,
        f32::from(c.1) / 255.0,
        f32::from(c.2) / 255.0,
        1.0,
    );
    let lin = bevy::color::LinearRgba::from(srgb);
    Vec3::new(lin.red, lin.green, lin.blue)
}

/// Theme token -> WGSL `vec4<f32>` uniform (sRGB channels, alpha).
#[must_use]
pub fn rgb_vec4(c: blackletter_theme::Rgb, a: f32) -> Vec4 {
    rgb_vec3(c).extend(a)
}

/// Named palette pair in effect for this scene.
#[derive(Resource, Debug, Clone)]
pub struct ActiveTheme {
    pub name: &'static str,
    pub palette: Palette,
    pub map_tokens: MapTokens,
}

/// Owns the live palette: seeds `ActiveTheme` from the `TableConfig`
/// (so `ConfigPlugin` must be applied first), the change flag, and
/// the window clear color (plan §2.2: solid bg outside the dungeon).
pub struct ThemePlugin;

impl Plugin for ThemePlugin {
    fn build(&self, app: &mut App) {
        let theme_name = app
            .world()
            .resource::<crate::config::TableConfig>()
            .theme
            .clone();
        let palette = ActiveTheme::from_name(&theme_name).palette.bg;
        app.insert_resource(ActiveTheme::from_name(&theme_name))
            .insert_resource(ThemeChanged::default())
            .insert_resource(bevy::camera::ClearColor(crate::chrome::col(palette)))
            .add_systems(Startup, load_fonts.in_set(crate::app::Boot::Fonts));
    }
}

/// `t` cycles the live palette and re-pushes the Ink Plate ramp into
/// every backdrop material (plan §2.3: `Ink Plate` remaps into the
/// *active* palette, so a theme change must re-tint graded maps).
pub fn theme_cycle(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut theme: ResMut<ActiveTheme>,
    mut materials: ResMut<Assets<BackdropMaterial>>,
    mut fog_materials: ResMut<Assets<crate::fog::FogMaterial>>,
    mut dm_fog_materials: ResMut<Assets<crate::fog::FogDmMaterial>>,
    mut draft_materials: ResMut<Assets<crate::draft::DraftMaterial>>,
    draft_baker: Res<crate::draft::DraftBaker>,
    mut changed_clear: ResMut<bevy::camera::ClearColor>,
    mut changed: ResMut<ThemeChanged>,
    backdrops: Query<&MeshMaterial2d<BackdropMaterial>>,
    fogs: Query<&MeshMaterial2d<crate::fog::FogMaterial>>,
    dm_fogs: Query<&MeshMaterial2d<crate::fog::FogDmMaterial>>,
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
    let fog_color = rgb_vec3(theme.map_tokens.fog);
    let hatch = rgb_vec3(theme.map_tokens.hatch);
    let accent = rgb_vec3(theme.palette.accent);
    for mat in fogs.iter() {
        if let Some(mut m) = fog_materials.get_mut(mat) {
            m.fog_color = fog_color;
            m.hatch_color = hatch;
            m.contour_color = accent;
        }
    }
    // DM quad: scrim + accent contours + shroud hatch follow the theme.
    let scrim = rgb_vec3(theme.map_tokens.fog_dm_scrim);
    for mat in dm_fogs.iter() {
        if let Some(mut m) = dm_fog_materials.get_mut(mat) {
            m.scrim_color = scrim;
            m.accent = accent;
            m.hatch_color = hatch;
        }
    }
    // Draft quad: wall/floor/hairline follow the theme.
    if let Some(mut m) = draft_materials.get_mut(&draft_baker.material) {
        let pal = &theme.palette;
        let mt = &theme.map_tokens;
        m.wall_top = rgb_vec4(mt.wall_light, 1.0);
        m.wall_bevel = rgb_vec4(mt.wall_dark, 1.0);
        m.hairline = rgb_vec4(pal.text_dim, 1.0);
        m.floor_fill = rgb_vec4(mt.room_fill, 1.0);
        m.dot_color = rgb_vec4(pal.border, 0.4);
    }
    bevy::log::info!("theme: {}", theme.name);
    // The void outside the map follows the theme.
    changed_clear.0 = Color::srgb(
        f32::from(theme.palette.bg.0) / 255.0,
        f32::from(theme.palette.bg.1) / 255.0,
        f32::from(theme.palette.bg.2) / 255.0,
    );
    // Chrome (rails/tray) re-reads the palette wholesale.
    changed.0 = true;
}

/// Change flag: `t` sets it, `chrome::retheme_chrome` consumes it.
#[derive(Resource, Default)]
pub struct ThemeChanged(pub bool);

/// The cockpit's tabular typeface (plan §2: JetBrains Mono for
/// coordinates, stats, and keycaps). Vendored under `assets/fonts`
/// (OFL, see the license file there) so the app never depends on
/// system font resolution; loaded once at Startup.
#[derive(Resource, Debug, Clone)]
pub struct UiFonts {
    pub regular: Handle<Font>,
    pub bold: Handle<Font>,
    /// Allo (variable 400-900), the ecosystem's prose face — matches
    /// the blackletter GUI's `design::SANS`. Mono (JetBrains) stays
    /// on technical surfaces: numbers, coords, keycaps, telemetry.
    pub prose: Handle<Font>,
}

/// Load the vendored fonts (Startup; the asset server resolves
/// paths against the crate's `assets/` dir).
pub fn load_fonts(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(UiFonts {
        regular: assets.load("fonts/JetBrainsMonoNL-Regular.ttf"),
        bold: assets.load("fonts/JetBrainsMonoNL-Bold.ttf"),
        prose: assets.load("fonts/AlloVariable-400to900-Round62.ttf"),
    });
}

impl Default for ActiveTheme {
    fn default() -> Self {
        let (palette, map_tokens) = blackletter_theme::charcoal_gold();
        Self {
            name: "charcoal_gold",
            palette,
            map_tokens,
        }
    }
}

impl ActiveTheme {
    /// The palette pair for a config name (unknown names fall back
    /// to the ecosystem default, charcoal_gold).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        let (n, pair) = match name {
            "vellum_light" => ("vellum_light", blackletter_theme::vellum_light()),
            "high_contrast" => ("high_contrast", blackletter_theme::high_contrast()),
            _ => ("charcoal_gold", blackletter_theme::charcoal_gold()),
        };
        Self {
            name: n,
            palette: pair.0,
            map_tokens: pair.1,
        }
    }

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
