//! Theme swap (`t`): rebuild every chrome root in the new palette.

use crate::theme::{ActiveTheme, UiFonts};

use super::spawn::spawn_chrome_for;
use super::*;

/// 0.20.)
pub fn retheme_chrome(
    mut changed: ResMut<crate::theme::ThemeChanged>,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    assets: Res<AssetServer>,
    inspector: Res<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
    mut commands: Commands,
    roots: Query<Entity, With<ChromeRoot>>,
    live: Query<(), With<Camera>>,
) {
    if !changed.0 {
        return;
    }
    changed.0 = false;
    for e in roots.iter() {
        commands.entity(e).despawn();
    }
    for cam in [Some(cams.dm), cams.player].into_iter().flatten() {
        if live.get(cam).is_ok() {
            let is_dm = cam == cams.dm;
            let insp = if is_dm {
                *inspector
            } else {
                InspectorOpen(false)
            };
            let log_open = if is_dm {
                *log_open
            } else {
                crate::log::LogOpen(false)
            };
            spawn_chrome_for(
                &mut commands,
                cam,
                &theme,
                &fonts,
                &assets,
                &insp,
                &log_open,
                is_dm,
            );
        }
    }
}
