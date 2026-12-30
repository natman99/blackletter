//! Zones and effect links (plan §3.3 "Spatial Zones & EffectLinks").
//! A Zone is a spatial instance of an authored area (spell row +
//! `ZoneTag`s from Phase 0); an EffectLink binds zones/statuses to a
//! concentration or status source so breaking concentration tears
//! everything down in one key.

use serde::{Deserialize, Serialize};

use blackletter_protocol::ids::{EffectLinkId, ZoneId};
use blackletter_types::sheet::spells::ZoneTag;

use crate::grid::Pos;
use blackletter_protocol::commands::ZoneShape;

/// A live area on the table. Tags come from the corpus row (authored,
/// never inferred); `hidden` marks zones like *Spike Growth*'s
/// camouflage ("camouflaged to look natural") — the projection layer
/// omits them for viewers who haven't detected them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub id: ZoneId,
    pub encounter: blackletter_protocol::ids::EncounterId,
    /// Corpus slug when spell-sourced (corpus refs stay slugs).
    pub spell_index: Option<String>,
    pub label: String,
    pub shape: ZoneShape,
    pub tags: Vec<ZoneTag>,
    /// Duration bookkeeping: rounds remaining, `None` = untimed
    /// (terrain feature). Concentration-timed zones ride the link.
    pub rounds_left: Option<i32>,
    pub link: Option<EffectLinkId>,
}

impl Zone {
    /// Does this grid cell fall inside the zone's shape? Cells are
    /// 5 ft; shape sizes are in FEET (spell sizes are feet: *Spike
    /// Growth* is "20-foot radius"), so coverage converts cell
    /// offsets to feet before comparing.
    #[must_use]
    pub fn covers(&self, p: Pos) -> bool {
        shape_covers(&self.shape, p)
    }
}

/// Shape coverage, free function so render-side mirrors can
/// hit-test a `ZoneShape` (from a `ZonePlaced` body) without
/// building a whole `Zone`. `Zone::covers` delegates here — one
/// source of truth for the cell-vs-feet conversion.
#[must_use]
pub fn shape_covers(shape: &blackletter_protocol::commands::ZoneShape, p: Pos) -> bool {
    use blackletter_protocol::commands::ZoneShape;
    match *shape {
        ZoneShape::Circle { center, radius_ft } => {
            let dx = (p.0 - center.0) * 5;
            let dy = (p.1 - center.1) * 5;
            dx * dx + dy * dy <= (radius_ft * radius_ft) as i32
        }
        ZoneShape::Square { center, side_ft } => {
            // A side-ft square centered on a cell: half-extent in
            // feet, compared in feet.
            let half = side_ft as i32 / 2;
            ((p.0 - center.0) * 5).abs() <= half && ((p.1 - center.1) * 5).abs() <= half
        }
        // Rect corners are cell coordinates (dungeon Region links
        // are cell-aligned).
        ZoneShape::Rect { min, max } => {
            p.0 >= min.0 && p.0 <= max.0 && p.1 >= min.1 && p.1 <= max.1
        }
    }
}

/// The shape's center cell, when it has one (Circle and Square do;
/// Rect is corner-defined). The moving-aura re-centering writes
/// through this, so the actor never pattern-matches shapes by hand.
#[must_use]
pub fn shape_center_mut(shape: &mut ZoneShape) -> Option<&mut (i32, i32)> {
    match shape {
        ZoneShape::Circle { center, .. } | ZoneShape::Square { center, .. } => Some(center),
        ZoneShape::Rect { .. } => None,
    }
}

/// What an EffectLink is anchored to (plan: `Concentration` or
/// `Status(EffectId)`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinkAnchor {
    /// A caster's concentration: a failed CON save (server-issued
    /// Contested Check card) breaks the anchor and tears down every
    /// linked zone/status in one event.
    Concentration {
        caster: blackletter_protocol::ids::TokenId,
    },
    /// A status with its own lifecycle.
    Status { effect: String },
}

/// One teardown group. Breaking the anchor removes every zone and
/// status that references this id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectLink {
    pub id: EffectLinkId,
    pub anchor: LinkAnchor,
    pub zones: Vec<ZoneId>,
    /// Condition names granted by the anchor (Web's restraint, etc.).
    pub statuses: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_protocol::ids::EncounterId;

    fn circle(r: u16) -> Zone {
        Zone {
            id: ZoneId::new_v4(),
            encounter: EncounterId::new_v4(),
            spell_index: Some("spike-growth".into()),
            label: "Spike Growth".into(),
            shape: ZoneShape::Circle {
                center: (0, 0),
                radius_ft: r,
            },
            tags: vec![
                ZoneTag::DifficultTerrain,
                ZoneTag::MovementHazard,
                ZoneTag::Hidden,
            ],
            rounds_left: Some(10),
            link: None,
        }
    }

    #[test]
    fn circle_coverage() {
        // 20-ft radius (Spike Growth's "20-foot radius"): cells are
        // 5 ft, so cell (4,0) is exactly 20 ft — covered; (3,3) is
        // 15,15 = 21.2 ft — not.
        let z = circle(20);
        assert!(z.covers(Pos(0, 0)));
        assert!(z.covers(Pos(4, 0)));
        assert!(z.covers(Pos(2, 2)));
        assert!(!z.covers(Pos(3, 3)));
        assert!(!z.covers(Pos(5, 0)));
    }

    #[test]
    fn rect_and_square_coverage() {
        let mut z = circle(0);
        z.shape = ZoneShape::Rect {
            min: (1, 1),
            max: (3, 2),
        };
        assert!(z.covers(Pos(2, 1)) && !z.covers(Pos(0, 1)) && !z.covers(Pos(3, 3)));
        z.shape = ZoneShape::Square {
            center: (0, 0),
            side_ft: 20,
        };
        assert!(z.covers(Pos(2, 2)) && !z.covers(Pos(3, 3)));
    }
}
