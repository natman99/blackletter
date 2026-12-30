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

/// Owns the `TableConfig` resource (discovered from disk at startup).
/// Applied first: `ThemePlugin` reads the theme name from it.
pub struct ConfigPlugin;

impl Plugin for ConfigPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TableConfig::discover());
    }
}

/// The live table config (inserted at Startup from `discover`).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct TableConfig {
    /// Diagonal step cost (the DMG 5-10-5 alternation is optional;
    /// the default here is the fast 5-ft diagonal).
    pub diagonals: DiagonalMode,
    /// Active palette name (blackletter_theme).
    pub theme: String,
    /// Corpus pack dirs, merged over the vendored SRD in order
    /// (system pack first, campaign pack last — same precedence as
    /// the CLI). Zone tags and other authored VTT semantics live on
    /// pack rows, so the cockpit loads the same layers the CLI does.
    pub packs: Vec<std::path::PathBuf>,
}

impl Default for TableConfig {
    fn default() -> Self {
        Self {
            diagonals: DiagonalMode::FiveFiveFive,
            theme: "charcoal_gold".into(),
            packs: Vec::new(),
        }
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
    #[serde(default)]
    packs: Vec<std::path::PathBuf>,
}

impl TableConfig {
    /// Load with the discovery order above. Never fails: bad files
    /// (or bad values) warn and fall back to defaults.
    #[must_use]
    pub fn discover() -> Self {
        let path = std::env::var("BLACKLETTER_CONFIG")
            .map(std::path::PathBuf::from)
            .ok()
            .or_else(|| discover_map().and_then(|m| m.parent().map(|d| d.join("config.toml"))))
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
                None => warn!(
                    "config diagonals {d:?}: expected 5-5-5 | 5-10-5 | euclidean — keeping default"
                ),
            }
        }
        if let Some(t) = file.table.theme {
            if matches!(
                t.as_str(),
                "charcoal_gold" | "vellum_light" | "high_contrast"
            ) {
                cfg.theme = t;
            } else {
                warn!("config theme {t:?}: unknown palette — keeping charcoal_gold");
            }
        }
        // Pack dirs: relative paths resolve against the config
        // file's directory (the campaign folder owns its packs);
        // missing dirs warn but stay in the list (a not-yet-created
        // campaign pack should not silently vanish from config).
        let base = path.parent().unwrap_or(std::path::Path::new("."));
        cfg.packs = file
            .table
            .packs
            .into_iter()
            .map(|p| if p.is_absolute() { p } else { base.join(p) })
            .collect();
        for p in &cfg.packs {
            if !p.is_dir() {
                warn!("config pack {p:?}: not a directory — zone tags from it will be absent");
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
            packs: c.table.packs,
        };
        assert_eq!(cfg, TableConfig::default());
    }

    #[test]
    fn pack_dirs_parse_in_order() {
        let c: FileShape =
            toml::from_str("[table]\npacks = [\"/srv/system-pack\", \"corpus\"]\n").unwrap();
        assert_eq!(c.table.packs.len(), 2);
        assert_eq!(
            c.table.packs[0],
            std::path::PathBuf::from("/srv/system-pack")
        );
        assert_eq!(c.table.packs[1], std::path::PathBuf::from("corpus"));
    }

    #[test]
    fn dmg_spelling_selects_five_ten_five() {
        let c: FileShape =
            toml::from_str("[table]\ndiagonals = \"5-10-5\"\ntheme = \"vellum_light\"\n").unwrap();
        assert_eq!(
            parse_diagonals(c.table.diagonals.as_deref().unwrap()),
            Some(DiagonalMode::FiveTenFive)
        );
        assert_eq!(c.table.theme.as_deref(), Some("vellum_light"));
    }

    #[test]
    fn unknown_diagonal_spelling_falls_back() {
        assert_eq!(parse_diagonals("vibes"), None);
    }
}
