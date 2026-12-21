//! Blackletter Table — the native Bevy tabletop app (VTT plan Phase 2).
//!
//! Crate skeleton: it exists so the Bevy 0.20.1 dependency graph compiles
//! and the first real architectural slice — two OS windows, each with its
//! own camera, `RenderLayers` selecting what each camera draws — lands on
//! current 0.20.1 APIs (verified against the vendored crate sources, not
//! memory): `WinitSettings::desktop_app()` for event-driven idle windows;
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

/// The DM cockpit sees layers 0+1; the player window sees layer 0 only.
/// (`RenderLayers::with` is not const in 0.20.1, so the DM mask is a fn.)
const TABLE_LAYER: RenderLayers = RenderLayers::layer(0);

fn dm_layers() -> RenderLayers {
    RenderLayers::layer(0).with(1)
}

fn main() {
    App::new()
        // Event-driven: idle windows cost ~0 CPU (the HDMI-TV / Discord
        // screen-share case runs for hours without a redraw budget).
        .insert_resource(WinitSettings::desktop_app())
        .add_plugins(DefaultPlugins)
        .add_systems(Startup, spawn_player_window)
        .add_systems(Update, (name_dm_window, spawn_table).chain().run_if(run_once))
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
struct PlayerWindow;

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

    commands.spawn((
        Camera2d,
        Camera {
            order: 0,
            ..default()
        },
        // 0.20: the render target is its own component, not a Camera field.
        RenderTarget::Window(WindowRef::Entity(dm)),
        dm_layers(),
    ));
    commands.spawn((
        Camera2d,
        Camera {
            order: 1,
            ..default()
        },
        RenderTarget::Window(WindowRef::Entity(player)),
        TABLE_LAYER,
    ));

    // Shared table content (layer 0): both windows draw this.
    commands.spawn((
        Sprite::from_color(Color::srgb(0.10, 0.12, 0.16), Vec2::new(640., 480.)),
        Transform::from_xyz(0., 0., 0.),
        TABLE_LAYER,
    ));
    // DM-only marker (layer 1): the hidden trap the players never see.
    commands.spawn((
        Sprite::from_color(Color::srgb(0.75, 0.35, 0.10), Vec2::new(48., 48.)),
        Transform::from_xyz(120., 0., 1.),
        RenderLayers::layer(1),
    ));
}

/// Title the primary window as the cockpit. `AlwaysOnTop` is deliberate
/// for the single-monitor dev case; the dual-display target unsets it.
fn name_dm_window(mut q: Query<&mut Window, With<PrimaryWindow>>) {
    if let Ok(mut w) = q.single_mut() {
        w.title = "Blackletter Table — DM".into();
        w.window_level = WindowLevel::AlwaysOnTop;
    }
}
