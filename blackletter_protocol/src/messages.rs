//! Server → client messages. The client is a projection consumer:
//! the server sends *viewer-resolved* state (views, cards, deltas),
//! never raw TableState. `PlayerProjection` is the per-viewer snapshot
//! a client renders on connect/reconnect; after that, incremental
//! broadcasts.

use serde::{Deserialize, Serialize};

use crate::ids::{EncounterId, OpId, SessionId, TokenId, ZoneId};
use crate::rolls::RollCard;
use crate::view::{HpView, SlotView};

/// What a client receives. `seq` lets a reconnecting client ask for
/// everything after its last seen seq (the WAL's replay tail).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerMessage {
    pub seq: u64,
    pub body: MessageBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "kebab-case")]
pub enum MessageBody {
    /// First message on a session: the viewer's own identity + full
    /// projection snapshot.
    Welcome(Welcome),
    /// Ack of an applied command (dedup: a replayed op_id acks with
    /// `duplicate: true` and no state change).
    Applied {
        op_id: OpId,
        #[serde(default)]
        duplicate: bool,
        /// The command's transaction group (echoed so the client's
        /// ledger can collapse an N-command turn under one parent
        /// row — the plan's parent_seq, client-side, no new table).
        #[serde(default)]
        tx_id: Option<crate::ids::TxId>,
    },
    /// Rejected command: CAS mismatch, illegal move, dedup window
    /// miss with stale revision, etc. Reason is human text — the
    /// client shows it; logic keys off `kind`.
    Rejected {
        op_id: OpId,
        kind: RejectKind,
        reason: String,
    },
    /// Per-token HP view *as this viewer may see it* (zero-leak:
    /// already policy-resolved server-side).
    TokenHp {
        token: TokenId,
        hp: HpView,
    },
    /// An HP change landed: the signed effective delta (negative =
    /// damage dealt after temp absorption, positive = healing) plus
    /// the resulting view. Two jobs: the mirror re-syncs its token
    /// (previously HP was seed-time only — nothing fed it), and the
    /// table log records the change as a `Delta` span.
    /// DM-cockpit state like `DecoySet`: the transport's policy
    /// filter sends it only to viewers entitled to the number
    /// (Phase 4 fan-out); the local app's DM window reads it
    /// directly. `hp` rides the projection type so a filtered copy
    /// can carry a Band/Decoy view without a new shape.
    HpDelta {
        token: TokenId,
        delta: i32,
        hp: HpView,
    },
    TokenSlots {
        token: TokenId,
        slots: SlotView,
    },
    /// Token placement/movement the viewer may see (hidden tokens are
    /// simply absent from a PublicScreen projection — absence, not a
    /// "hidden" flag).
    TokenPlaced {
        token: TokenId,
        encounter: EncounterId,
        pos: (i32, i32),
        label: String,
    },
    TokenMoved {
        token: TokenId,
        from: (i32, i32),
        to: (i32, i32),
    },
    /// Token light radii changed (bright, dim) in feet; `None` =
    /// extinguished. Broadcast to every viewer allowed to see the
    /// token (light is observable — a lit torch is not a secret).
    TokenLight {
        token: TokenId,
        radii_ft: Option<(u16, u16)>,
    },
    TokenRemoved {
        token: TokenId,
    },
    ZonePlaced {
        zone: ZoneId,
        encounter: EncounterId,
        label: String,
        shape: crate::commands::ZoneShape,
        /// Zone tags the viewer may see (a Hidden zone is invisible
        /// to players until detected — the row simply isn't sent).
        tags: Vec<String>,
        /// The caster whose concentration this zone rides, when it
        /// rides one (the tether the mirror renders and the effects
        /// sidebar names). `serde(default)`: WAL rows predating the
        /// field replay as untethered.
        #[serde(default)]
        caster: Option<TokenId>,
    },
    ZoneEnded {
        zone: ZoneId,
    },
    /// A live zone's shape changed without ending: today only the
    /// re-centering of a moving-aura zone (a `moving-aura` tagged
    /// zone rides its caster's cell, so every `MoveToken` moves it).
    /// The mirror replaces the view's shape and respawns the quad —
    /// the same body shape undo's restore diff emits, so no new
    /// client machinery is needed.
    ZoneUpdated {
        zone: ZoneId,
        shape: crate::commands::ZoneShape,
    },
    /// A decoy mask was authored (or cleared) on a token. DM-cockpit
    /// state: the transport's viewer filter sends this to DM viewers
    /// only — non-DM viewers learn nothing (their HP views already
    /// carry the masked number through the projection).
    DecoySet {
        token: TokenId,
        decoy: Option<(i32, i32)>,
    },
    /// A concentration holder took damage: the DM owes a CON save
    /// (2014 PHB: DC 10 or half the damage, whichever is higher).
    /// The prompt is a message, not a modal — the DM resolves it
    /// with `y` (teardown) or ignores it (success).
    ConcentrationPrompt {
        caster: TokenId,
        /// The save DC, computed server-side from the damage dealt.
        dc: u8,
    },
    /// A concentration anchor broke (failed save, `y`, or expiry):
    /// every linked zone tore down in one cascade.
    ConcentrationBroken {
        caster: TokenId,
        zones: Vec<ZoneId>,
    },
    /// A zone's tether changed (LinkZone): the zone now rides
    /// `caster`'s concentration. `None` caster = the tether was
    /// removed (the zone stands alone again). The mirror keeps the
    /// pair so tether rendering and the effects sidebar can name the
    /// caster; undo's restore diff re-emits it (or ZoneEnded) so the
    /// client converges without a re-seed.
    ZoneLinked {
        zone: ZoneId,
        caster: Option<TokenId>,
    },
    /// A token's concentration-holder flag changed (a tether made or
    /// dropped it): the rail's status pill and the inspector follow.
    /// The flag is the actor's truth (2014 concentration is
    /// exclusive); clients never set it directly.
    ConcentrationSet {
        token: TokenId,
        concentrating: bool,
    },
    /// The round advanced; `expired` zones hit their duration cap
    /// and tore down with it.
    RoundAdvanced {
        encounter: EncounterId,
        round: u32,
        expired: Vec<ZoneId>,
    },
    Roll(RollCard),
    Chat {
        from: String,
        text: String,
        /// True when this viewer is a whisper recipient (the message
        /// was addressed to them; PublicScreen never receives these).
        whisper: bool,
    },
    /// An undo landed: the group's subjects were restored to their
    /// prior snapshots (the client re-reads them from the resulting
    /// state; the body exists so viewers can animate/annotate).
    /// `tokens`/`encounters` name what the restore touched — the
    /// client strikes the log entry for the undone op and re-syncs
    /// each subject (tokens via fresh HP/slot views, encounters via
    /// ZoneEnded/ZonePlaced replays).
    Undone {
        /// The `Undo {}` command's own op (acks like any command).
        op_id: OpId,
        /// The command that was reverted — the client log strikes
        /// the entry carrying this op.
        target_op: OpId,
        /// Every op the merged group reverted (a tx group's N
        /// commands: the client strikes all their entries). Empty
        /// means "just target_op" (pre-tx rows).
        #[serde(default)]
        target_ops: Vec<OpId>,
        #[serde(default)]
        tokens: Vec<TokenId>,
        #[serde(default)]
        encounters: Vec<EncounterId>,
    },
    /// A redo landed: the same shape as `Undone` (the restore moved
    /// state forward again).
    Redone {
        op_id: OpId,
        target_op: OpId,
        /// Every op the merged group re-applied (see `Undone`).
        #[serde(default)]
        target_ops: Vec<OpId>,
        #[serde(default)]
        tokens: Vec<TokenId>,
        #[serde(default)]
        encounters: Vec<EncounterId>,
    },
    /// Ephemeral attention ring at a grid cell (plan §"tile Pings").
    Pinged {
        cell: (i32, i32),
    },
    /// INTERNAL routing body (never crosses the wire as-is): a
    /// whisper addressed to specific sessions. The transport's
    /// fan-out converts it — recipients receive `Chat { whisper:
    /// true }`, non-recipients receive NOTHING (absent, not
    /// flagged; plan §Whispers), and the DM sees it as their own
    /// whisper line.
    Whispered {
        to: Vec<SessionId>,
        from: String,
        text: String,
    },
    /// Custom-content passthrough (the ecosystem's escape hatch):
    /// campaign crates and house-rule scripts ride kinds the core
    /// protocol never learns. The transport fans these to every
    /// session by default; a campaign can register a filter hook
    /// to apply its own visibility policy.
    Custom {
        kind: String,
        payload: serde_json::Value,
    },
    /// A ledger entry was bookmarked (plan §4b-2): the client log
    /// marks every entry carrying this WAL seq with a star.
    Starred {
        seq: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub session: SessionId,
    pub seq: u64,
    /// Everything this viewer may currently see, resolved.
    pub projection: PlayerProjection,
}

/// The per-viewer snapshot (plan Phase 1: `PlayerProjection`). The
/// projection engine builds one per viewer role; a reconnecting
/// client gets a fresh one plus the WAL tail after `seq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PlayerProjection {
    pub tokens: Vec<ProjectionToken>,
    pub zones: Vec<ProjectionZone>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectionToken {
    pub token: TokenId,
    pub encounter: EncounterId,
    pub pos: (i32, i32),
    pub label: String,
    pub hp: HpView,
    pub slots: SlotView,
    /// Condition names visible to this viewer.
    pub conditions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectionZone {
    pub zone: ZoneId,
    pub encounter: EncounterId,
    pub label: String,
    pub shape: crate::commands::ZoneShape,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RejectKind {
    /// CAS mismatch: expected revision != current.
    StaleRevision,
    /// op_id seen before (inside the dedup ring): no double-apply.
    Duplicate,
    /// Server re-pathed or refused the move (terrain, occupancy).
    IllegalMove,
    /// Viewer lacks permission for the command's subject.
    NotPermitted,
    /// Payload references an unknown id (token/zone/encounter).
    UnknownId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_round_trips_and_defaults_empty() {
        let w = Welcome {
            session: SessionId::new_v4(),
            seq: 41,
            projection: PlayerProjection::default(),
        };
        let msg = ServerMessage {
            seq: 42,
            body: MessageBody::Welcome(w),
        };
        let wire = serde_json::to_string(&msg).unwrap();
        let back: ServerMessage = serde_json::from_str(&wire).unwrap();
        assert_eq!(back, msg);
        match &msg.body {
            MessageBody::Welcome(w) => {
                assert!(w.projection.tokens.is_empty());
                assert!(w.projection.zones.is_empty());
            }
            _ => panic!("expected welcome"),
        }
    }
}
