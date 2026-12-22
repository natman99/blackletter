//! Blackletter Table — the native Bevy tabletop app (VTT plan Phase 2).
//!
//! Crate skeleton: it exists so the Bevy 0.20.1 dependency graph compiles
//! and the first real architectural slice — two OS windows, each with its
//! own camera, `RenderLayers` selecting what each camera draws — lands on
//! current 0.20.1 APIs (verified against the vendored crate sources, not
//! memory): capped update modes (60Hz focused / 10Hz unfocused) —
//! reactive-only mode freezes cursor state on Wayland;
//! a camera binds to a window via `Camera::target =
//! RenderTarget::Window(WindowRef::Entity(..))`; `RenderLayers` lives at
//! `bevy::camera::visibility::RenderLayers`, outside the prelude; the
//! primary window already exists (WindowPlugin), so the player window is
//! the one extra spawn.

use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    prelude::*,
    window::{PrimaryWindow, WindowLevel, WindowRef},
    winit::WinitSettings,
};

mod cam;
mod chrome;
mod draft;
mod fog;
mod grade;
mod input;
mod mapload;
mod mirror;
mod overlay;
mod session;
mod theme;

/// Registers the embedded fog shader asset.
struct FogShaderPlugin;
impl bevy::app::Plugin for FogShaderPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        fog::register_fog_shader(app);
    }
}

/// Registers the embedded imported-map grading shader (plan §3.3).
struct GradeShaderPlugin;
impl bevy::app::Plugin for GradeShaderPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        grade::register_grade_shader(app);
    }
}

/// Registers the embedded draft-map SDF shader (plan §3.3 tier 1).
struct DraftShaderPlugin;
impl bevy::app::Plugin for DraftShaderPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        draft::register_draft_shader(app);
    }
}

/// The DM cockpit sees layers 0+1; the player window sees layer 0 only.
/// (`RenderLayers::with` is not const in 0.20.1, so the DM mask is a fn.)
pub const TABLE_LAYER: RenderLayers = RenderLayers::layer(0);

/// DM-only layer (the players' camera mask excludes it): hover
/// previews, hidden-token markers, cockpit annotations.
pub const DM_LAYER: RenderLayers = RenderLayers::layer(1);

/// Player-only layer (the DM cockpit camera mask excludes it): the
/// opaque fog void quad. Without its own layer the DM would render
/// the player void under its own scrim and lose map readability.
pub const PLAYER_LAYER: RenderLayers = RenderLayers::layer(2);

fn dm_layers() -> RenderLayers {
    RenderLayers::layer(0).with(1)
}

fn player_layers() -> RenderLayers {
    RenderLayers::layer(0).with(2)
}

fn main() {
    let campaign_dir = std::path::Path::new("scratch/vtt-local");
    let session =
        session::LocalSession::spawn(campaign_dir).expect("local session actor starts");
    App::new()
        // Capped updates, not fully reactive: on Wayland, winit only
        // dispatches pointer events when a frame is drawn, so a
        // reactive app freezes hover/cursor state until something
        // forces a redraw (focus, resize). Focused: Continuous
        // (vsync caps it at the refresh rate) — Reactive's wait
        // timer goes stale under niri when a window scrolls/moves
        // (upstream winit/niri bookkeeping bug: the window stays
        // pinned at the unfocused fps limit until a focus switch
        // re-fires events; size-dependent, resize does not heal
        // it). Unfocused: 10Hz low-power (the HDMI-TV / Discord
        // screen-share case).
        .insert_resource(WinitSettings {
            focused_mode: bevy::winit::UpdateMode::Continuous,
            unfocused_mode: bevy::winit::UpdateMode::reactive_low_power(
                std::time::Duration::from_secs_f64(1.0 / 10.0),
            ),
        })
        .add_plugins(DefaultPlugins)
        .add_plugins(bevy::sprite_render::Material2dPlugin::<fog::FogMaterial>::default())
        .add_plugins(bevy::sprite_render::Material2dPlugin::<fog::FogDmMaterial>::default())
        .add_plugins(bevy::sprite_render::Material2dPlugin::<grade::BackdropMaterial>::default())
        .add_plugins(bevy::sprite_render::Material2dPlugin::<draft::DraftMaterial>::default())
        .add_plugins(FogShaderPlugin)
        .add_plugins(GradeShaderPlugin)
        .add_plugins(DraftShaderPlugin)
        .insert_resource(session)
        .insert_resource(theme::ActiveTheme::default())
        .insert_resource(theme::ThemeChanged::default())
        .insert_resource(grade::GradeState::from_env())
        .insert_resource(session::LocalTable {
            encounter: blackletter_protocol::ids::EncounterId::new_v4(),
        })
        .insert_resource(cam::TableCamera::default())
        .insert_resource(cam::DmCamera::default())
        .insert_resource(cam::FocusAnchor::default())
        .insert_resource(input::InputMode::Table)
        .insert_resource(input::Selection::default())
        .insert_resource(input::MovePreview::default())
        .insert_resource(input::PreviewChanged::default())
        .insert_resource(draft::DraftState::default())
        .insert_resource(draft::DraftChanged::default())
        .insert_resource(fog::FogState::new_all_fogged())
        .insert_resource(mapload::TableMap::sketch())
        .insert_resource(fog::FogDirty::default())
        // spawn_table queries the player window entity: order matters.
        .add_systems(Startup, (spawn_player_window, spawn_table).chain())
        // Chrome needs TableCameras from spawn_table.
        .add_systems(Startup, chrome::spawn_chrome.after(spawn_table))
        // A closed window despawns its Window component (winit's
        // despawn_windows runs in Last); a camera still targeting the
        // dead entity panics the renderer's extractor. Drop those
        // cameras in the next Update, before extraction runs.
        .add_systems(Update, (cleanup_dead_cameras, log_window_focus))
        // load_map first: it resizes the fog before spawn_fog builds
        // the texture/quad from FogState.
        .add_systems(Startup, (mapload::load_map, fog::spawn_fog).chain())
        .add_systems(Startup, draft::spawn_draft_quad)
        .add_systems(
            Update,
            // Nested chains: a flat 21-tuple exceeds the 20-tuple
            // .chain() limit; nesting flattens into one total order.
            (
                (
                    input::mode_keys,
                    draft::draft_input,
                    draft::draw_draft_ghost,
                    draft::sync_draft_texture,
                    mirror::sync_tokens,
                    mirror::apply_outcomes,
                    mirror::ping_visuals,
                    input::undo_and_pull,
                    input::ping_key,
                    input::hover_preview,
                    input::click_actions,
                    input::draw_preview,
                    overlay::draw_selection,
                    overlay::readout_pill,
                    fog::reveal_keys,
                    fog::sight_toggle_key,
                )
                    .chain(),
                (
                    fog::sync_fog_texture,
                    grade::grade_toggle,
                    theme::theme_cycle,
                    chrome::retheme_chrome,
                    chrome::sync_tray,
                    cam::camera_input,
                    cam::apply_camera,
                    // Last in the chain: rails read this frame's view.
                    // (The .chain() ordering supplies the edge — an
                    // explicit .after() inside a chain contradicts the
                    // chain's own set relationships and panics the
                    // schedule at init.)
                    chrome::sync_rails,
                )
                    .chain(),
            )
                .chain(),
        )
        .add_systems(Update, name_dm_window.run_if(run_once))
        .run();
}

/// The primary window (spawned by WindowPlugin) becomes the DM cockpit;
/// one extra window is the spoiler-free player output (HDMI TV / Discord
/// capture).
fn spawn_player_window(mut commands: Commands) {
    commands.spawn((
        Window {
            title: "Blackletter Table — Players".into(),
            ..default()
        },
        PlayerWindow,
    ));
}

/// Marks the second window so camera binding can tell it from the
/// primary (DM) window without positional assumptions.
#[derive(Component)]
pub struct PlayerWindow;

/// A window the WM has asked to close: winit marks it `ClosingWindow`
/// during event handling, then despawns it in `Last` — after this
/// Update runs and before the renderer extracts. Cameras still
/// targeting it would panic the extractor ("RenderTarget::Window
/// missing"), so drop them while the window is merely closing.
fn cleanup_dead_cameras(
    mut commands: Commands,
    cams: Query<(Entity, &RenderTarget), With<Camera>>,
    closing: Query<(), With<bevy::window::ClosingWindow>>,
    chrome: Query<(Entity, &bevy::ui::UiTargetCamera), With<crate::chrome::ChromeRoot>>,
) {
    for (cam, target) in cams.iter() {
        if let RenderTarget::Window(WindowRef::Entity(w)) = *target
            && closing.get(w).is_ok()
        {
            info!("window {w:?} closing: despawning its camera {cam:?}");
            commands.entity(cam).despawn();
            // Chrome targeted at the dead camera goes with it.
            for (root, ui_cam) in chrome.iter() {
                if ui_cam.entity() == cam {
                    commands.entity(root).despawn();
                }
            }
        }
    }
}

/// One scene, two cameras: each window gets its own camera, and the
/// layer mask is what keeps DM-only entities out of the player view.
/// Entities *without* a `RenderLayers` component belong to layer 0 and
/// render on every camera whose mask includes it.
fn spawn_table(
    mut commands: Commands,
    dm: Single<Entity, (With<PrimaryWindow>, Without<PlayerWindow>)>,
    player: Single<Entity, With<PlayerWindow>>,
) {
    let (dm, player) = (*dm, *player);

    let dm_cam = commands.spawn((
        Camera2d,
        Camera {
            order: 0,
            ..default()
        },
        // 0.20: the render target is its own component, not a Camera field.
        RenderTarget::Window(WindowRef::Entity(dm)),
        dm_layers(),
    )).id();
    let player_cam = commands.spawn((
        Camera2d,
        Camera {
            order: 1,
            ..default()
        },
        RenderTarget::Window(WindowRef::Entity(player)),
        player_layers(),
    )).id();
    commands.insert_resource(chrome::TableCameras { dm: dm_cam, player: player_cam });
}

/// Log OS-level focus changes per window (the user asked for this to
/// debug the niri/Wayland focus behavior; cheap and event-driven).
fn log_window_focus(
    mut ev: bevy::ecs::message::MessageReader<bevy::window::WindowFocused>,
    windows: Query<&Window>,
) {
    for e in ev.read() {
        let kind = windows
            .get(e.window)
            .map(|w| {
                if w.title.contains("DM") {
                    "dm"
                } else {
                    "player"
                }
            })
            .unwrap_or("unknown");
        bevy::log::info!(
            "focus: {kind} window {} (entity {:?})",
            if e.focused { "focused" } else { "unfocused" },
            e.window
        );
    }
}

/// Title the primary window as the cockpit. `AlwaysOnTop` is deliberate
/// for the single-monitor dev case; the dual-display target unsets it.
fn name_dm_window(mut q: Query<&mut Window, With<PrimaryWindow>>) {
    if let Ok(mut w) = q.single_mut() {
        w.title = "Blackletter Table — DM".into();
        w.window_level = WindowLevel::AlwaysOnTop;
    }
}
