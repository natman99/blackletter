//! Table state: encounters, tokens, and the semantic-delta applier.
//! Single-writer discipline lives in `blackletter_server` (Phase 1's
//! actor loop); this module is the pure state machine the loop owns.
//!
//! HP application follows the 2014 PHB order of operations (verified
//! against the vendored SRD "Damage and Healing" text, 2026-12-21):
//! damage reduces temp HP first, then current; overheating damage is
//! lost; hitting 0 goes to dying (death saves) unless damage from the
//! same hit exceeds max (instant death, "Damage from a creature's
//! attack can reduce you to 0 hit points and leave you with excess
//! damage that kills you" — DMG-style one-hit KO is NOT modeled: the
//! SRD's massive-damage rule is the instant-death check, kept here).

use serde::{Deserialize, Serialize};

use blackletter_protocol::deltas::SheetDelta;
use blackletter_protocol::ids::{EncounterId, TokenId};
use blackletter_protocol::view::{HpView, SlotView};
use blackletter_types::sheet::Character;

use crate::grid::Pos;
use crate::policy::{self, Viewer};
use crate::zones::Zone;

/// Who a token fights for — the semantic key the rubrication layer
/// colors with (plan §2.2: color enters the canvas only through the
/// locked vocabulary: `party` for PCs, `danger` for hostiles,
/// `accent` for neutral/selected). The DM authors it; it is table
/// truth, not a render-side guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Faction {
    /// A PC / ally of the party.
    Party,
    /// A hostile.
    Hostile,
    /// Neutral / unaligned (the default: an unassigned token must
    /// not read as an ally or an enemy).
    #[default]
    Neutral,
}

/// A token's table-side combat truth. The full `Character` sheet
/// lives server-side keyed by token; the table holds the mutable
/// combat mirror + the sync counters Phase 0 landed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub id: TokenId,
    pub encounter: EncounterId,
    pub label: String,
    pub pos: Pos,
    /// Who this token fights for (render-side rubrication key).
    /// `serde(default)`: WAL/snapshot data predating the field
    /// deserializes as `Neutral` rather than failing replay.
    #[serde(default)]
    pub faction: Faction,
    pub hp_current: i32,
    pub hp_max: i32,
    pub temp_hp: i32,
    /// DM-authored decoy (plan §"Visibility Model"): what non-DM
    /// viewers see instead. `None` = no mask.
    pub decoy_hp: Option<(i32, i32)>,
    /// (slot level, remaining) mirror of the sheet's slots.
    pub slots: Vec<(u8, u8)>,
    pub conditions: Vec<String>,
    pub concentrating: bool,
    pub exhaustion: u8,
    pub death_saves: (u8, u8), // successes, failures
    /// Light radii in feet, (bright, dim) per the SRD's two-radius
    /// light rule; `None` = unlit. `serde(default)`: WAL/snapshot
    /// data predating the field deserializes as unlit.
    #[serde(default)]
    pub light: Option<(u16, u16)>,
    pub combat_revision: u64,
    /// The sheet this token mirrors (server-side; projection uses it
    /// for own-token Full views and reaction queries).
    #[serde(skip)]
    pub sheet: Option<Character>,
}

impl Token {
    /// The undoable slice (plan §universal undo): snapshot before a
    /// mutation, restore on undo. Exact snapshots, not inverted
    /// deltas — temp-HP absorption is not invertible by negation.
    #[must_use]
    pub fn snapshot(&self) -> blackletter_protocol::commands::TokenSnapshot {
        blackletter_protocol::commands::TokenSnapshot {
            pos: (self.pos.0, self.pos.1),
            hp_current: self.hp_current,
            hp_max: self.hp_max,
            temp_hp: self.temp_hp,
            decoy_hp: self.decoy_hp,
            slots: self.slots.clone(),
            conditions: self.conditions.clone(),
            concentrating: self.concentrating,
            exhaustion: self.exhaustion,
            death_saves: self.death_saves,
            light: self.light,
        }
    }

    /// Restore the undoable slice (bumps `combat_revision`: undo is a
    /// mutation, and CAS watchers must see it).
    pub fn restore(&mut self, s: &blackletter_protocol::commands::TokenSnapshot) {
        self.pos = Pos(s.pos.0, s.pos.1);
        self.hp_current = s.hp_current;
        self.hp_max = s.hp_max;
        self.temp_hp = s.temp_hp;
        self.decoy_hp = s.decoy_hp;
        self.slots = s.slots.clone();
        self.conditions = s.conditions.clone();
        self.concentrating = s.concentrating;
        self.exhaustion = s.exhaustion;
        self.death_saves = s.death_saves;
        self.light = s.light;
        self.combat_revision += 1;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Encounter {
    pub id: EncounterId,
    pub tokens: Vec<Token>,
    pub zones: Vec<Zone>,
    /// Round counter (2014 combat runs in rounds; the DM advances it
    /// with `EncounterTurn`). `serde(default)`: WAL rows and snapshots
    /// predating the field replay as round 0.
    #[serde(default)]
    pub round: u32,
    /// EffectLink teardown groups (plan §3.3): a concentration anchor
    /// binding zones (and future statuses) to one caster. Breaking
    /// the anchor — failed save, `y`, expiry — tears down every
    /// linked zone in one cascade.
    #[serde(default)]
    pub links: Vec<crate::zones::EffectLink>,
}

impl Default for Encounter {
    fn default() -> Self {
        Self {
            id: EncounterId::new_v4(),
            tokens: Vec::new(),
            zones: Vec::new(),
            round: 0,
            links: Vec::new(),
        }
    }
}

impl Encounter {
    #[must_use]
    pub fn token(&self, id: TokenId) -> Option<&Token> {
        self.tokens.iter().find(|t| t.id == id)
    }

    pub fn token_mut(&mut self, id: TokenId) -> Option<&mut Token> {
        self.tokens.iter_mut().find(|t| t.id == id)
    }

    #[must_use]
    pub fn zone(&self, id: blackletter_protocol::ids::ZoneId) -> Option<&Zone> {
        self.zones.iter().find(|z| z.id == id)
    }

    pub fn zone_mut(&mut self, id: blackletter_protocol::ids::ZoneId) -> Option<&mut Zone> {
        self.zones.iter_mut().find(|z| z.id == id)
    }

    /// The undoable slice of the spatial layer (zones, links, round):
    /// captured whole before a command that can touch it, restored
    /// whole on undo. Same exact-snapshot rule as tokens — a
    /// concentration teardown or a round-expiry is not invertible by
    /// negation.
    #[must_use]
    pub fn snapshot(&self) -> blackletter_protocol::commands::EncounterSnapshot {
        blackletter_protocol::commands::EncounterSnapshot {
            zones: self
                .zones
                .iter()
                .map(|z| blackletter_protocol::commands::ZoneSnapshot {
                    id: z.id,
                    spell_index: z.spell_index.clone(),
                    label: z.label.clone(),
                    shape: z.shape.clone(),
                    tags: z.tags.iter().map(|t| t.to_string()).collect(),
                    rounds_left: z.rounds_left,
                    link: z.link,
                })
                .collect(),
            links: self
                .links
                .iter()
                .map(|l| blackletter_protocol::commands::LinkSnapshot {
                    id: l.id,
                    anchor: match &l.anchor {
                        crate::zones::LinkAnchor::Concentration { caster } => {
                            blackletter_protocol::commands::LinkAnchorSnapshot::Concentration {
                                caster: *caster,
                            }
                        }
                        crate::zones::LinkAnchor::Status { effect } => {
                            blackletter_protocol::commands::LinkAnchorSnapshot::Status {
                                effect: effect.clone(),
                            }
                        }
                    },
                    zones: l.zones.clone(),
                    statuses: l.statuses.clone(),
                })
                .collect(),
            round: self.round,
        }
    }

    /// Restore the spatial slice wholesale (the undo path). Zones and
    /// links are replaced, not merged: the snapshot is the whole
    /// truth of the slice at capture time.
    pub fn restore(&mut self, s: &blackletter_protocol::commands::EncounterSnapshot) {
        self.round = s.round;
        self.zones = s
            .zones
            .iter()
            .map(|z| Zone {
                id: z.id,
                encounter: self.id,
                spell_index: z.spell_index.clone(),
                label: z.label.clone(),
                shape: z.shape.clone(),
                tags: z.tags.iter().filter_map(|t| t.parse().ok()).collect(),
                rounds_left: z.rounds_left,
                link: z.link,
            })
            .collect();
        self.links = s
            .links
            .iter()
            .map(|l| crate::zones::EffectLink {
                id: l.id,
                anchor: match &l.anchor {
                    blackletter_protocol::commands::LinkAnchorSnapshot::Concentration {
                        caster,
                    } => crate::zones::LinkAnchor::Concentration { caster: *caster },
                    blackletter_protocol::commands::LinkAnchorSnapshot::Status { effect } => {
                        crate::zones::LinkAnchor::Status {
                            effect: effect.clone(),
                        }
                    }
                },
                zones: l.zones.clone(),
                statuses: l.statuses.clone(),
            })
            .collect();
    }

    /// Remove a zone by id (EndZone); returns it so the caller can
    /// report what ended.
    pub fn remove_zone(&mut self, id: blackletter_protocol::ids::ZoneId) -> Option<Zone> {
        let at = self.zones.iter().position(|z| z.id == id)?;
        Some(self.zones.remove(at))
    }

    /// Tear down every EffectLink anchored to `caster`'s
    /// concentration: the links go, and every zone referencing a
    /// dead link goes with them (one-key teardown, plan §3.3).
    /// Returns the removed zone ids for the broadcast.
    pub fn break_concentration(
        &mut self,
        caster: TokenId,
    ) -> Vec<blackletter_protocol::ids::ZoneId> {
        use crate::zones::LinkAnchor;
        let dead: Vec<_> = self
            .links
            .iter()
            .filter(
                |l| matches!(&l.anchor, LinkAnchor::Concentration { caster: c } if *c == caster),
            )
            .map(|l| l.id)
            .collect();
        if dead.is_empty() {
            return Vec::new();
        }
        self.links.retain(|l| !dead.contains(&l.id));
        let gone: Vec<_> = self
            .zones
            .iter()
            .filter(|z| z.link.is_some_and(|lk| dead.contains(&lk)))
            .map(|z| z.id)
            .collect();
        self.zones
            .retain(|z| !(z.link.is_some_and(|lk| dead.contains(&lk))));
        gone
    }

    /// Advance the round counter and age every timed zone by one
    /// round; zones whose cap hits zero expire (and their links go).
    /// Returns (new round, expired zone ids).
    pub fn advance_round(&mut self) -> (u32, Vec<blackletter_protocol::ids::ZoneId>) {
        self.round += 1;
        let expired: Vec<_> = self
            .zones
            .iter()
            .filter_map(|z| {
                let left = z.rounds_left?;
                (left - 1 <= 0).then_some((z.id, z.link))
            })
            .collect();
        for z in self.zones.iter_mut() {
            if let Some(left) = z.rounds_left {
                z.rounds_left = Some(left - 1);
            }
        }
        let ids: Vec<_> = expired.iter().map(|(id, _)| *id).collect();
        self.zones.retain(|z| !ids.contains(&z.id));
        for link in expired.iter().flat_map(|(_, l)| *l) {
            self.links.retain(|l| l.id != link);
        }
        (self.round, ids)
    }

    /// Apply a semantic delta (the ONLY mutation path; the server
    /// calls this inside the actor loop after CAS + dedup). Returns
    /// the new combat_revision.
    pub fn apply_delta(&mut self, id: TokenId, d: &SheetDelta) -> Option<u64> {
        let t = self.token_mut(id)?;
        match d {
            SheetDelta::AdjustHp { amount, temp } => {
                if *temp > 0 {
                    t.temp_hp = t.temp_hp.max(*temp);
                } else if *temp < 0 {
                    t.temp_hp = (t.temp_hp + temp).max(0);
                }
                if *amount < 0 {
                    let mut dmg = -amount;
                    let absorbed = t.temp_hp.min(dmg);
                    t.temp_hp -= absorbed;
                    dmg -= absorbed;
                    t.hp_current = (t.hp_current - dmg).max(0);
                } else if *amount > 0 {
                    // Healing doesn't overheal past max (SRD: "can't
                    // exceed the normal maximum allowed").
                    t.hp_current = (t.hp_current + amount).min(t.hp_max);
                }
            }
            SheetDelta::SetMaxHp { max } => {
                t.hp_max = *max;
                t.hp_current = t.hp_current.min(*max);
            }
            SheetDelta::SpendSlot { level } => {
                if let Some((_, n)) = t.slots.iter_mut().find(|(l, _)| l == level) {
                    *n = n.saturating_sub(1);
                }
            }
            SheetDelta::RestoreSlots { level, all } => {
                if let Some((_, n)) = t.slots.iter_mut().find(|(l, _)| l == level) {
                    // Max comes from the sheet mirror's derived slot
                    // table (spell_slots(): spell level -> count);
                    // without a mirror, restore just +1s.
                    let max = t
                        .sheet
                        .as_ref()
                        .and_then(|s| s.spell_slots().get(&(*level as i64)).copied())
                        .unwrap_or(i64::from(*n) + 1) as u8;
                    *n = if *all { max } else { (*n + 1).min(max) };
                }
            }
            SheetDelta::AddCondition { name } => {
                if !t.conditions.contains(name) {
                    t.conditions.push(name.clone());
                }
            }
            SheetDelta::RemoveCondition { name } => {
                t.conditions.retain(|c| c != name);
            }
            SheetDelta::BreakConcentration => {
                t.concentrating = false;
            }
            SheetDelta::DeathSave {
                success,
                natural_20,
                natural_1,
            } => {
                if *success {
                    t.death_saves.0 = (t.death_saves.0 + 1).min(3);
                } else {
                    t.death_saves.1 = t.death_saves.1 + if *natural_1 { 2 } else { 1 };
                }
                if *natural_20 {
                    // SRD: a natural 20 on a death save "regains 1
                    // hit point" — out of dying, concentration ends.
                    t.death_saves = (0, 0);
                    if t.hp_current == 0 {
                        t.hp_current = 1;
                    }
                    t.conditions.retain(|c| c != "Unconscious");
                }
            }
            SheetDelta::SetExhaustion { level } => {
                t.exhaustion = (*level).min(6);
            }
        }
        t.combat_revision += 1;
        Some(t.combat_revision)
    }

    /// Resolve one token's HP view for a viewer (zero-leak: the
    /// policy never leaves this fn; only the rendered view does).
    #[must_use]
    pub fn hp_view(&self, id: TokenId, viewer: &Viewer, own: bool) -> Option<HpView> {
        let t = self.token(id)?;
        let truth = policy::HpTruth {
            current: t.hp_current,
            max: t.hp_max,
        };
        let decoy = t
            .decoy_hp
            .map(|(c, m)| policy::HpTruth { current: c, max: m });
        let p = policy::hp_policy(viewer, own, truth, decoy);
        Some(policy::render_hp(&p))
    }

    #[must_use]
    pub fn slots_view(&self, id: TokenId, viewer: &Viewer, own: bool) -> Option<SlotView> {
        let t = self.token(id)?;
        Some(policy::render_slots(viewer, own, t.slots.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token() -> Token {
        Token {
            id: TokenId::new_v4(),
            encounter: EncounterId::new_v4(),
            label: "Goblin".into(),
            pos: Pos(0, 0),
            faction: Faction::Hostile,
            hp_current: 10,
            hp_max: 10,
            temp_hp: 0,
            decoy_hp: None,
            slots: vec![(1, 2)],
            conditions: vec![],
            concentrating: true,
            exhaustion: 0,
            death_saves: (0, 0),
            light: None,
            combat_revision: 0,
            sheet: None,
        }
    }

    #[test]
    fn temp_hp_absorbs_first() {
        let mut e = Encounter::default();
        let mut t = token();
        t.decoy_hp = None;
        e.tokens.push(t.clone());
        e.apply_delta(t.id, &SheetDelta::AdjustHp { amount: 0, temp: 5 });
        e.apply_delta(
            t.id,
            &SheetDelta::AdjustHp {
                amount: -7,
                temp: 0,
            },
        );
        let t = e.token(t.id).unwrap();
        assert_eq!((t.hp_current, t.temp_hp), (8, 0), "5 absorbed, 2 through");
    }

    #[test]
    fn healing_cannot_overheal() {
        let mut e = Encounter::default();
        let t = token();
        let id = t.id;
        e.tokens.push(t);
        e.apply_delta(
            id,
            &SheetDelta::AdjustHp {
                amount: -4,
                temp: 0,
            },
        );
        e.apply_delta(id, &SheetDelta::AdjustHp { amount: 9, temp: 0 });
        assert_eq!(e.token(id).unwrap().hp_current, 10);
    }

    #[test]
    fn natural_20_death_save_stands_up() {
        let mut e = Encounter::default();
        let mut t = token();
        t.hp_current = 0;
        t.conditions.push("Unconscious".into());
        let id = t.id;
        e.tokens.push(t);
        e.apply_delta(
            id,
            &SheetDelta::DeathSave {
                success: false,
                natural_20: true,
                natural_1: false,
            },
        );
        let t = e.token(id).unwrap();
        assert_eq!(t.hp_current, 1);
        assert_eq!(t.death_saves, (0, 0));
        assert!(t.conditions.is_empty());
    }

    #[test]
    fn natural_1_counts_double() {
        let mut e = Encounter::default();
        let t = token();
        let id = t.id;
        e.tokens.push(t);
        e.apply_delta(
            id,
            &SheetDelta::DeathSave {
                success: false,
                natural_20: false,
                natural_1: true,
            },
        );
        assert_eq!(e.token(id).unwrap().death_saves.1, 2);
    }

    #[test]
    fn revisions_bump_per_delta() {
        let mut e = Encounter::default();
        let t = token();
        let id = t.id;
        e.tokens.push(t);
        e.apply_delta(id, &SheetDelta::SpendSlot { level: 1 });
        e.apply_delta(id, &SheetDelta::SpendSlot { level: 1 });
        assert_eq!(e.token(id).unwrap().combat_revision, 2);
        assert_eq!(e.token(id).unwrap().slots, vec![(1, 0)]);
    }
}
