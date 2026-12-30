//! The opt-in player window (spoiler-free output for an HDMI TV /
//! Discord capture — not everyone wants it, so it is a tray button,
//! not a startup default).
//!
//! The button lives in the DM tray only. Clicking spawns the window
//! + its broadcast camera + chrome; closing it (WM close button)
//! runs the existing `cleanup_dead_cameras` path (camera + chrome
//! go), and `sync_player_cam` nulls `TableCameras::player` once the
//! camera entity is gone — the button then spawns a fresh pair.

use bevy::prelude::*;
use bevy::ui_widgets::{Activate, ActivateOnPress, Button};
use blackletter_theme::Palette;

use crate::chrome::{self, TableCameras};
use crate::theme::ActiveTheme;

/// Marks the opt-in player window so camera binding can tell it from
/// the primary (DM) window without positional assumptions.
#[derive(Component)]
pub struct PlayerWindow;

/// Owns the player-window observer (tray button -> window + camera +
/// chrome).
pub struct PlayerWindowPlugin;

impl bevy::app::Plugin for PlayerWindowPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.add_observer(on_player_button);
    }
}

/// Marks the tray button (the observer filters on it).
#[derive(Component)]
pub struct PlayerWindowButton;

/// Spawn the player window when the tray button fires (the widgets
/// crate's `Button` emits `Activate` on click; it is an `EntityEvent`
/// with no `#[event_target]`, so a global observer sees every
/// widget's Activate and we filter on the button marker).
pub fn on_player_button(
    ev: On<Activate>,
    mut commands: Commands,
    buttons: Query<(), With<PlayerWindowButton>>,
    mut cams: ResMut<TableCameras>,
    live: Query<(), With<Camera>>,
    theme: Res<ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    assets: Res<AssetServer>,
) {
    if buttons.get(ev.entity).is_err() {
        return; // some other widget's Activate
    }
    // Already open and alive: no-op (the button is the only entry
    // point; closing is the WM's close button).
    if cams.player.is_some_and(|c| live.get(c).is_ok()) {
        return;
    }
    let window = commands
        .spawn((
            Window {
                title: "Blackletter Table — Players".into(),
                // Same Mailbox choice as the DM window (see
                // `name_dm_window`): the player window is the one
                // most often scrolled offscreen or left on another
                // workspace for capture, exactly where Fifo's vblank
                // blocking throttles the loop. Unsupported drivers
                // fall back through Immediate to Fifo with a log
                // line (bevy_render's swapchain chooser).
                present_mode: bevy::window::PresentMode::Mailbox,
                ..default()
            },
            PlayerWindow,
        ))
        .id();
    let cam = commands
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                ..default()
            },
            bevy::camera::RenderTarget::Window(bevy::window::WindowRef::Entity(window)),
            crate::app::player_layers(),
        ))
        .id();
    cams.player = Some(cam);
    chrome::spawn_chrome_for(
        &mut commands,
        cam,
        &theme,
        &fonts,
        &assets,
        &chrome::InspectorOpen(false),
        &crate::log::LogOpen(false),
        false,
    );
    info!("player window opened ({window:?}, camera {cam:?})");
}

/// Keep `TableCameras::player` honest: when the player camera is
/// gone (window closed), null it so the button re-enables and
/// chrome/retheme stop touching a dead entity.
pub fn sync_player_cam(mut cams: ResMut<TableCameras>, live: Query<(), With<Camera>>) {
    if cams.player.is_some_and(|c| live.get(c).is_err()) {
        cams.player = None;
    }
}

/// The tray button itself (spawned by chrome for the DM window).
#[must_use]
pub fn tray_button(p: &Palette) -> impl Bundle {
    (
        Node {
            height: Val::Px(18.0),
            padding: UiRect::axes(Val::Px(7.0), Val::Px(2.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Button,
        ActivateOnPress,
        BackgroundColor(chrome::col(p.surface_alt)),
        BorderColor::all(chrome::col(p.border_strong)),
        PlayerWindowButton,
        children![(
            Text::new("player window"),
            TextFont {
                font_size: FontSize::Px(11.0),
                ..default()
            },
            TextColor(chrome::col(p.text_dim)),
        )],
    )
}
