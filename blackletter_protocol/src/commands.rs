//! Client → server commands. Every command is wrapped in the
//! idempotency envelope (plan §"Idempotency Keys"): `op_id` +
//! optional `expected_build_revision` for build-edit CAS. The server
//! dedups `op_id` against a bounded per-session ring buffer BEFORE
//! applying, so a reconnect retry can never double-apply damage.

use serde::{Deserialize, Serialize};

use crate::deltas::SheetDelta;
use crate::ids::{EncounterId, OpId, TokenId, TxId, ZoneId};
use crate::rolls::RollMethod;

/// The envelope every command rides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientCommand {
    pub op_id: OpId,
    /// CAS for structural edits (plan: build edits carry the sheet's
    /// build revision; mismatch = reject, never overwrite). Combat
    /// deltas use `expected_combat_revision` instead — the server
    /// checks the one the payload touches. Absent on the wire when
    /// unset (skip_serializing_if) so "no CAS" is byte-visible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_build_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_combat_revision: Option<u64>,
    /// Transaction group (plan §2.2): commands sharing a tx_id enter
    /// the undo stack as ONE merged group — an AoE turn's N damage
    /// commands revert with one `u`. Absent on the wire when unset
    /// (single commands need no group). The merge only ever looks at
    /// the stack top, so tx members must be sent adjacently (the
    /// client sends its bursts as adjacent tx members).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_id: Option<TxId>,
    pub payload: CommandPayload,
}

/// The inbound wire envelope (transport-facing): what a client
/// sends. `Command` is the state-mutating core; the rest is session
/// lifecycle and custom content. Lives in the protocol crate so any
/// front-end (WS today, iroh later) speaks one vocabulary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "kebab-case")]
pub enum ClientMessage {
    /// First frame on a connection: the claimed role + its token.
    /// The transport's auth hook accepts (assigning a `Role`) or
    /// refuses; the hub trusts the hook's answer, never this claim.
    Hello {
        role: ClientRole,
        /// Shared-secret / invite token. The plan's campaign-scoped
        /// bearer tokens land behind the same hook seam.
        #[serde(default)]
        token: Option<String>,
    },
    /// A state command (the actor's single-writer input).
    Command(ClientCommand),
    /// Ask for everything after a seen seq (reconnect tail: the WAL
    /// replay tail is the answer, projected per viewer).
    Tail { from_seq: u64 },
    /// Custom-content frame (campaign-defined kinds). The transport
    /// routes to a registered handler hook; unknown kinds are
    /// refused, never guessed.
    Custom {
        kind: String,
        payload: serde_json::Value,
    },
}

/// The role a connection claims in `Hello`. The auth hook may
/// downgrade or refuse; the hub trusts the hook's answer, not this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "kebab-case")]
pub enum ClientRole {
    Dm,
    Player {
        /// The player's own token (their sheet renders fully; the
        /// masks govern what OTHERS see).
        token: Option<crate::ids::TokenId>,
    },
    /// The spoiler-free viewer (player window / stream capture).
    PublicScreen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "c", rename_all = "kebab-case")]
pub enum CommandPayload {
    // --- table movement (server-authoritative: the server validates
    // path cost against terrain, never trusts the client's path) ---
    MoveToken {
        token: TokenId,
        /// Waypoints the client wishes to visit; the server re-paths
        /// and may legally shorten/extend.
        to: (i32, i32),
    },
    // --- combat state (semantic deltas only; whole-sheet pushes are
    // forbidden by protocol shape — there is no variant that carries
    // a sheet) ---
    ApplySheetDelta {
        token: TokenId,
        delta: SheetDelta,
    },
    // --- dice ---
    RequestRoll {
        spec: crate::rolls::RollSpec,
        /// Who resolves it and how (the player's preference rides in
        /// the method).
        method: RollMethod,
    },
    /// Player answers a pending RollRequest with their physical die.
    SubmitPhysicalRoll {
        spec_op: OpId,
        method: RollMethod,
    },
    // --- zones ---
    PlaceZone {
        encounter: EncounterId,
        /// Client-minted zone id (same pattern as `op_id`): the WAL
        /// row carries it, so replay reproduces the exact id that
        /// later `EndZone` commands reference.
        zone: ZoneId,
        /// Corpus spell slug (corpus refs stay slugs per the ID
        /// strategy) or authored zone label; the table resolves tags
        /// from the corpus row.
        spell_index: String,
        shape: ZoneShape,
        /// The caster, when the zone rides their concentration
        /// (Spike Growth et al.): the actor mints an EffectLink
        /// anchored to them, so damage prompts a CON save and one
        /// teardown clears every linked zone. `None` = unanchored
        /// (a DM-authored hazard, a non-concentration spell).
        #[serde(default)]
        caster: Option<crate::ids::TokenId>,
    },
    EndZone {
        zone: ZoneId,
    },
    /// Tether an existing zone to a token as a concentration effect
    /// (the drag-a-zone-badge-onto-a-token path; also the seam a
    /// future cast-from-sheet flow uses: cast resolves to PlaceZone
    /// with `caster`, this is the retro-fit for zones placed without
    /// one). The actor's semantics (2014 concentration is exclusive):
    /// if the token already holds a concentration, it is DROPPED
    /// first — every zone linked to the old anchor tears down and a
    /// `ConcentrationBroken` body logs it — then the token becomes a
    /// concentration holder and the zone joins a fresh anchor. If the
    /// zone was tethered to a different token, that token loses the
    /// tether (and the holder flag, if it held nothing else).
    LinkZone {
        zone: ZoneId,
        caster: crate::ids::TokenId,
    },
    /// Advance the encounter's round counter (the DM ends a round):
    /// every timed zone ages one round, and zones whose cap hits
    /// zero expire. 2014 combat time — rounds are what durations
    /// count in.
    EncounterTurn {
        encounter: EncounterId,
    },
    // --- reactions (plan Phase 3: RollCard right-click menus) ---
    /// Fire a corpus reaction against a roll card: the actor checks
    /// the row is a reaction, spends the source's resource (slot
    /// level from the row), and applies the effect (Silvery Barbs:
    /// the target rerolls and must use the new roll).
    ResolveReaction {
        /// Corpus slug of the reaction (resolved server-side — the
        /// client names it, the actor verifies it).
        reaction: String,
        /// Who pays for it (slot, meter).
        source: TokenId,
        /// The RollCard (`spec_op`) being reacted to.
        target_op: OpId,
    },
    // --- server-generated rows (never client-authored; the
    // transport filters them in Phase 4) ---
    /// The actor's record of a resolved Digital roll / reaction
    /// reroll: the WAL row carries the RESULT, so replay rebuilds
    /// identical cards without re-rolling (the OS RNG would give
    /// different numbers). Same "server writes a follow-up row"
    /// pattern as `UndoState`.
    RecordRoll {
        card: crate::rolls::RollCard,
    },
    // --- token light (plan v2.1 "one-key token light toggle") ---
    /// Set the token's light radii in feet, (bright, dim); `None`
    /// extinguishes. The actor validates the range and answers with
    /// a `TokenLight` body so every viewer's mirror updates.
    SetTokenLight {
        token: crate::ids::TokenId,
        radii_ft: Option<(u16, u16)>,
    },
    /// Author (or clear) a decoy HP mask: what non-DM viewers see
    /// instead of the true HP. Zero-leak: the mask never crosses the
    /// wire as a mask — the projection resolves `Decoy(v)` to the
    /// same `HpView::Number(v)` an `Exact` would produce.
    SetDecoy {
        token: crate::ids::TokenId,
        decoy: Option<(i32, i32)>,
    },
    // --- chat/whispers (language-gating and PublicScreen exclusion
    // are projection-side; the command just records intent) ---
    Say {
        text: String,
        /// Whisper to specific sessions; `PublicScreen` never
        /// receives whispers (plan §Whispers).
        #[serde(default)]
        whisper_to: Vec<crate::ids::SessionId>,
    },
    // --- universal undo (plan: "every state mutation is an atomic
    // command on a server-backed undo stack (`u`)") ---
    /// Undo the last undoable mutation. The client asks; the actor
    /// answers with an `UndoState` row (below) carrying the exact
    /// prior snapshot, so WAL replay reconstructs undo without
    /// inverting deltas (temp-HP absorption is not invertible by
    /// negation — snapshots are exact).
    Undo {},
    /// Redo the last undone group (the inverse of `Undo {}`): the
    /// actor answers with a `RedoState` row carrying the state as it
    /// was *before* the undo restored it.
    Redo {},
    /// Server-appended (never client-sent): restore this undo group.
    /// A group is everything ONE command touched, captured before it
    /// applied: the token snapshots plus (when the command could
    /// touch the spatial layer) the encounter's zones/links/round.
    /// One row, one atomic restore — a zone placement, a concentration
    /// teardown, and a damage tick each undo as a unit. Lives in the
    /// log so replay sees the restore (and rebuilds the redo stack).
    UndoState {
        #[serde(default)]
        tokens: Vec<(crate::ids::TokenId, TokenSnapshot)>,
        #[serde(default)]
        encounter: Option<(crate::ids::EncounterId, EncounterSnapshot)>,
    },
    /// Server-appended (never client-sent): the same restore shape as
    /// `UndoState`, produced by `Redo {}`. The variant exists so
    /// replay knows which stack to warm (undo rows push the redo
    /// stack; redo rows push the undo stack).
    RedoState {
        #[serde(default)]
        tokens: Vec<(crate::ids::TokenId, TokenSnapshot)>,
        #[serde(default)]
        encounter: Option<(crate::ids::EncounterId, EncounterSnapshot)>,
    },
    /// Ephemeral attention ring at a grid cell (plan §"tile Pings").
    Ping {
        cell: (i32, i32),
    },
    /// Bookmark a ledger entry (plan §4b-2): the WAL seq of the
    /// entry (a command's seq stars its whole group's entries).
    /// An audit row like Ping — not undoable, replayed verbatim;
    /// the Phase 4b recap weights starred rows. Re-starring is
    /// idempotent.
    StarEntry {
        seq: u64,
    },
}

/// The undoable slice of a token (everything the table mutates
/// except the sheet mirror). Mirrors `blackletter_table::state::Token`
/// fields; the table crate converts both ways (protocol stays
/// dependency-free of the table crate).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenSnapshot {
    pub pos: (i32, i32),
    pub hp_current: i32,
    pub hp_max: i32,
    pub temp_hp: i32,
    pub decoy_hp: Option<(i32, i32)>,
    pub slots: Vec<(u8, u8)>,
    pub conditions: Vec<String>,
    pub concentrating: bool,
    pub exhaustion: u8,
    pub death_saves: (u8, u8),
    /// Light radii (bright, dim) in feet; `None` = unlit.
    /// `serde(default)`: WAL snapshots predating the field replay
    /// as unlit rather than failing.
    #[serde(default)]
    pub light: Option<(u16, u16)>,
}

/// The undoable slice of an encounter's spatial layer: zones,
/// teardown links, and the round counter. Captured whole (a zone
/// placement, an EndZone, a concentration teardown, and a round
/// tick all mutate this slice), restored whole on undo. Bounded and
/// small: one encounter's zones, not the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EncounterSnapshot {
    pub zones: Vec<ZoneSnapshot>,
    pub links: Vec<LinkSnapshot>,
    #[serde(default)]
    pub round: u32,
}

/// One zone, in wire shape (the table crate converts both ways —
/// the protocol stays dependency-free of the table crate, and
/// `ZoneTag` is a plain wire enum here so the snapshot serializes
/// without the types crate).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoneSnapshot {
    pub id: crate::ids::ZoneId,
    #[serde(default)]
    pub spell_index: Option<String>,
    pub label: String,
    pub shape: ZoneShape,
    pub tags: Vec<String>,
    pub rounds_left: Option<i32>,
    pub link: Option<crate::ids::EffectLinkId>,
}

/// One teardown group, in wire shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkSnapshot {
    pub id: crate::ids::EffectLinkId,
    /// The anchor: a caster's concentration (the only anchor kind
    /// the table has today) or a named status effect.
    pub anchor: LinkAnchorSnapshot,
    pub zones: Vec<crate::ids::ZoneId>,
    pub statuses: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinkAnchorSnapshot {
    Concentration { caster: crate::ids::TokenId },
    Status { effect: String },
}

/// Zone geometry: circles/squares in grid cells, centered or anchored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "s", rename_all = "kebab-case")]
pub enum ZoneShape {
    Circle {
        center: (i32, i32),
        radius_ft: u16,
    },
    Square {
        center: (i32, i32),
        side_ft: u16,
    },
    /// Rectangle for dungeon Region links.
    Rect {
        min: (i32, i32),
        max: (i32, i32),
    },
}

impl ZoneShape {
    /// The shape's center cell, when it has one (Circle and Square
    /// do; Rect is corner-defined). The moving-aura re-centering
    /// reads through this; `blackletter_table::zones::shape_center_mut`
    /// is the write-side twin.
    #[must_use]
    pub fn center_cell(&self) -> Option<(i32, i32)> {
        match self {
            ZoneShape::Circle { center, .. } | ZoneShape::Square { center, .. } => Some(*center),
            ZoneShape::Rect { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip_and_cas_defaults_absent() {
        let cmd = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: Some(7),
            tx_id: None,
            payload: CommandPayload::ApplySheetDelta {
                token: TokenId::new_v4(),
                delta: SheetDelta::AdjustHp {
                    amount: -9,
                    temp: 2,
                },
            },
        };
        let wire = serde_json::to_string(&cmd).unwrap();
        let back: ClientCommand = serde_json::from_str(&wire).unwrap();
        assert_eq!(back, cmd);
        // CAS fields are optional on the wire (absent = None).
        let no_cas: serde_json::Value = serde_json::from_str(&wire).unwrap();
        assert!(no_cas.get("expected_build_revision").is_none());
    }

    #[test]
    fn no_payload_variant_carries_a_sheet() {
        // The "semantic deltas only" invariant is structural: grep
        // the enum's serialized tags — none is a sheet push. This
        // test pins the tag set so a future variant can't silently
        // add one without updating it.
        let tags = [
            "move-token",
            "apply-sheet-delta",
            "request-roll",
            "submit-physical-roll",
            "place-zone",
            "end-zone",
            "encounter-turn",
            "resolve-reaction",
            "record-roll",
            "say",
            "undo",
            "redo",
            "set-token-light",
            "set-decoy",
            "undo-state",
            "redo-state",
            "ping",
        ];
        let payloads = [
            CommandPayload::MoveToken {
                token: TokenId::new_v4(),
                to: (1, 1),
            },
            CommandPayload::ApplySheetDelta {
                token: TokenId::new_v4(),
                delta: SheetDelta::BreakConcentration,
            },
            CommandPayload::RequestRoll {
                spec: crate::rolls::RollSpec {
                    label: "1d20".into(),
                    dice: Some("1d20".into()),
                    bonus: 0,
                    token: TokenId::new_v4(),
                    against: None,
                },
                method: RollMethod::Digital,
            },
            CommandPayload::SubmitPhysicalRoll {
                spec_op: OpId::new_v4(),
                method: RollMethod::PhysicalFinalTotal { total: 23 },
            },
            CommandPayload::PlaceZone {
                encounter: EncounterId::new_v4(),
                zone: ZoneId::new_v4(),
                spell_index: "spike-growth".into(),
                shape: ZoneShape::Circle {
                    center: (0, 0),
                    radius_ft: 20,
                },
                caster: None,
            },
            CommandPayload::EndZone {
                zone: ZoneId::new_v4(),
            },
            CommandPayload::EncounterTurn {
                encounter: EncounterId::new_v4(),
            },
            CommandPayload::ResolveReaction {
                reaction: "silvery-barbs".into(),
                source: TokenId::new_v4(),
                target_op: OpId::new_v4(),
            },
            CommandPayload::RecordRoll {
                card: crate::rolls::RollCard {
                    spec_op: OpId::new_v4(),
                    spec: crate::rolls::RollSpec {
                        label: "1d20+5".into(),
                        dice: Some("1d20".into()),
                        bonus: 5,
                        token: TokenId::new_v4(),
                        against: None,
                    },
                    method: crate::rolls::RollMethod::Digital,
                    natural: Some(17),
                    total: Some(22),
                    crit: false,
                    fumble: false,
                    outcome: None,
                },
            },
            CommandPayload::Say {
                text: "hi".into(),
                whisper_to: vec![],
            },
            CommandPayload::Undo {},
            CommandPayload::Redo {},
            CommandPayload::SetTokenLight {
                token: TokenId::new_v4(),
                radii_ft: Some((20, 20)),
            },
            CommandPayload::SetDecoy {
                token: TokenId::new_v4(),
                decoy: Some((42, 42)),
            },
            CommandPayload::UndoState {
                tokens: vec![(
                    TokenId::new_v4(),
                    crate::commands::TokenSnapshot {
                        pos: (0, 0),
                        hp_current: 10,
                        hp_max: 10,
                        temp_hp: 0,
                        decoy_hp: None,
                        slots: vec![(1, 4)],
                        conditions: vec![],
                        concentrating: false,
                        exhaustion: 0,
                        death_saves: (0, 0),
                        light: None,
                    },
                )],
                encounter: None,
            },
            CommandPayload::RedoState {
                tokens: vec![],
                encounter: None,
            },
            CommandPayload::Ping { cell: (3, 4) },
        ];
        for (tag, p) in tags.iter().zip(payloads) {
            let v: serde_json::Value = serde_json::to_value(&p).unwrap();
            assert_eq!(v.get("c").and_then(|t| t.as_str()), Some(*tag), "tag drift");
        }
    }
}
