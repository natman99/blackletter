//! Table configuration (optional rules + look): one TOML file next
//! to the map, discovered the same way as the map itself. The DMG's
//! 5-10-5 diagonal rule is an *optional* rule (2014), so the VTT's
//! default is the plain 5-ft diagonal; DMs who want the alternation
//! opt in. Theme selection rides the same file so the ecosystem's
//! palettes are one key, not an env var.
//!
//! Discovery order: `$BLACKLETTER_CONFIG`, then `config.toml`
//! beside the map dirs (`scratch/vtt-local`, `test-assets`). A
//! missing file is fine: defaults. A malformed file warns and keeps
//! the defaults (a typo must not brick the cockpit).
//!
//! ```toml
//! [table]
//! diagonals = "5-5-5"        # "5-5-5" | "5-10-5" | "euclidean"
//! theme = "charcoal_gold"    # charcoal_gold | vellum_light | high_contrast
//! ```

use bevy::prelude::*;
use blackletter_table::grid::DiagonalMode;

use crate::mapload::discover_map;

/// The live table config (inserted at Startup from `discover`).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct TableConfig {
    /// Diagonal step cost (the DMG 5-10-5 alternation is optional;
    /// the default here is the fast 5-ft diagonal).
    pub diagonals: DiagonalMode,
    /// Active palette name (blackletter_theme).
    pub theme: String,
}

impl Default for TableConfig {
    fn default() -> Self {
        Self { diagonals: DiagonalMode::FiveFiveFive, theme: "charcoal_gold".into() }
    }
}

/// TOML spelling -> DiagonalMode (the file is DM-facing, so the
/// labels match the DMG's names). `None` = unknown spelling.
#[must_use]
pub fn parse_diagonals(s: &str) -> Option<DiagonalMode> {
    match s {
        "5-5-5" => Some(DiagonalMode::FiveFiveFive),
        "5-10-5" => Some(DiagonalMode::FiveTenFive),
        "euclidean" => Some(DiagonalMode::Euclidean),
        _ => None,
    }
}

/// The file wrapper: `[table]` section only for now; unknown keys
/// are ignored so future sections don't break old binaries.
#[derive(serde::Deserialize, Default)]
struct FileShape {
    #[serde(default)]
    table: TableSection,
}

#[derive(serde::Deserialize, Default)]
struct TableSection {
    #[serde(default)]
    diagonals: Option<String>,
    #[serde(default)]
    theme: Option<String>,
}

impl TableConfig {
    /// Load with the discovery order above. Never fails: bad files
    /// (or bad values) warn and fall back to defaults.
    #[must_use]
    pub fn discover() -> Self {
        let path = std::env::var("BLACKLETTER_CONFIG")
            .map(std::path::PathBuf::from)
            .ok()
            .or_else(|| {
                discover_map().and_then(|m| m.parent().map(|d| d.join("config.toml")))
            })
            .or_else(|| {
                ["scratch/vtt-local", "test-assets"]
                    .iter()
                    .map(|d| std::path::Path::new(d).join("config.toml"))
                    .find(|p| p.exists())
            });
        let Some(path) = path.filter(|p| p.exists()) else {
            info!("no config.toml: defaults (5-5-5 diagonals, charcoal_gold)");
            return Self::default();
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                warn!("config {path:?}: {e} — defaults");
                return Self::default();
            }
        };
        let file: FileShape = match toml::from_str(&text) {
            Ok(f) => f,
            Err(e) => {
                warn!("config {path:?}: {e} — defaults");
                return Self::default();
            }
        };
        let mut cfg = Self::default();
        if let Some(d) = file.table.diagonals {
            match parse_diagonals(&d) {
                Some(m) => cfg.diagonals = m,
                None => warn!("config diagonals {d:?}: expected 5-5-5 | 5-10-5 | euclidean — keeping default"),
            }
        }
        if let Some(t) = file.table.theme {
            if matches!(t.as_str(), "charcoal_gold" | "vellum_light" | "high_contrast") {
                cfg.theme = t;
            } else {
                warn!("config theme {t:?}: unknown palette — keeping charcoal_gold");
            }
        }
        info!("config loaded from {path:?}: {cfg:?}");
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_five_five_five_and_charcoal() {
        let c: FileShape = toml::from_str("").unwrap();
        let cfg = TableConfig {
            diagonals: c.table.diagonals.as_deref().map_or_else(
                || DiagonalMode::FiveFiveFive,
                |s| parse_diagonals(s).unwrap(),
            ),
            theme: c.table.theme.unwrap_or_else(|| "charcoal_gold".into()),
        };
        assert_eq!(cfg, TableConfig::default());
    }

    #[test]
    fn dmg_spelling_selects_five_ten_five() {
        let c: FileShape =
            toml::from_str("[table]\ndiagonals = \"5-10-5\"\ntheme = \"vellum_light\"\n").unwrap();
        assert_eq!(parse_diagonals(c.table.diagonals.as_deref().unwrap()), Some(DiagonalMode::FiveTenFive));
        assert_eq!(c.table.theme.as_deref(), Some("vellum_light"));
    }

    #[test]
    fn unknown_diagonal_spelling_falls_back() {
        assert_eq!(parse_diagonals("vibes"), None);
    }
}
