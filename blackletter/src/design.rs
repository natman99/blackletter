//! Design tokens: spacing, sizes, and radii from docs/design-language.md.
//! Colors live in `theme.rs`; this module is the geometry half of the same
//! contract. All values are logical px on the 4px base unit.

/// 4px base grid (S/M/L/XL steps).
pub const SPACE_1: f32 = 4.;
pub const SPACE_2: f32 = 8.;
pub const SPACE_3: f32 = 12.;
pub const SPACE_4: f32 = 16.;
pub const SPACE_6: f32 = 24.;

/// Shell chrome heights.
pub const TOP_BAR: f32 = 36.;
pub const TRAY: f32 = 24.;
pub const STATUS: f32 = 24.;

/// Row and control sizes.
pub const ROW: f32 = 28.; // one-line list rows
pub const ROW_2LINE: f32 = 36.; // wiki hit rows (name + muted meta line)
pub const CHIP: f32 = 22.;
pub const BADGE: f32 = 18.;
pub const MARK: f32 = 20.; // top-bar nib mark

/// Fixed columns.
pub const GUTTER: f32 = 28.; // one left rail for every sheet list row
pub const LABEL_COL: f32 = 88.; // wiki facet labels, right-aligned
pub const FIELD_W: f32 = 360.; // search + DSL boxes share this width

/// Fonts (docs/design-language.md fonts section, revised 2026-12-02):
/// body text is Allo (the variable face — its registered family name is
/// "Allo Variable"), every mono surface is JetBrains Mono. A missing
/// family degrades through gpui's built-in fallback stack (which ends
/// in Noto Sans / DejaVu), never a crash.
pub const SANS: &str = "Allo Variable";
pub const MONO: &str = "JetBrains Mono";

/// Radii: 4px controls, 8px cards, full for pills.
pub const R_CONTROL: f32 = 4.;
pub const R_CARD: f32 = 8.;

/// Hairline rule used between docked panes and under the top bar.
pub const HAIRLINE: f32 = 1.;
