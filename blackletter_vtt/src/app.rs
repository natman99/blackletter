//! App shell: the render-layer contract, the DM window bootstrap, and
//! the frame pipeline. Everything domain-shaped lives in its module's
//! `Plugin` (each registers its own resources, systems, observers,
//! and shaders); `main` just composes them.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    prelude::*,
    window::{PrimaryWindow, WindowRef},
    winit::WinitSettings,
};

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

pub fn dm_layers() -> RenderLayers {
    RenderLayers::layer(0).with(1)
}

pub fn player_layers() -> RenderLayers {
    RenderLayers::layer(0).with(2)
}

/// Marks a window the WM has asked to close: winit marks it
/// `ClosingWindow` during event handling, then despawns it in `Last`
/// — after Update runs and before the renderer extracts. Cameras
/// still targeting it would panic the extractor
/// ("RenderTarget::Window missing"), so drop them while the window
/// is merely closing.
pub fn cleanup_dead_cameras(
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

/// One scene, up to two cameras: each window gets its own camera,
/// and the layer mask is what keeps DM-only entities out of the
/// player view. Entities *without* a `RenderLayers` component belong
/// to layer 0 and render on every camera whose mask includes it.
/// The player window is opt-in (plan: HDMI TV / Discord capture is
/// not always wanted), so only the DM camera exists at startup;
/// `player_window` adds the rest on the tray button.
pub(crate) fn spawn_dm_camera(mut commands: Commands, dm: Single<Entity, With<PrimaryWindow>>) {
    let dm = *dm;

    let dm_cam = commands
        .spawn((
            Camera2d,
            Camera {
                order: 0,
                ..default()
            },
            // 0.20: the render target is its own component, not a Camera field.
            RenderTarget::Window(WindowRef::Entity(dm)),
            dm_layers(),
        ))
        .id();
    commands.insert_resource(crate::chrome::TableCameras {
        dm: dm_cam,
        player: None,
    });
}

/// Title the primary window as the cockpit and pick its present mode.
/// (No `AlwaysOnTop`: the WM stacking is the user's; the flag fought
/// the tiling compositor.)
///
/// Mailbox kills niri's offscreen throttling under Continuous mode:
/// Fifo's blocking `get_current_texture` parks the render loop on
/// vblank, and an offscreen/occluded niri window loses that cadence,
/// stalling frame pacing. Bevy 0.20.1's swapchain chooser
/// (`bevy_render::view::window::present_mode`) resolves unsupported
/// modes through a fallback chain — Mailbox -> Immediate -> Fifo —
/// and logs the downgrade, so a driver without Mailbox support lands
/// on Fifo instead of panicking. (Verified against the vendored
/// 0.20.1 sources, not memory.)
fn name_dm_window(mut q: Query<&mut Window, With<PrimaryWindow>>) {
    if let Ok(mut w) = q.single_mut() {
        w.title = "Blackletter Table — DM".into();
        w.present_mode = bevy::window::PresentMode::Mailbox;
    }
}

/// Frame-rate policy: default is the battery-friendly 60Hz focused
/// cap; `--uncapped` (or BLACKLETTER_UNCAPPED=1) restores the
/// uncapped Continuous loop. The niri offscreen throttle is owned
/// by Mailbox present mode, so the cap is safe to keep.
fn winit_settings() -> WinitSettings {
    let uncapped = std::env::args().any(|a| a == "--uncapped")
        || std::env::var_os("BLACKLETTER_UNCAPPED").is_some_and(|v| v != "0");
    WinitSettings {
        focused_mode: if uncapped {
            bevy::winit::UpdateMode::Continuous
        } else {
            bevy::winit::UpdateMode::reactive(std::time::Duration::from_secs_f64(1.0 / 60.0))
        },
        unfocused_mode: bevy::winit::UpdateMode::reactive_low_power(
            std::time::Duration::from_secs_f64(1.0 / 10.0),
        ),
    }
}

/// Startup ordering, owned by the app shell. Each plugin adds its
/// startup work to one of these sets; the total order lives here so
/// the boot sequence can be read in one place instead of chasing
/// `.after()` edges across fifteen modules.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Boot {
    /// Actor thread + corpus handle (everything talks to the actor).
    Session,
    /// Load the map: resizes the fog, fills blocked cells.
    Map,
    /// Build the fog texture/quad from the (now map-sized) fog state.
    Fog,
    /// Seed the draft SDF from the loaded map's blocked cells.
    Draft,
    /// The DM camera + window title (chrome needs the camera entity).
    Camera,
    /// Font handles (chrome needs them).
    Fonts,
    /// The cockpit chrome, last: it targets the camera and the fonts.
    Chrome,
}

/// Orders the boot sets. Applied after every domain plugin.
pub struct BootOrderPlugin;

impl Plugin for BootOrderPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(
            Startup,
            (
                Boot::Session,
                Boot::Map,
                (Boot::Fog, Boot::Draft, Boot::Camera, Boot::Fonts).chain(),
                Boot::Chrome,
            )
                .chain(),
        );
    }
}

/// The window/frame plugin: WinitSettings, the DM camera, dead-window
/// camera cleanup, and the window title/present mode.
pub struct TableWindowPlugin;

impl Plugin for TableWindowPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(winit_settings())
            .add_systems(Startup, spawn_dm_camera.in_set(Boot::Camera))
            .add_systems(Update, cleanup_dead_cameras)
            .add_systems(Update, name_dm_window.run_if(run_once));
    }
}

/// The ordered Update pipeline. Kept in one place so a plugin's
/// systems can be traced against the frame order; nested chains
/// flatten into one total order (a flat 21-tuple exceeds the
/// 20-tuple `.chain()` limit).
pub struct FramePipelinePlugin;

impl Plugin for FramePipelinePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                (
                    (
                        (
                            // Ownership first: every DM-side input
                            // system below gates on it (run_if), so
                            // keys typed into the player window
                            // never drive the cockpit. camera_input
                            // is the deliberate exception: it routes
                            // keys to the focused window's view.
                            crate::input::track_input_owner,
                            crate::input::mode_keys.run_if(crate::input::dm_owns_keyboard),
                            crate::input::mode_switch_cleanup,
                            crate::input::turn_anchor,
                            crate::draft::draft_input.run_if(crate::input::dm_owns_keyboard),
                            crate::draft::draw_draft_ghost,
                            crate::draft::sync_draft_texture,
                            crate::mirror::sync_tokens,
                            crate::mirror::apply_outcomes,
                            crate::mirror::ping_visuals,
                            crate::input::undo_key.run_if(crate::input::dm_owns_keyboard),
                            // Focus-routed, not owner-gated: `c`
                            // answers from either window (the player
                            // window rejoins the DM's anchored view).
                            crate::input::pull_key,
                            crate::input::ping_key.run_if(crate::input::dm_owns_keyboard),
                        )
                            .chain(),
                        (
                            crate::input::light_key.run_if(crate::input::dm_owns_keyboard),
                            crate::input::hover_preview.run_if(crate::input::dm_owns_keyboard),
                            crate::input::click_actions.run_if(crate::input::dm_owns_keyboard),
                            // Tether drag: track after the press
                            // armed it (same frame), release after
                            // tracking (the outcome of the gesture).
                            crate::tether::track_drag.run_if(crate::input::dm_owns_keyboard),
                            crate::tether::release_drag.run_if(crate::input::dm_owns_keyboard),
                            crate::input::draw_preview,
                            crate::zones::zone_keys.run_if(crate::input::dm_owns_keyboard),
                            crate::zones::end_zone_key.run_if(crate::input::dm_owns_keyboard),
                            crate::zones::concentration_keys.run_if(crate::input::dm_owns_keyboard),
                            crate::rolls::roll_key.run_if(crate::input::dm_owns_keyboard),
                            crate::viewas::view_as_key.run_if(crate::input::dm_owns_keyboard),
                            crate::viewas::decoy_keys.run_if(crate::input::dm_owns_keyboard),
                            crate::zones::draw_zone_ghost,
                            crate::zones::draw_distance_finder,
                            crate::overlay::draw_focus_ring,
                        )
                            .chain(),
                    )
                        .chain(),
                    (
                        crate::overlay::draw_turn_anchor,
                        crate::overlay::draw_sightline,
                        crate::overlay::readout_pill,
                        crate::fog::reveal_keys.run_if(crate::input::dm_owns_keyboard),
                        crate::fog::sight_toggle_key.run_if(crate::input::dm_owns_keyboard),
                        crate::zones::conc_banner,
                        crate::viewas::view_as_banner,
                        crate::chrome::cheat_overlay,
                        crate::log::sync_log_panel,
                    )
                        .chain(),
                )
                    .chain(),
                (
                    crate::fog::sync_fog_texture,
                    crate::grade::grade_toggle.run_if(crate::input::dm_owns_keyboard),
                    crate::theme::theme_cycle.run_if(crate::input::dm_owns_keyboard),
                    crate::zone_render::zone_theme_sync,
                    // Zone badges: this block runs after the block
                    // holding apply_outcomes (the outer chain), and
                    // sits after theme_cycle within the block, so
                    // the mirror's zone-set changes and the theme
                    // swap both land before the rebuild reads them.
                    crate::zone_badges::sync_zone_badges,
                    // The tether hairline: after the badges (the
                    // line's origin is the badge's transform) and
                    // after the drag systems set its dirty flag.
                    crate::tether::draw_tether_preview,
                    // Standing tethers: hover-gated hairlines
                    // (caster/badge/line/rail-row). Track first,
                    // draw after (the draw reads the visible set).
                    crate::tether::track_tether_hover,
                    crate::tether::draw_standing_tethers,
                )
                    .chain(),
                (
                    crate::chrome::retheme_chrome,
                    crate::chrome::sync_tray,
                    crate::chrome::inspector_key.run_if(crate::input::dm_owns_keyboard),
                    crate::chrome::cheat_key.run_if(crate::input::dm_owns_keyboard),
                    crate::log::log_key.run_if(crate::input::dm_owns_keyboard),
                    crate::log::log_toast,
                    crate::log::log_hover_visuals,
                    crate::chrome::sync_init_rail,
                    // The sidebar's second section (live zones):
                    // after the creature rows so the rail reads
                    // top-down CREATURES then EFFECTS.
                    crate::chrome::sync_effects_section,
                    crate::chrome::sync_inspector,
                    // The zone brush steals the wheel while it is
                    // open (5 ft per notch): must read the events
                    // before camera_input does, or the camera zooms
                    // while sizing. DM-side: when the player window
                    // owns the keys the system is skipped, its
                    // reader leaves the events for camera_input, and
                    // the wheel zooms the broadcast view instead.
                    crate::zones::zone_wheel_resize.run_if(crate::input::dm_owns_keyboard),
                    crate::cam::camera_input,
                    crate::cam::apply_camera,
                    crate::player_window::sync_player_cam,
                    // Last in the chain: rails read this frame's view.
                    // (The .chain() ordering supplies the edge — an
                    // explicit .after() inside a chain contradicts the
                    // chain's own set relationships and panics the
                    // schedule at init.)
                    crate::chrome::sync_rails,
                )
                    .chain(),
            )
                .chain(),
        );
    }
}
