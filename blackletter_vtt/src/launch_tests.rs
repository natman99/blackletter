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
    session, tether, theme, viewas, zone_badges, zones,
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
        .add_plugins(zone_badges::ZoneBadgesPlugin)
        .add_plugins(tether::TetherPlugin)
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

/// The player-window hotkey leak (user 2026-12-30): Bevy's
/// `ButtonInput` is ONE global resource fed by whichever window has
/// focus, so keys typed into the broadcast window used to drive the
/// DM's Table systems (grade, fog, undo, mode switches). The fix is
/// The corner-stack regression (user 2026-12-31: sidebar chips
/// overlapping, identical at every window size): the section
/// queries used `&Children`, which an empty container does not have
/// yet, so rows were never parented and became root UI nodes
/// anchored at the window's top-left. This test spawns a token and
/// a zone into the booted cockpit and asserts every rail row is a
/// CHILD of its section container.
#[test]
fn rail_rows_parent_under_their_sections_not_the_window_root() {
    let dir = std::env::temp_dir().join(format!(
        "blackletter-parent-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut app = headless_app(&dir);
    app.update();
    app.update();

    // A token (drives the creature rows) and a zone (drives the
    // effects rows), inserted directly - the mirror's own spawn
    // path needs a live session, and this test is about parenting.
    let token = blackletter_protocol::ids::TokenId::new_v4();
    app.world_mut().spawn((
        crate::mirror::TokenView {
            id: token,
            label: "Skeleton".into(),
            hp_current: 10,
            hp_max: 10,
            decoy_hp: None,
            body_mat: Handle::default(),
            faction: blackletter_table::state::Faction::Hostile,
            order: 0,
            instance: 1,
            instance_label: "S1".into(),
            conditions: vec!["prone".into()],
            light: None,
            faction_str: "hostile",
        },
        Transform::from_xyz(175.0, 225.0, 0.0),
    ));
    {
        let mut m = app.world_mut().resource_mut::<crate::mirror::ZoneMirror>();
        m.zones.push(crate::mirror::ZoneViewData {
            id: blackletter_protocol::ids::ZoneId::new_v4(),
            shape: blackletter_protocol::commands::ZoneShape::Circle {
                center: (3, 4),
                radius_ft: 5,
            },
            role: crate::zone_render::ZoneRole::Hazard,
            label: "Spike Growth".into(),
            hidden: false,
            caster: None,
        });
    }
    // Two more updates: the rails' signature gates see the new
    // roster/zones and rebuild.
    app.update();
    app.update();

    let world = app.world_mut();
    let mut checked = 0;
    // InitRow rows under a CreatureSection.
    {
        let mut q = world.query_filtered::<&ChildOf, With<crate::chrome::InitRow>>();
        for parent in q.iter(world) {
            assert!(
                world
                    .entity(parent.0)
                    .contains::<crate::chrome::CreatureSection>(),
                "creature row parented to a non-section entity"
            );
            checked += 1;
        }
    }
    {
        let mut q = world.query_filtered::<&ChildOf, With<crate::chrome::EffectRow>>();
        for parent in q.iter(world) {
            assert!(
                world
                    .entity(parent.0)
                    .contains::<crate::chrome::EffectsSection>(),
                "effect row parented to a non-section entity"
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 2,
        "expected rows for the token and the zone, saw {checked}"
    );

    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `InputOwner`: `track_input_owner` reads window focus first in the
/// frame, and every DM-side input system gates on
/// `dm_owns_keyboard`. This test pins both directions — a hotkey
/// live while the player window is focused must NOT touch cockpit
/// state, and the same key with the DM window focused must.
#[test]
fn keys_typed_in_the_player_window_do_not_drive_the_cockpit() {
    let dir = std::env::temp_dir().join(format!(
        "blackletter-owner-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut app = headless_app(&dir);
    app.update();
    app.update();

    // Open the broadcast window (focused, as opening it makes it).
    let player = app
        .world_mut()
        .spawn((
            bevy::window::Window {
                title: "probe players".into(),
                focused: true,
                ..default()
            },
            player_window::PlayerWindow,
        ))
        .id();

    // `g` (grade cycle) is a DM-side hotkey with observable state.
    // The press is injected by a PreUpdate system ordered AFTER
    // bevy_input's InputSystems: those systems rebuild ButtonInput
    // from the (double-buffered) KeyboardInput message queue every
    // frame, and a hand-written message lands one rotation late and
    // is consumed once — too fragile to drive a two-phase test. The
    // injector clears first (a held key's press() is a no-op for
    // just_pressed), then presses, so exactly one live-key frame
    // per arming — the same shape a winit-fed frame has.
    app.insert_resource(ProbePress(false));
    app.add_systems(PreUpdate, press_probe_key.after(bevy::input::InputSystems));
    let before = app.world().resource::<grade::GradeState>().mode;

    // Leak direction: player window focused, `g` live -> the
    // cockpit must not react.
    app.world_mut().resource_mut::<ProbePress>().0 = true;
    app.update();
    assert_eq!(
        app.world().resource::<grade::GradeState>().mode,
        before,
        "a hotkey live while the player window is focused must not reach the cockpit"
    );
    assert_eq!(
        *app.world().resource::<input::InputOwner>(),
        input::InputOwner::PlayerWindow,
        "the broadcast window owns the keyboard while focused"
    );

    // Control: focus back on the DM window, same live key -> it
    // lands. (The gate, not the event, is what changes the outcome.)
    app.world_mut()
        .entity_mut(player)
        .get_mut::<bevy::window::Window>()
        .unwrap()
        .focused = false;
    app.world_mut().resource_mut::<ProbePress>().0 = true;
    app.update();
    assert_eq!(
        *app.world().resource::<input::InputOwner>(),
        input::InputOwner::Dm,
        "no focused player window -> the cockpit owns the keyboard"
    );
    assert_ne!(
        app.world().resource::<grade::GradeState>().mode,
        before,
        "the same key lands once the DM window owns the keyboard"
    );

    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One-shot trigger: the test arms it, the injector consumes it
/// (one live-key frame per arming).
#[derive(Resource)]
struct ProbePress(bool);

/// Inject a live `g` into ButtonInput after bevy_input's own
/// systems rebuilt it. Clear first: `press` on an already-held key
/// does not re-arm `just_pressed`.
fn press_probe_key(
    mut press: ResMut<ProbePress>,
    mut keys: ResMut<bevy::input::ButtonInput<KeyCode>>,
) {
    if press.0 {
        // reset (not clear): clear() only empties the just-sets, so
        // a key still in `pressed` from the last arming would make
        // press() a no-op for just_pressed.
        keys.reset(KeyCode::KeyG);
        keys.press(KeyCode::KeyG);
        press.0 = false;
    }
}
