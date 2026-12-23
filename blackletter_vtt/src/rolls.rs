//! Dice + reaction surface (plan Phase 3: "optional/physical dice
//! modes, Roll Requests, RollCard right-click reaction menus").
//!
//! The actor is the dice: a Digital `RequestRoll` is resolved
//! server-side and the result comes back as a `Roll` body (mirrored
//! into `ZoneMirror::cards`). This module is the DM's cockpit:
//!
//! * `r` requests a Digital d20 for the selected token (the table's
//!   default dice mode; physical modes ride the same card with a
//!   player attestation, Phase 4's player path).
//! * `x` opens the reaction menu: corpus reaction spells (rows whose
//!   casting time says "reaction"), clicked to fire
//!   `ResolveReaction` against the newest card with the selected
//!   token as the payer. The actor verifies the row, spends the
//!   slot, and forces the reroll — the client only names a slug.

use bevy::log::info;
use bevy::prelude::*;

use blackletter_protocol::commands::{ClientCommand, CommandPayload};
use blackletter_protocol::ids::OpId;

use crate::chrome::col;
use crate::input::InputMode;
use crate::mirror::ZoneMirror;
use crate::session::LocalSession;
use crate::theme::{ActiveTheme, UiFonts};

/// `r` (Table mode, token selected): request a Digital d20 for the
/// selected token. No modifier rides the request — the table mirror
/// doesn't hold ability scores; the DM reads the sheet. The card
/// still exists so reaction windows can fire on it.
pub fn roll_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    selection: Res<crate::input::Selection>,
    session: Res<LocalSession>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyR) {
        return;
    }
    let Some(token) = selection.token else { return };
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::RequestRoll {
                spec: blackletter_protocol::rolls::RollSpec {
                    label: "1d20".into(),
                    dice: Some("1d20".into()),
                    bonus: 0,
                    token,
                    against: None,
                },
                method: blackletter_protocol::rolls::RollMethod::Digital,
            },
        },
    ));
}

/// Menu open/closed (Table mode; `x` toggles, Escape closes through
/// the mode-switch cleanup path).
#[derive(Resource, Default)]
pub struct ReactionMenu(pub bool);

/// `x` (Table mode, token selected): toggle the reaction menu.
pub fn reaction_menu_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    selection: Res<crate::input::Selection>,
    mut menu: ResMut<ReactionMenu>,
) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        menu.0 = false;
    }
    if keys.just_pressed(KeyCode::KeyX) && selection.token.is_some() {
        menu.0 = !menu.0;
    }
}

/// The VTT's read handle on the layered corpus (the actor holds its
/// own clone; the server crate stays Bevy-free, so the Resource
/// derive lives here).
#[derive(bevy::prelude::Resource, Clone)]
pub struct CorpusRes(pub blackletter_server::reload::CorpusHandle);

#[derive(Component)]
pub struct ReactionMenuRoot;

#[derive(Component)]
pub struct ReactionButton(pub String);

/// The menu itself: corpus reaction spells, newest-first card line
/// on top. Rebuilt only when the open state, selection, or newest
/// card changes (cheap change key).
#[allow(clippy::too_many_arguments)]
pub fn reaction_menu(
    menu: Res<ReactionMenu>,
    selection: Res<crate::input::Selection>,
    mirror: Res<ZoneMirror>,
    corpus: Res<CorpusRes>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut last: Local<Option<(bool, Option<blackletter_protocol::ids::TokenId>, Option<u128>)>>,
    mut commands: Commands,
    roots: Query<Entity, With<ReactionMenuRoot>>,
) {
    let card_key = mirror.cards.last().map(|c| {
        // A stable-ish identity for the change key: the card's
        // natural/total pair (op ids are random per request, so any
        // change in the visible card counts).
        ((c.natural.unwrap_or(-99) as i128) * 1000 + c.total.unwrap_or(-99) as i128) as u128
    });
    let key = (menu.0, selection.token, card_key);
    if *last == Some(key) {
        return;
    }
    *last = Some(key);
    for e in roots.iter() {
        commands.entity(e).despawn();
    }
    if !menu.0 || selection.token.is_none() {
        return;
    }
    let p = &theme.palette;
    let reactions: Vec<_> = corpus
        .0
        .get()
        .corpus
        .spells
        .iter()
        .filter(|s| s.casting_time.to_ascii_lowercase().contains("reaction"))
        .map(|s| (s.index.clone(), s.name.clone(), s.level))
        .collect();
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(96.0),
                top: Val::Px(88.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(col(p.surface)),
            BorderColor::all(col(p.border_strong)),
            ReactionMenuRoot,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();
    // The card the reactions answer (newest).
    match mirror.cards.last() {
        Some(c) => {
            let line = format!(
                "{}: {}{}",
                c.spec.label,
                c.total.map(|t| t.to_string()).unwrap_or_else(|| "pending".into()),
                if c.crit { " CRIT" } else { "" }
            );
            commands.entity(root).with_child((
                Text::new(line),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: bevy::text::FontSize::Px(12.0),
                    ..default()
                },
                TextColor(col(p.text)),
            ));
        }
        None => {
            commands.entity(root).with_child((
                Text::new("no roll to react to"),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: bevy::text::FontSize::Px(12.0),
                    ..default()
                },
                TextColor(col(p.text_dim)),
            ));
        }
    }
    if reactions.is_empty() {
        commands.entity(root).with_child((
            Text::new("(no reaction spells in the corpus)"),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: bevy::text::FontSize::Px(12.0),
                ..default()
            },
            TextColor(col(p.text_dim)),
        ));
        return;
    }
    for (slug, name, level) in reactions {
        commands.entity(root).with_child((
            Node {
                padding: UiRect::axes(Val::Px(6.0), Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(col(p.surface_alt)),
            bevy::ui_widgets::Button,
            bevy::ui_widgets::ActivateOnPress,
            ReactionButton(slug),
        )).with_child((
            Text::new(format!("{name} (L{level})")),
            TextFont {
                font: fonts.prose.clone().into(),
                font_size: bevy::text::FontSize::Px(13.0),
                ..default()
            },
            TextColor(col(p.text)),
        ));
    }
}

/// A reaction button click fires `ResolveReaction`: selected token
/// pays, newest card is the target. The actor does the real work
/// (verify the row, spend the slot, force the reroll).
pub fn on_reaction_button(
    ev: On<bevy::ui_widgets::Activate>,
    buttons: Query<&ReactionButton>,
    selection: Res<crate::input::Selection>,
    mirror: Res<ZoneMirror>,
    session: Res<LocalSession>,
    mut menu: ResMut<ReactionMenu>,
) {
    let Ok(rb) = buttons.get(ev.entity) else { return };
    let (Some(token), Some(card)) = (selection.token, mirror.cards.last()) else {
        return;
    };
    info!("reaction {} against card {}", rb.0, card.spec_op);
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::ResolveReaction {
                reaction: rb.0.clone(),
                source: token,
                target_op: card.spec_op,
            },
        },
    ));
    menu.0 = false;
}
