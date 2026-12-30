//! The `j` toggle, the docked-panel inset math, and the collapsed
//! toast strip.

use bevy::prelude::*;

use super::entry::{LogEntry, LogSegment};
use super::geometry::LOG_DOCK_PX;
use super::record::TableLog;
use super::state::{LogHighlight, LogJump, LogOpen};

pub fn log_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<LogOpen>,
    mut commands: Commands,
    inspector: Res<crate::chrome::InspectorOpen>,
    mut panels: Query<&mut Node, With<crate::chrome::InspectorPanel>>,
) {
    if !keys.just_pressed(KeyCode::KeyJ) {
        return;
    }
    open.0 = !open.0;
    toggle_log_insets(&mut commands, open.0, *inspector, &mut panels);
}

/// Keep the two right-rail residents in step: while the inspector
/// is open, an open ledger claims LOG_DOCK_PX at the bottom of the
/// band and the inspector's bottom inset grows to match (and back
/// when the ledger closes or the inspector opens over it).
fn toggle_log_insets(
    commands: &mut Commands,
    log_open: bool,
    inspector: crate::chrome::InspectorOpen,
    panels: &mut Query<&mut Node, With<crate::chrome::InspectorPanel>>,
) {
    if !inspector.0 {
        return;
    }
    for mut node in panels.iter_mut() {
        node.bottom = Val::Px(if log_open {
            crate::chrome::TRAY_PX + LOG_DOCK_PX + 1.0
        } else {
            crate::chrome::TRAY_PX
        });
    }
    // The ledger rebuilds itself via sync_log_panel's change key;
    // the inspector only needs its inset.
    let _ = commands;
}

/// The collapsed-ledger toast strip (plan §2.6): two lines of the
/// newest entries where the dock used to be, so closing the panel
/// does not blind the DM to the table's last beats. Rebuilds only
/// when the newest entry changes.

pub fn log_toast(
    open: Res<LogOpen>,
    log: Res<TableLog>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut last: Local<Option<u64>>,
    mut commands: Commands,
    toasts: Query<Entity, With<LogToast>>,
) {
    let newest = log.entries.last().map(|e| e.id).unwrap_or(0);
    if open.0 || *last == Some(newest) {
        return;
    }
    *last = Some(newest);
    for e in toasts.iter() {
        commands.entity(e).despawn();
    }
    if newest == 0 {
        return;
    }
    let p = &theme.palette;
    let lines: Vec<String> = log
        .entries
        .iter()
        .rev()
        .take(2)
        .map(|e| {
            let who = match &e.actor {
                Some(LogSegment::Entity { label, .. }) => label.clone(),
                _ => "-".into(),
            };
            let what: String = e
                .segments
                .iter()
                .map(|s| match s {
                    LogSegment::Text(t) => t.clone(),
                    LogSegment::Entity { label, .. } => label.clone(),
                    LogSegment::Coord { x, y } => format!("({x}, {y})"),
                    LogSegment::Delta { amount, unit } => format!("{amount} {unit}"),
                })
                .collect();
            format!("{who} \u{b7} {what}")
        })
        .collect();
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(crate::chrome::TRAY_PX + 6.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface_alt)),
            BorderColor::all(crate::chrome::col(p.border_strong)),
            LogToast,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();
    for line in lines {
        commands.entity(root).with_child((
            Text::new(line),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(10.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.text_dim)),
        ));
    }
}

/// RollToast pattern): two lines of the newest entries, transient,
/// pinned above the tray on the right.
#[derive(Component)]
pub struct LogToast;
