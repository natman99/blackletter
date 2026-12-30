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
            tx_id: None,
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

/// Owns the roll/reaction state. The corpus handle rides in from
/// `main` (the same layered handle the actor got) so the reaction
/// menu can label corpus rows.
pub struct RollsPlugin {
    pub corpus: blackletter_server::reload::CorpusHandle,
}

impl bevy::app::Plugin for RollsPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.init_resource::<ReactionMenu>()
            .init_resource::<ReactionSlots>()
            .init_resource::<ReactionTarget>()
            .insert_resource(CorpusRes(self.corpus.clone()))
            .add_observer(on_reaction_button);
    }
}

/// Menu open/closed (Table mode; `x` toggles, Escape closes through
/// the mode-switch cleanup path).
#[derive(Resource, Default)]
pub struct ReactionMenu(pub bool);

/// Which roll card the menu answers: `Some(op)` when opened from a
/// log row (the user's rule: reactions come from interacting with a
/// roll in the log), `None` = the newest card (`x` shortcut).
#[derive(Resource, Default)]
pub struct ReactionTarget(pub Option<OpId>);

/// `x` (Table mode): toggle the reaction menu (answers the newest
/// roll; the payer follows the card's roller, so no selection is
/// required).
pub fn reaction_menu_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<ReactionMenu>,
    mut target: ResMut<ReactionTarget>,
    // The ? cheat sheet owns Escape with top priority.
    cheat: Res<crate::chrome::CheatSheet>,
) {
    if *mode != InputMode::Table {
        return;
    }
    // The ? cheat sheet owns Escape with top priority (cheat_key
    // also resets the key for later-scheduled systems; the gate
    // covers the earlier-scheduled case).
    if keys.just_pressed(KeyCode::Escape) && !cheat.0 {
        menu.0 = false;
    }
    if keys.just_pressed(KeyCode::KeyX) {
        // The `x` shortcut answers the NEWEST card; a log-row click
        // sets a specific target instead. No token selection is
        // required: the payer follows the card's roller.
        target.0 = None;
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

/// The menu's rows in slot order (slot 0 fires on `1`, ...): the
/// digit-hotkey path reads this, the menu writes it.
#[derive(Resource, Default)]
pub struct ReactionSlots(pub Vec<String>);

/// The newest roll card, rendered as its own compact toast (the
/// reviewer: the popover mixed a roll result with reaction
/// buttons). Sits above the menu, mono, one line.
#[derive(Component)]
pub struct RollToast;

/// The card the menu answers: the log-selected one when a target
/// is set, else the newest.
#[must_use]
pub fn target_card(
    mirror: &ZoneMirror,
    target: Option<OpId>,
) -> Option<blackletter_protocol::rolls::RollCard> {
    match target {
        Some(op) => mirror.cards.iter().rev().find(|c| c.spec_op == op).cloned(),
        None => mirror.cards.last().cloned(),
    }
}

/// The menu itself: corpus reaction spells, the targeted card line
/// on top. Rebuilt only when the open state, selection, or targeted
/// card changes (cheap change key).
#[allow(clippy::too_many_arguments)]
pub fn reaction_menu(
    menu: Res<ReactionMenu>,
    target: Res<ReactionTarget>,
    selection: Res<crate::input::Selection>,
    mirror: Res<ZoneMirror>,
    tokens: Query<&crate::mirror::TokenView>,
    corpus: Res<CorpusRes>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut slots: ResMut<ReactionSlots>,
    mut last: Local<
        Option<(
            bool,
            Option<blackletter_protocol::ids::TokenId>,
            Option<u128>,
        )>,
    >,
    mut commands: Commands,
    roots: Query<Entity, With<ReactionMenuRoot>>,
    toasts: Query<Entity, With<RollToast>>,
) {
    let card = target_card(&mirror, target.0);
    let card_key = card.as_ref().map(|c| {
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
    for e in toasts.iter() {
        commands.entity(e).despawn();
    }
    if !menu.0 {
        slots.0 = Vec::new();
        return;
    }
    let p = &theme.palette;
    // The menu names its payer: whoever made the targeted roll.
    let payer = card
        .as_ref()
        .and_then(|c| tokens.iter().find(|v| v.id == c.spec.token))
        .map(|v| v.instance_label.clone())
        .unwrap_or_else(|| "?".into());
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
                border: UiRect::all(Val::Px(1.0)),
                min_width: Val::Px(240.0),
                ..default()
            },
            BackgroundColor(col(p.surface)),
            BorderColor::all(col(p.border_strong)),
            ReactionMenuRoot,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();
    // Mono header (design-language: all-caps labels are technical
    // surface): the menu names itself AND its payer, so the popover
    // reads as "reactions available to P", not a floating mystery.
    commands.entity(root).with_child((
        Node {
            border: UiRect::bottom(Val::Px(1.0)),
            padding: UiRect::bottom(Val::Px(4.0)),
            margin: UiRect::bottom(Val::Px(2.0)),
            ..default()
        },
        children![(
            Text::new(format!("REACTIONS \u{b7} {}", payer.to_uppercase())),
            TextFont {
                font: fonts.bold.clone().into(),
                font_size: bevy::text::FontSize::Px(11.0),
                ..default()
            },
            TextColor(col(p.text_faint)),
        )],
    ));
    // The card the reactions answer rides its own toast above the
    // menu (the reviewer: a roll result mixed into the button list
    // read as one of the options).
    match card {
        Some(c) => {
            let line = format!(
                "{}: {}{}",
                c.spec.label,
                c.total
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "pending".into()),
                if c.crit { " \u{2717} CRIT" } else { "" }
            );
            commands
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(96.0),
                        top: Val::Px(64.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(col(p.surface_alt)),
                    BorderColor::all(col(p.border_strong)),
                    RollToast,
                    bevy::ui::UiTargetCamera(cams.dm),
                ))
                .with_child((
                    Text::new(line),
                    TextFont {
                        font: fonts.regular.clone().into(),
                        font_size: bevy::text::FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(col(if c.crit { p.warning } else { p.text })),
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
        slots.0 = Vec::new();
        return;
    }
    slots.0 = reactions.iter().map(|(slug, _, _)| slug.clone()).collect();
    for (i, (slug, name, level)) in reactions.into_iter().enumerate() {
        // [1]-[9] slot hints (mono, the keycap tier): the digit keys
        // fire the same action as the click.
        let hint = if i < 9 {
            format!("[{}]", i + 1)
        } else {
            "    ".into()
        };
        commands.entity(root).with_child((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(6.0),
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(6.0), Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(col(p.surface_alt)),
            bevy::ui_widgets::Button,
            bevy::ui_widgets::ActivateOnPress,
            ReactionButton(slug),
            children![
                (
                    Text::new(hint),
                    TextFont {
                        font: fonts.regular.clone().into(),
                        font_size: bevy::text::FontSize::Px(11.0),
                        ..default()
                    },
                    TextColor(col(p.accent)),
                ),
                (
                    Text::new(format!("{name} (L{level})")),
                    TextFont {
                        font: fonts.prose.clone().into(),
                        font_size: bevy::text::FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(col(p.text)),
                ),
            ],
        ));
    }
}

/// Digit keys (`1`-`9`, Table mode, menu open) fire the matching
/// reaction slot — the printed hint is the affordance.
pub fn reaction_slot_keys(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<ReactionMenu>,
    target: Res<ReactionTarget>,
    slots: Res<ReactionSlots>,
    mirror: Res<ZoneMirror>,
    tokens: Query<&crate::mirror::TokenView>,
    mut log: ResMut<crate::log::TableLog>,
    session: Res<LocalSession>,
) {
    if *mode != InputMode::Table || !menu.0 {
        return;
    }
    const DIGITS: [(KeyCode, u8); 9] = [
        (KeyCode::Digit1, 0),
        (KeyCode::Digit2, 1),
        (KeyCode::Digit3, 2),
        (KeyCode::Digit4, 3),
        (KeyCode::Digit5, 4),
        (KeyCode::Digit6, 5),
        (KeyCode::Digit7, 6),
        (KeyCode::Digit8, 7),
        (KeyCode::Digit9, 8),
    ];
    let Some(slot) = DIGITS
        .iter()
        .find(|(k, _)| keys.just_pressed(*k))
        .map(|(_, i)| usize::from(*i))
    else {
        return;
    };
    let Some(slug) = slots.0.get(slot).cloned() else {
        return;
    };
    let Some(card) = target_card(&mirror, target.0) else {
        return;
    };
    // The payer is the ROLLER of the targeted card, not the current
    // selection (the user: "I don't want to react selected onto a
    // token, I want to just target a roll"). A reaction answers a
    // roll; who pays follows from whose roll it was.
    let token = card.spec.token;
    let op_id = OpId::new_v4();
    // The log keeps the reaction→roll linkage the wire bodies don't
    // carry: register the intent, it confirms on the Applied ack.
    log.pending(
        crate::log::LogKind::Reaction,
        tokens
            .iter()
            .find(|v| v.id == token)
            .map(|v| crate::log::LogSegment::token(token, &v.instance_label)),
        vec![
            crate::log::LogSegment::text("reaction: "),
            crate::log::LogSegment::spell(&slug, &slug),
            crate::log::LogSegment::text(format!(" \u{b7} vs {}", card.spec.label)),
        ],
        op_id,
        Some(card.spec_op),
    );
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id,
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::ResolveReaction {
                reaction: slug,
                source: token,
                target_op: card.spec_op,
            },
        },
    ));
    menu.0 = false;
}

/// A reaction button click fires `ResolveReaction`: selected token
/// pays, newest card is the target. The actor does the real work
/// (verify the row, spend the slot, force the reroll).
pub fn on_reaction_button(
    ev: On<bevy::ui_widgets::Activate>,
    buttons: Query<&ReactionButton>,
    mirror: Res<ZoneMirror>,
    target: Res<ReactionTarget>,
    tokens: Query<&crate::mirror::TokenView>,
    mut log: ResMut<crate::log::TableLog>,
    session: Res<LocalSession>,
    mut menu: ResMut<ReactionMenu>,
) {
    let Ok(rb) = buttons.get(ev.entity) else {
        return;
    };
    let Some(card) = target_card(&mirror, target.0) else {
        return;
    };
    // Payer = the roller of the targeted card (see the slot path).
    let token = card.spec.token;
    info!("reaction {} against card {}", rb.0, card.spec_op);
    let op_id = OpId::new_v4();
    log.pending(
        crate::log::LogKind::Reaction,
        tokens
            .iter()
            .find(|v| v.id == token)
            .map(|v| crate::log::LogSegment::token(token, &v.instance_label)),
        vec![
            crate::log::LogSegment::text("reaction: "),
            crate::log::LogSegment::spell(&rb.0, &rb.0),
            crate::log::LogSegment::text(format!(" \u{b7} vs {}", card.spec.label)),
        ],
        op_id,
        Some(card.spec_op),
    );
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id,
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::ResolveReaction {
                reaction: rb.0.clone(),
                source: token,
                target_op: card.spec_op,
            },
        },
    ));
    menu.0 = false;
}
