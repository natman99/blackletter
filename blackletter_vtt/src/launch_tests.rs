//! Headless launch tests: the whole plugin composition must boot
//! and run frames without panicking. This is the guard against the
//! engine-level crashes unit tests never see — schedule-init
//! conflicts (e.g. an `.after()` edge inside a `FramePipelinePlugin`
//! chain panics at first run in 0.20.1), systems querying resources
//! no plugin inserted, and camera/window lifetime mistakes.
//!
//! Headless recipe (verified against the vendored 0.20.1 sources,
//! not memory): disable Winit (no window/event loop), Render (no
//! GPU), and audio/gilrs (no ALSA/gamepad probes). `WindowPlugin`
//! still creates the primary window *entity*, so the camera, chrome,
//! and rail boot sets run for real; the Material2d/render plugins
//! guard their `RenderApp` access and no-op without the render
//! sub-app. The map/config discovery is CWD-relative (crate root
//! under `cargo test`), so the boot lands on the deterministic
//! Tactical Sketch fallback — no project-external files.

use bevy::prelude::*;

use crate::app::{BootOrderPlugin, FramePipelinePlugin, TableWindowPlugin};
use crate::{
    cam, chrome, config, draft, fog, grade, input, log, mapload, mirror, player_window, rolls,
    session, theme, viewas, zones,
};

/// The real composition from `main`, minus window/GPU/audio plugins.
/// Keep in lockstep with `main.rs` — that drift is itself a finding.
fn headless_app(campaign_dir: &std::path::Path) -> App {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("assets")
                    .to_string_lossy()
                    .into_owned(),
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::render::RenderPlugin>()
            // The render-side consumers load GPU shaders at build
            // time (their asset types come from RenderPlugin): with
            // no render sub-app they have nothing to do anyway.
            .disable::<bevy::core_pipeline::CorePipelinePlugin>()
            .disable::<bevy::pbr::PbrPlugin>()
            .disable::<bevy::post_process::PostProcessPlugin>()
            .disable::<bevy::gltf::GltfPlugin>()
            .disable::<bevy::sprite_render::SpriteRenderPlugin>()
            .disable::<bevy::ui_render::UiRenderPlugin>()
            .disable::<bevy::gizmos_render::GizmoRenderPlugin>()
            .disable::<bevy::anti_alias::AntiAliasPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>(),
    );
    // Asset stores the disabled render plugins would have initialized
    // but our own boot systems still fill (zone materials).
    app.init_asset::<bevy::sprite_render::ColorMaterial>();
    app.add_plugins(config::ConfigPlugin)
        .add_plugins(theme::ThemePlugin)
        .add_plugins(TableWindowPlugin)
        .add_plugins(session::SessionPlugin {
            campaign_dir: campaign_dir.to_path_buf(),
            corpus: blackletter_server::reload::CorpusHandle::default(),
        })
        .add_plugins(cam::CameraPlugin)
        .add_plugins(input::InputPlugin)
        .add_plugins(mapload::MapLoadPlugin)
        .add_plugins(fog::FogPlugin)
        .add_plugins(grade::GradePlugin)
        .add_plugins(draft::DraftPlugin)
        .add_plugins(mirror::MirrorPlugin)
        .add_plugins(zones::ZonePlugin)
        .add_plugins(rolls::RollsPlugin {
            corpus: blackletter_server::reload::CorpusHandle::default(),
        })
        .add_plugins(log::LogPlugin)
        .add_plugins(viewas::ViewAsPlugin)
        .add_plugins(chrome::ChromePlugin)
        .add_plugins(player_window::PlayerWindowPlugin)
        .add_plugins(BootOrderPlugin)
        .add_plugins(FramePipelinePlugin);
    app
}

#[test]
fn the_cockpit_boots_and_runs_frames_headless() {
    // Single-use probe dir (never the real campaign dir; never in-repo).
    let dir = std::env::temp_dir().join(format!(
        "blackletter-launch-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));

    let mut app = headless_app(&dir);
    // First update: builds the Startup schedule (a Boot-set ordering
    // conflict panics HERE) and runs every boot set in order.
    app.update();
    // Second update: builds the Update pipeline (the FramePipelinePlugin
    // chain's set relationships are checked HERE) and runs a full frame
    // with frame-2 state (Local inits, change ticks) live.
    app.update();

    // The boot chain ran end to end. Reaching these assertions at all
    // means no schedule-init or system panic; the checks pin down that
    // each boot set actually produced its artifact.
    assert!(
        app.world().contains_resource::<session::LocalSession>(),
        "session actor resource missing"
    );
    assert!(
        app.world().contains_resource::<mapload::TableMap>(),
        "table map resource missing"
    );
    let cams = *app.world().resource::<chrome::TableCameras>();
    assert!(
        app.world()
            .get_entity(cams.dm)
            .is_ok_and(|e| e.contains::<Camera>()),
        "DM camera entity missing"
    );
    assert!(cams.player.is_none(), "player window is opt-in");
    // Chrome is the LAST boot set: a ChromeRoot entity means every
    // earlier set (session -> map -> fog/draft/camera/fonts) ran.
    let mut roots = app
        .world_mut()
        .query_filtered::<(), With<chrome::ChromeRoot>>();
    assert!(
        roots.iter(app.world()).next().is_some(),
        "cockpit chrome not spawned"
    );

    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
