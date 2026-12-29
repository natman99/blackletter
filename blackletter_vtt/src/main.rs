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
//! primary window already exists (WindowPlugin) — the player window is
//! opt-in via the tray button (`player_window` module).

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    prelude::*,
    window::{PrimaryWindow, WindowRef},
    winit::WinitSettings,
};

mod cam;
mod chrome;
mod config;
mod draft;
mod fog;
mod grade;
mod input;
mod log;
mod mapload;
mod mirror;
mod overlay;
mod player_window;
mod rolls;
mod session;
mod theme;
mod viewas;
mod zones;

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
    let cfg = config::TableConfig::discover();
    // Layered corpus (vendored SRD + config packs, CLI precedence):
    // the actor resolves zone rows against it, so authored zone tags
    // land server-side. A load failure is not fatal — the table runs
    // with an empty corpus (zones become DM-authored) and warns.
    let corpus = match blackletter_server::reload::CorpusHandle::load_layered(&cfg.packs) {
        Ok(h) => h,
        Err(e) => {
            warn!("corpus load failed ({e}); zones will be DM-authored only");
            blackletter_server::reload::CorpusHandle::default()
        }
    };
    let session = session::LocalSession::spawn(campaign_dir, corpus.clone())
        .expect("local session actor starts");
    // Frame-rate toggle: default is the battery-friendly 60Hz focused
    // cap; `--uncapped` (or BLACKLETTER_UNCAPPED=1) restores the
    // uncapped Continuous loop. The niri offscreen throttle is owned
    // by Mailbox present mode, so the cap is safe to keep.
    let uncapped = std::env::args().any(|a| a == "--uncapped")
        || std::env::var_os("BLACKLETTER_UNCAPPED").is_some_and(|v| v != "0");
    App::new()
        // Capped updates, not fully reactive: on Wayland, winit only
        // dispatches pointer events when a frame is drawn, so a
        // reactive app freezes hover/cursor state until something
        // forces a redraw (focus, resize). Focused: Reactive capped
        // at 60Hz — the cap was lifted once (df86ef8) chasing the
        // niri stale-timer bug, but that was the wrong lever: the
        // present mode (Mailbox, cda8470) is what kills niri's
        // offscreen throttle, not an uncapped loop. With Mailbox
        // there is no vsync brake, so Continuous now means
        // genuinely uncapped — battery-hostile. `--uncapped` opts
        // back in for max frame rate / lowest latency. Unfocused:
        // 10Hz low-power (the HDMI-TV / Discord screen-share case).
        .insert_resource(WinitSettings {
            focused_mode: if uncapped {
                bevy::winit::UpdateMode::Continuous
            } else {
                bevy::winit::UpdateMode::reactive(std::time::Duration::from_secs_f64(1.0 / 60.0))
            },
            unfocused_mode: bevy::winit::UpdateMode::reactive_low_power(
                std::time::Duration::from_secs_f64(1.0 / 10.0),
            ),
        })
        // Asset root pinned to the crate's assets/ dir (fonts, icon
        // PNGs): the default is CWD-relative, and the run script's
        // CWD is not guaranteed (the binary lives in target/debug).
        .add_plugins(
            DefaultPlugins.set(bevy::asset::AssetPlugin {
                file_path: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("assets")
                    .to_string_lossy()
                    .into_owned(),
                ..default()
            }),
        )
        .add_plugins(bevy::sprite_render::Material2dPlugin::<fog::FogMaterial>::default())
        .add_plugins(bevy::sprite_render::Material2dPlugin::<fog::FogDmMaterial>::default())
        .add_plugins(bevy::sprite_render::Material2dPlugin::<
            grade::BackdropMaterial,
        >::default())
        .add_plugins(bevy::sprite_render::Material2dPlugin::<draft::DraftMaterial>::default())
        .add_plugins(FogShaderPlugin)
        .add_plugins(GradeShaderPlugin)
        .add_plugins(DraftShaderPlugin)
        .insert_resource(session)
        .insert_resource(cfg.clone())
        .insert_resource(theme::ActiveTheme::from_name(&cfg.theme))
        .insert_resource(theme::ThemeChanged::default())
        // The void outside the map is the theme's `bg` (plan §2.2:
        // solid bg outside the dungeon). `t` re-pushes it.
        .insert_resource(bevy::camera::ClearColor(chrome::col(
            theme::ActiveTheme::from_name(&cfg.theme).palette.bg,
        )))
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
        .insert_resource(chrome::InspectorOpen::default())
        .insert_resource(draft::DraftState::default())
        .insert_resource(draft::DraftChanged::default())
        .insert_resource(fog::FogState::new_all_fogged())
        .insert_resource(mapload::TableMap::sketch())
        .insert_resource(fog::FogDirty::default())
        .insert_resource(zones::ZoneState::default())
        .insert_resource(rolls::ReactionMenu::default())
        .insert_resource(rolls::ReactionSlots::default())
        .insert_resource(chrome::CheatSheet::default())
        .insert_resource(log::TableLog::default())
        .insert_resource(log::LogOpen(false))
        .insert_resource(log::LogHighlight::default())
        .insert_resource(log::LogFilter::default())
        .insert_resource(log::LogHover::default())
        .insert_resource(rolls::ReactionTarget::default())
        .insert_resource(viewas::ViewAs::default())
        .insert_resource(rolls::CorpusRes(corpus))
        .insert_resource(mirror::ZoneMirror::default())
        .insert_resource(mirror::ZoneMaterials::default())
        .insert_resource(log::LogJump::default())
        // The player window is opt-in (tray button), so startup
        // spawns only the DM cockpit window + camera.
        .add_systems(Startup, spawn_table)
        .add_systems(Startup, theme::load_fonts)
        // Chrome needs TableCameras from spawn_table (and the fonts).
        .add_systems(
            Startup,
            chrome::spawn_chrome
                .after(spawn_table)
                .after(theme::load_fonts),
        )
        // A closed window despawns its Window component (winit's
        // despawn_windows runs in Last); a camera still targeting the
        // dead entity panics the renderer's extractor. Drop those
        // cameras in the next Update, before extraction runs.
        .add_systems(Update, cleanup_dead_cameras)
        // The tray button's Activate -> player window.
        .add_observer(player_window::on_player_button)
        // The top bar's panel-toggle button -> the inspector drawer.
        .add_observer(chrome::on_panel_toggle)
        // Initiative-rail row clicks select their token.
        .add_observer(chrome::on_init_row_activate)
        // Draft tray brush buttons -> brush selection.
        .add_observer(chrome::on_brush_button)
        // Reaction-menu buttons -> ResolveReaction against the newest card.
        .add_observer(rolls::on_reaction_button)
        .add_observer(log::on_log_row)
        .add_observer(log::on_log_pill)
        .add_observer(log::on_log_star)
        .add_observer(log::on_log_pointer_over)
        .add_observer(log::on_log_pointer_out)
        // load_map first: it resizes the fog before spawn_fog builds
        // the texture/quad from FogState, and it fills TableMap's
        // blocked cells before spawn_draft_quad seeds the SDF from
        // them (imported walls get the cap/bevel/hairline mass).
        .add_systems(
            Startup,
            (mapload::load_map, fog::spawn_fog, draft::spawn_draft_quad).chain(),
        )
        .add_systems(Startup, mirror::build_zone_materials)
        .add_systems(
            Update,
            // Nested chains: a flat 21-tuple exceeds the 20-tuple
            // .chain() limit; nesting flattens into one total order.
            (
                (
                    (
                        (
                            input::mode_keys,
                            input::mode_switch_cleanup,
                            input::turn_anchor,
                            draft::draft_input,
                            draft::draw_draft_ghost,
                            draft::sync_draft_texture,
                            mirror::sync_tokens,
                            mirror::apply_outcomes,
                            mirror::ping_visuals,
                            input::undo_and_pull,
                            input::ping_key,
                        )
                            .chain(),
                        (
                            input::light_key,
                            input::hover_preview,
                            input::click_actions,
                            input::draw_preview,
                            zones::zone_keys,
                            zones::end_zone_key,
                            zones::concentration_keys,
                            rolls::roll_key,
                            rolls::reaction_menu_key,
                            rolls::reaction_slot_keys,
                            viewas::view_as_key,
                            viewas::decoy_keys,
                            zones::draw_zone_ghost,
                            overlay::draw_selection,
                        )
                            .chain(),
                    )
                        .chain(),
                    (
                        overlay::draw_turn_anchor,
                        overlay::readout_pill,
                        fog::reveal_keys,
                        fog::sight_toggle_key,
                        zones::conc_banner,
                        rolls::reaction_menu,
                        viewas::view_as_banner,
                        chrome::cheat_overlay,
                        log::sync_log_panel,
                    )
                        .chain(),
                )
                    .chain(),
                (
                    fog::sync_fog_texture,
                    grade::grade_toggle,
                    theme::theme_cycle,
                    mirror::zone_theme_sync,
                    chrome::retheme_chrome,
                    chrome::sync_tray,
                    chrome::inspector_key,
                    chrome::cheat_key,
                    log::log_key,
                    log::log_toast,
                    log::log_hover_visuals,
                    chrome::sync_init_rail,
                    chrome::sync_inspector,
                    cam::camera_input,
                    cam::apply_camera,
                    player_window::sync_player_cam,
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

/// Marks the opt-in player window so camera binding can tell it from
/// the primary (DM) window without positional assumptions.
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

/// One scene, up to two cameras: each window gets its own camera,
/// and the layer mask is what keeps DM-only entities out of the
/// player view. Entities *without* a `RenderLayers` component belong
/// to layer 0 and render on every camera whose mask includes it.
/// The player window is opt-in (plan: HDMI TV / Discord capture is
/// not always wanted), so only the DM camera exists at startup;
/// `player_window` adds the rest on the tray button.
fn spawn_table(mut commands: Commands, dm: Single<Entity, With<PrimaryWindow>>) {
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
    commands.insert_resource(chrome::TableCameras {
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
