//! View-As preview (plan §Visibility Model: hotkey cycles live
//! `DM / PublicScreen / Player` views). The DM cockpit normally
//! renders the `Full` tier (truth + decoy annotation); View-As
//! re-renders the table AS a chosen viewer tier — the same
//! `policy::hp_policy` the wire uses, applied locally. Zero-leak
//! stays intact: this is the DM's own screen previewing what a
//! viewer WOULD see; nothing crosses the wire.
//!
//! `m` cycles the preview (the plan's `V` is taken by the fog
//! sight toggle; the user chose "a free key" — `m` for mask).

use bevy::prelude::*;

use blackletter_protocol::view::HpView;
use blackletter_table::policy::{self, Viewer};

use crate::chrome::col;
use crate::mirror::TokenView;
use crate::theme::{ActiveTheme, UiFonts};

/// The viewer tier the cockpit is currently previewing. `None` =
/// the DM's own tier (no preview).
/// Owns the View-As preview tier (DM cockpit only).
pub struct ViewAsPlugin;

impl bevy::app::Plugin for ViewAsPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.init_resource::<ViewAs>();
    }
}

#[derive(Resource, Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum ViewAs {
    #[default]
    Dm,
    PublicScreen,
    /// A generic player seat (the local app has one player window;
    /// "Player A" — no per-session identity yet).
    Player,
}

impl ViewAs {
    const ORDER: [ViewAs; 3] = [ViewAs::Dm, ViewAs::PublicScreen, ViewAs::Player];

    fn next(self) -> Self {
        let i = Self::ORDER.iter().position(|v| *v == self).unwrap_or(0);
        Self::ORDER[(i + 1) % Self::ORDER.len()]
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ViewAs::Dm => "DM",
            ViewAs::PublicScreen => "PublicScreen",
            ViewAs::Player => "Player",
        }
    }

    #[must_use]
    pub fn previewing(self) -> bool {
        self != ViewAs::Dm
    }
}

/// `m` (Table mode): cycle the View-As preview tier.
pub fn view_as_key(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut view: ResMut<ViewAs>,
) {
    if *mode != crate::input::InputMode::Table || !keys.just_pressed(KeyCode::KeyM) {
        return;
    }
    *view = view.next();
}

/// Decoy authoring (Table mode, token selected): `h` authors the
/// mask at full HP (the plan's `42/42` — the classic "looks
/// unharmed" decoy); `Shift+H` clears it. (`d` is camera-pan in
/// Table mode, so the mask key is `h` — "hide HP".) The command goes through
/// the actor (WAL row, replay reconstructs the mask); the local
/// mirror updates from the `DecoySet` body.
pub fn decoy_keys(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    selection: Res<crate::input::Selection>,
    tokens: Query<&crate::mirror::TokenView>,
    session: Res<crate::session::LocalSession>,
) {
    if *mode != crate::input::InputMode::Table || !keys.just_pressed(KeyCode::KeyH) {
        return;
    }
    let Some(id) = selection.token else { return };
    let Some(t) = tokens.iter().find(|v| v.id == id) else {
        return;
    };
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let decoy = if shift {
        None
    } else {
        // Full-HP mask: the token's max, at max. (A custom number
        // is an inspector-drawer affordance; the key is the
        // one-press default the plan's example uses.)
        Some((t.hp_max, t.hp_max))
    };
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        blackletter_protocol::commands::ClientCommand {
            op_id: blackletter_protocol::ids::OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: blackletter_protocol::commands::CommandPayload::SetDecoy { token: id, decoy },
        },
    ));
}

/// The HP the current preview tier resolves for a token (the same
/// policy function the wire projection uses — one source of truth).
/// `own` is false for every token: the DM previewing a player seat
/// sees OTHER tokens through that seat's policy (their own sheet is
/// the player's own concern, not the preview's).
#[must_use]
pub fn preview_hp(view: ViewAs, t: &TokenView) -> HpView {
    let truth = policy::HpTruth {
        current: t.hp_current,
        max: t.hp_max,
    };
    let decoy = t
        .decoy_hp
        .map(|(c, m)| policy::HpTruth { current: c, max: m });
    let viewer = match view {
        ViewAs::Dm => {
            return HpView::Number {
                current: truth.current,
                max: truth.max,
            };
        }
        ViewAs::PublicScreen => Viewer::PublicScreen,
        ViewAs::Player => Viewer::Player(blackletter_protocol::ids::SessionId::new_v4()),
    };
    policy::render_hp(&policy::hp_policy(&viewer, false, truth, decoy))
}

/// The preview banner: what tier is active, and (when previewing)
/// a reminder that this is the DM's screen, not the wire.
#[derive(Component)]
pub struct ViewAsBanner;

pub fn view_as_banner(
    view: Res<ViewAs>,
    inspector: Res<crate::chrome::InspectorOpen>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut last: Local<Option<(ViewAs, bool)>>,
    mut commands: Commands,
    banners: Query<Entity, With<ViewAsBanner>>,
) {
    // The dock side depends on the inspector drawer too: re-dock
    // when it opens/closes, not just when the tier cycles.
    if *last == Some((*view, inspector.0)) {
        return;
    }
    *last = Some((*view, inspector.0));
    for e in banners.iter() {
        commands.entity(e).despawn();
    }
    if !view.previewing() {
        return;
    }
    let p = &theme.palette;
    // Dock clear of the inspector drawer: with the drawer open the
    // right edge belongs to ROOM INSPECTOR, so the banner sits just
    // left of it (reviewer: the banner sat on the panel header).
    let right = if inspector.0 {
        crate::chrome::INSPECTOR_PX + 12.0
    } else {
        12.0
    };
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(right),
                top: Val::Px(crate::chrome::TOP_BAR_PX + 8.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(col(p.surface)),
            BorderColor::all(col(p.info)),
            ViewAsBanner,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .with_child((
            Text::new(format!("view-as: {} (preview only)", view.label())),
            TextFont {
                font: fonts.prose.clone().into(),
                font_size: bevy::text::FontSize::Px(13.0),
                ..default()
            },
            TextColor(col(p.info)),
        ));
}

/// The inspector's selected-token line, tier-aware: the DM tier
/// shows the plan's `7/42 [decoy: 42/42]` annotation; a preview
/// tier shows exactly what that viewer's wire would carry (a band
/// label or the decoy number — never the truth plus a note).
#[must_use]
pub fn selected_hp_text(view: ViewAs, t: &TokenView) -> String {
    match view {
        ViewAs::Dm => {
            let truth = policy::HpTruth {
                current: t.hp_current,
                max: t.hp_max,
            };
            policy::dm_annotate(
                truth,
                t.decoy_hp
                    .map(|(c, m)| policy::HpTruth { current: c, max: m }),
            )
        }
        _ => match preview_hp(view, t) {
            HpView::Number { current, max } => format!("{current}/{max}"),
            HpView::Band { label } => label,
            HpView::Hidden => "hidden".into(),
        },
    }
}
