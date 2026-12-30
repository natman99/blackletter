//! Blackletter Table — the native Bevy tabletop app (VTT plan Phase 2).
//!
//! Architecture: every domain module owns a `Plugin` (its resources,
//! systems, observers, and embedded shaders). `main` only bootstraps
//! what genuinely needs main: the campaign dir, the layered corpus
//! load (with its not-fatal fallback), and the plugin composition.
//! The frame order lives in `app::FramePipelinePlugin`; the boot
//! order in `app::BootOrderPlugin`.
//!
//! Engine facts this app relies on (verified against the vendored
//! 0.20.1 crate sources, not memory): capped update modes (reactive
//! mode freezes cursor state on Wayland); a camera binds to a window
//! via `RenderTarget::Window(WindowRef::Entity(..))`; `RenderLayers`
//! lives at `bevy::camera::visibility::RenderLayers`, outside the
//! prelude; the primary window already exists (WindowPlugin) — the
//! player window is opt-in via the tray button (`player_window`).

mod app;
mod cam;
mod chrome;
mod config;
mod draft;
mod fog;
mod grade;
mod grammar;
mod input;
mod log;
mod mapload;
mod mirror;
mod overlay;
mod player_window;
mod rolls;
mod session;
mod tether;
mod theme;
mod viewas;
mod zone_badges;
mod zone_render;
mod zones;

#[cfg(test)]
mod launch_tests;

use bevy::{asset::AssetPlugin, prelude::*};

fn main() {
    let campaign_dir = std::path::Path::new("scratch/vtt-local");
    // Layered corpus (vendored SRD + config packs, CLI precedence):
    // the actor resolves zone rows against it, so authored zone tags
    // land server-side. A load failure is not fatal — the table runs
    // with an empty corpus (zones become DM-authored) and warns.
    let cfg = config::TableConfig::discover();
    let corpus = match blackletter_server::reload::CorpusHandle::load_layered(&cfg.packs) {
        Ok(h) => h,
        Err(e) => {
            warn!("corpus load failed ({e}); zones will be DM-authored only");
            blackletter_server::reload::CorpusHandle::default()
        }
    };

    App::new()
        // Asset root pinned to the crate's assets/ dir (fonts, icon
        // PNGs): the default is CWD-relative, and the run script's
        // CWD is not guaranteed (the binary lives in target/debug).
        .add_plugins(
            DefaultPlugins.set(AssetPlugin {
                file_path: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("assets")
                    .to_string_lossy()
                    .into_owned(),
                ..default()
            }),
        )
        // Config first: ThemePlugin reads the palette name from it.
        .add_plugins(config::ConfigPlugin)
        .add_plugins(theme::ThemePlugin)
        .add_plugins(app::TableWindowPlugin)
        .add_plugins(session::SessionPlugin {
            campaign_dir: campaign_dir.to_path_buf(),
            corpus: corpus.clone(),
        })
        .add_plugins(cam::CameraPlugin)
        .add_plugins(input::InputPlugin)
        .add_plugins(mapload::MapLoadPlugin)
        .add_plugins(fog::FogPlugin)
        .add_plugins(grade::GradePlugin)
        .add_plugins(draft::DraftPlugin)
        .add_plugins(mirror::MirrorPlugin)
        .add_plugins(zones::ZonePlugin)
        .add_plugins(zone_badges::ZoneBadgesPlugin)
        .add_plugins(tether::TetherPlugin)
        .add_plugins(rolls::RollsPlugin { corpus })
        .add_plugins(log::LogPlugin)
        .add_plugins(viewas::ViewAsPlugin)
        .add_plugins(chrome::ChromePlugin)
        .add_plugins(player_window::PlayerWindowPlugin)
        // Last: orders the boot sets and installs the frame pipeline
        // (the Update chain references systems registered above).
        .add_plugins(app::BootOrderPlugin)
        .add_plugins(app::FramePipelinePlugin)
        .run();
}
