//! Phase 3 exit gate (plan §Phase 3): a full combat encounter
//! featuring *Spike Growth* movement hazards, concentration
//! tracking, decoy HP masking, and a *Silvery Barbs* resolution —
//! end to end through the actor, then reconstructed by WAL replay.
//!
//! This is a scripted scenario, not a fuzzer: the sim_gate proptests
//! cover the invariants generically; this pins the concrete
//! table-top sequence the plan names as the phase's definition of
//! done.

use std::path::PathBuf;

use blackletter_protocol::commands::{ClientCommand, CommandPayload, ZoneShape};
use blackletter_protocol::deltas::SheetDelta;
use blackletter_protocol::ids::{EncounterId, OpId, SessionId, TokenId, ZoneId};
use blackletter_protocol::messages::MessageBody;
use blackletter_protocol::rolls::{RollMethod, RollSpec};
use blackletter_protocol::view::HpView;
use blackletter_server::actor::TableActor;
use blackletter_server::reload::CorpusHandle;
use blackletter_server::wal;
use blackletter_table::grid::Pos;
use blackletter_table::policy::Viewer;
use blackletter_table::state::{Faction, Token};

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "bl_gate_{tag}_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The corpus the gate runs against: Spike Growth (with the
/// movement-hazard zone tags) and Silvery Barbs (a reaction). The
/// real detailed corpus pack lives on the user's machine; the gate
/// pins the two rows it needs so the test is hermetic (AGENTS.md:
/// tests must not touch project-external state).
fn gate_corpus(tag: &str) -> (CorpusHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "bl_gate_corpus_{tag}_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let spells = r#"[
      {"index":"spike-growth","name":"Spike Growth","desc":["x"],"range":"150 feet","components":["V","S","M"],"material":"gravel","ritual":false,"casting_time":"1 action","level":2,"school":{"index":"transmutation","name":"Transmutation","url":""},"duration":"Up to 10 minutes","concentration":true,"classes":[],"subclasses":[],"url":"","area_of_effect":{"type":"cylinder","size":20},"zone_tags":["difficult-terrain","movement-hazard"]},
      {"index":"silvery-barbs","name":"Silvery Barbs","desc":["x"],"range":"60 feet","components":["V"],"material":null,"ritual":false,"casting_time":"1 reaction, which you take when a creature you can see within 60 feet of yourself succeeds on an attack roll, an ability check, or a saving throw","level":1,"school":{"index":"enchantment","name":"Enchantment","url":""},"duration":"Instantaneous","concentration":false,"classes":[],"subclasses":[],"url":""}
    ]"#;
    std::fs::write(dir.join("5e-SRD-Spells.json"), spells).unwrap();
    (
        CorpusHandle::load(&dir, blackletter_types::database::reference::Edition::Y2014).unwrap(),
        dir,
    )
}

fn cmd(payload: CommandPayload) -> ClientCommand {
    ClientCommand {
        op_id: OpId::new_v4(),
        expected_build_revision: None,
        expected_combat_revision: None,
        tx_id: None,
        payload,
    }
}

/// A command in transaction group `tx`: N commands sharing a tx_id
/// undo/redo as ONE unit (the plan's grouped turn).
fn cmd_tx(tx: blackletter_protocol::ids::TxId, payload: CommandPayload) -> ClientCommand {
    ClientCommand {
        tx_id: Some(tx),
        ..cmd(payload)
    }
}

/// A tx member with a caller-chosen op_id (the gate asserts the
/// Undone body names these exact ops).
fn cmd_tx_op(
    tx: blackletter_protocol::ids::TxId,
    op_id: OpId,
    payload: CommandPayload,
) -> ClientCommand {
    ClientCommand {
        op_id,
        expected_build_revision: None,
        expected_combat_revision: None,
        tx_id: Some(tx),
        payload,
    }
}

#[test]
fn spike_growth_concentration_decoy_and_silvery_barbs() {
    let dir = temp_dir("enc");
    let (corpus, corpus_dir) = gate_corpus("enc");
    let conn = wal::open(&dir.join("events.db")).unwrap();
    let mut a = TableActor::new(conn, 64);
    a.corpus = corpus;
    a.rng_seed = Some(0x5EED);

    // --- the table: a caster (concentrating, 1st-level slots to
    // pay for Barbs), a mark with a decoy, and a victim ---
    let enc = EncounterId::new_v4();
    let mut e = blackletter_table::state::Encounter {
        id: enc,
        tokens: vec![],
        zones: vec![],
        ..Default::default()
    };
    let mk = |label: &str, pos: Pos, concentrating: bool, decoy: Option<(i32, i32)>| Token {
        id: TokenId::new_v4(),
        encounter: enc,
        label: label.into(),
        pos,
        faction: Faction::Party,
        hp_current: 30,
        hp_max: 30,
        temp_hp: 0,
        decoy_hp: decoy,
        slots: vec![(1, 4), (2, 3)],
        conditions: vec![],
        concentrating,
        exhaustion: 0,
        death_saves: (0, 0),
        light: None,
        combat_revision: 0,
        sheet: None,
    };
    let caster = mk("Dorian", Pos(5, 5), true, None);
    let mark = mk("Brutus", Pos(6, 5), false, Some((30, 30)));
    let victim = mk("Rell", Pos(7, 5), false, None);
    e.tokens
        .extend([caster.clone(), mark.clone(), victim.clone()]);
    let (caster, mark, victim) = (caster.id, mark.id, victim.id);
    a.world.encounters.insert(enc, e);
    let session = SessionId::new_v4();

    // 1. Spike Growth lands: the zone's tags resolve from the
    // corpus row (the client sends only the slug), and the caster's
    // concentration links the zone to them.
    let zone = ZoneId::new_v4();
    let out = a.handle(
        session,
        &cmd(CommandPayload::PlaceZone {
            encounter: enc,
            zone,
            spell_index: "spike-growth".into(),
            shape: ZoneShape::Circle {
                center: (6, 5),
                radius_ft: 10,
            },
            caster: Some(caster),
        }),
    );
    let bodies = applied_bodies(out, "place");
    let placed = bodies
        .iter()
        .find_map(|b| match b {
            MessageBody::ZonePlaced { zone: z, tags, .. } => Some((*z, tags.clone())),
            _ => None,
        })
        .expect("ZonePlaced");
    assert_eq!(placed.0, zone);
    assert!(
        placed.1.contains(&"difficult-terrain".to_string())
            && placed.1.contains(&"movement-hazard".to_string()),
        "authored tags ride the wire: {:?}",
        placed.1
    );

    // 2. Concentration tracking: damage to the caster forces the
    // 2014 CON-save prompt (PHB: damage ends concentration unless
    // the save is made).
    let out = a.handle(
        session,
        &cmd(CommandPayload::ApplySheetDelta {
            token: caster,
            delta: SheetDelta::AdjustHp {
                amount: -9,
                temp: 0,
            },
        }),
    );
    let bodies = applied_bodies(out, "damage");
    let prompt = bodies
        .iter()
        .find_map(|b| match b {
            MessageBody::ConcentrationPrompt { caster: c, dc } => Some((*c, *dc)),
            _ => None,
        })
        .expect("CON prompt on damage while concentrating");
    assert_eq!(prompt.0, caster);
    // 2014: DC = max(10, half damage) = max(10, 4) = 10.
    assert_eq!(prompt.1, 10, "PHB 2014 concentration DC");

    // 3. The DM answers the prompt by breaking concentration: the
    // linked zone goes with it (the spell ends when concentration
    // does), and the teardown cascades.
    let out = a.handle(
        session,
        &cmd(CommandPayload::ApplySheetDelta {
            token: caster,
            delta: SheetDelta::BreakConcentration,
        }),
    );
    let bodies = applied_bodies(out, "break");
    assert!(
        bodies.iter().any(|b| matches!(b, MessageBody::ConcentrationBroken { caster: c, zones } if *c == caster && zones.contains(&zone))),
        "the zone cascades with concentration: {bodies:?}"
    );
    assert!(!a.world.encounters[&enc].zones.iter().any(|z| z.id == zone));

    // 4. Decoy HP masking: the mark carries a decoy (30/30) while
    // its truth drops to 12/30. Non-DM viewers see the decoy as a
    // plain number; the DM sees truth. Zero-leak: the wire view for
    // a Player is byte-identical to an Exact(30/30).
    a.handle(
        session,
        &cmd(CommandPayload::ApplySheetDelta {
            token: mark,
            delta: SheetDelta::AdjustHp {
                amount: -18,
                temp: 0,
            },
        }),
    );
    let e = &a.world.encounters[&enc];
    assert_eq!(e.token(mark).unwrap().hp_current, 12, "truth");
    let player = Viewer::Player(SessionId::new_v4());
    let view = e.hp_view(mark, &player, false).unwrap();
    assert_eq!(
        view,
        HpView::Number {
            current: 30,
            max: 30
        },
        "the decoy renders"
    );
    let dm = Viewer::Dm;
    match e.hp_view(mark, &dm, false).unwrap() {
        HpView::Number { current, .. } => assert_eq!(current, 12, "the DM sees truth"),
        v => panic!("DM must see numbers, got {v:?}"),
    }

    // 5. Silvery Barbs: the victim rolls (Digital, server-side),
    // the caster spends a 1st-level slot and forces the reroll.
    let spec_op = OpId::new_v4();
    let out = a.handle(
        session,
        &ClientCommand {
            op_id: spec_op,
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::RequestRoll {
                spec: RollSpec {
                    label: "1d20+7 attack".into(),
                    dice: Some("1d20".into()),
                    bonus: 7,
                    token: victim,
                    against: Some("AC 16".into()),
                },
                method: RollMethod::Digital,
            },
        },
    );
    let bodies = applied_bodies(out, "roll");
    let first = bodies
        .iter()
        .find_map(|b| match b {
            MessageBody::Roll(c) => Some(c.clone()),
            _ => None,
        })
        .expect("first card");
    let first_nat = first.natural.expect("digital natural");

    let out = a.handle(
        session,
        &cmd(CommandPayload::ResolveReaction {
            reaction: "silvery-barbs".into(),
            source: caster,
            target_op: spec_op,
        }),
    );
    let bodies = applied_bodies(out, "barbs");
    let reroll = bodies
        .iter()
        .find_map(|b| match b {
            MessageBody::Roll(c) => Some(c.clone()),
            _ => None,
        })
        .expect("forced reroll card");
    assert_eq!(reroll.spec_op, spec_op, "the reroll replaces the same card");
    assert!(
        reroll
            .outcome
            .as_deref()
            .unwrap()
            .contains("must use the new roll")
    );
    assert_eq!(
        a.world.encounters[&enc].token(caster).unwrap().slots,
        vec![(1, 3), (2, 3)],
        "a 1st-level slot paid for Barbs",
    );

    // 6. The round advances: timed zones age (the Spike Growth zone
    // is already gone, so nothing to expire — the tick must still
    // land cleanly).
    let out = a.handle(
        session,
        &cmd(CommandPayload::EncounterTurn { encounter: enc }),
    );
    applied_bodies(out, "round tick");

    // 7. WAL replay: reopen and reconstruct. The reroll result must
    // be identical (the RecordRoll row carries it — no re-roll),
    // the slot spend must land exactly once, and the zone must be
    // gone (placed, then cascaded).
    let seq_live = a.seq;
    let conn = wal::open(&dir.join("events.db")).unwrap();
    let mut a2 = TableActor::new(conn, 64);
    a2.corpus = CorpusHandle::load(
        &corpus_dir,
        blackletter_types::database::reference::Edition::Y2014,
    )
    .unwrap();
    // Fresh world: replay must build the whole table from rows.
    let fresh = blackletter_table::state::Encounter {
        id: enc,
        tokens: vec![caster_tok(&caster), mark_tok(&mark), victim_tok(&victim)],
        zones: vec![],
        ..Default::default()
    };
    a2.world.encounters.insert(enc, fresh);
    let applied = a2.replay().unwrap();
    assert!(applied > 0, "rows replayed");
    assert_eq!(a2.seq, seq_live, "seq matches the live actor");
    let e2 = &a2.world.encounters[&enc];
    assert_eq!(
        e2.token(mark).unwrap().hp_current,
        12,
        "truth reconstructed"
    );
    assert_eq!(
        e2.token(mark).unwrap().decoy_hp,
        Some((30, 30)),
        "mask reconstructed"
    );
    assert_eq!(
        e2.token(caster).unwrap().slots,
        vec![(1, 3), (2, 3)],
        "slot spent once"
    );
    assert!(e2.zones.is_empty(), "zone placed then cascaded");
    let card = a2
        .cards
        .iter()
        .find(|c| c.spec_op == spec_op)
        .expect("card after replay");
    assert_eq!(
        card.natural, reroll.natural,
        "the reroll replays identically"
    );
    let _ = first_nat; // the first roll's face is superseded by the forced reroll

    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&corpus_dir).ok();
}

/// Unwrap an Applied outcome's bodies (the gate's steps must all
/// apply; a Rejected/Duplicate is a gate failure with a named step).
fn applied_bodies(o: blackletter_server::actor::Outcome, step: &str) -> Vec<MessageBody> {
    match o {
        blackletter_server::actor::Outcome::Applied { bodies, .. } => bodies,
        other => panic!("[{step}] expected Applied, got {other:?}"),
    }
}

/// The plan's Phase 3b exit gate: a scripted turn (move -> zone ->
/// damage) sent as ONE transaction reverts with ONE `u`, and WAL
/// replay rebuilds the same merged undo group. Rolls/reactions ride
/// the same tx on the client (RequestRoll is not undoable — its
/// audit row stays in history even when the turn is reverted, which
/// is the plan's "the log keeps both rolls" rule).
#[test]
fn scripted_turn_reverts_as_one_tx_group() {
    let dir = temp_dir("tx");
    let (corpus, corpus_dir) = gate_corpus("tx");
    let conn = wal::open(&dir.join("events.db")).unwrap();
    let mut a = TableActor::new(conn, 64);
    a.corpus = corpus;

    let enc = EncounterId::new_v4();
    let caster = TokenId::new_v4();
    let victim = TokenId::new_v4();
    let mut e = blackletter_table::state::Encounter {
        id: enc,
        tokens: vec![caster_tok(&caster), victim_tok(&victim)],
        zones: vec![],
        ..Default::default()
    };
    // The victim starts away from the origin so the move is visible.
    e.token_mut(victim).unwrap().pos = Pos(5, 5);
    a.world.encounters.insert(enc, e);
    let session = SessionId::new_v4();

    // One transaction: move the victim, place Spike Growth (the
    // caster concentrates), damage the victim. Three commands, one
    // tx_id — the AoE-turn shape the plan describes.
    let tx = blackletter_protocol::ids::TxId::new_v4();
    let zone = ZoneId::new_v4();
    let move_op = OpId::new_v4();
    let zone_op = OpId::new_v4();
    let dmg_op = OpId::new_v4();
    let out = a.handle(
        session,
        &cmd_tx_op(
            tx,
            move_op,
            CommandPayload::MoveToken {
                token: victim,
                to: (1, 1),
            },
        ),
    );
    let bodies = applied_bodies(out, "move");
    assert!(
        bodies.iter().any(|b| matches!(b, MessageBody::Applied { op_id, tx_id: Some(t), .. } if *op_id == move_op && *t == tx)),
        "the ack echoes the tx: {bodies:?}"
    );
    a.handle(
        session,
        &cmd_tx_op(
            tx,
            zone_op,
            CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "spike-growth".into(),
                shape: ZoneShape::Circle {
                    center: (1, 1),
                    radius_ft: 20,
                },
                caster: Some(caster),
            },
        ),
    );
    a.handle(
        session,
        &cmd_tx_op(
            tx,
            dmg_op,
            CommandPayload::ApplySheetDelta {
                token: victim,
                delta: SheetDelta::AdjustHp {
                    amount: -9,
                    temp: 0,
                },
            },
        ),
    );
    {
        let e = &a.world.encounters[&enc];
        assert_eq!(e.token(victim).unwrap().pos, Pos(1, 1), "moved");
        assert!(e.zone(zone).is_some(), "zone placed");
        assert_eq!(e.token(victim).unwrap().hp_current, 21, "damaged");
    }

    // ONE undo reverts the WHOLE group: position, zone, and HP all
    // come back together.
    let out = a.handle(session, &cmd(CommandPayload::Undo {}));
    let bodies = applied_bodies(out, "undo");
    let undone = bodies
        .iter()
        .find_map(|b| match b {
            MessageBody::Undone { target_ops, .. } => Some(target_ops.clone()),
            _ => None,
        })
        .expect("the Undone body");
    assert_eq!(
        undone,
        vec![move_op, zone_op, dmg_op],
        "the body names every reverted op (the client strikes all three entries)"
    );
    {
        let e = &a.world.encounters[&enc];
        assert_eq!(
            e.token(victim).unwrap().pos,
            Pos(5, 5),
            "the move is reverted"
        );
        assert!(e.zone(zone).is_none(), "the zone is gone again");
        assert_eq!(
            e.token(victim).unwrap().hp_current,
            30,
            "the damage is reverted"
        );
    }

    // Redo re-applies the whole group as one unit.
    a.handle(session, &cmd(CommandPayload::Redo {}));
    {
        let e = &a.world.encounters[&enc];
        assert_eq!(e.token(victim).unwrap().pos, Pos(1, 1), "moved again");
        assert!(e.zone(zone).is_some(), "zone back");
        assert_eq!(e.token(victim).unwrap().hp_current, 21, "damage back");
    }

    // Replay: a fresh actor over the same WAL rebuilds the merged
    // group — one undo after replay reverts the whole turn.
    let seq_live = a.seq;
    let conn = wal::open(&dir.join("events.db")).unwrap();
    let mut a2 = TableActor::new(conn, 64);
    a2.corpus = CorpusHandle::load(
        &corpus_dir,
        blackletter_types::database::reference::Edition::Y2014,
    )
    .unwrap();
    let fresh = blackletter_table::state::Encounter {
        id: enc,
        tokens: vec![caster_tok(&caster), {
            let mut t = victim_tok(&victim);
            t.pos = Pos(5, 5);
            t
        }],
        zones: vec![],
        ..Default::default()
    };
    a2.world.encounters.insert(enc, fresh);
    let applied = a2.replay().unwrap();
    assert!(applied > 0, "rows replayed");
    assert_eq!(a2.seq, seq_live, "seq matches the live actor");
    {
        let e = &a2.world.encounters[&enc];
        assert_eq!(
            e.token(victim).unwrap().pos,
            Pos(1, 1),
            "replay rebuilt the turn"
        );
        assert!(e.zone(zone).is_some(), "replay rebuilt the zone");
        assert_eq!(
            e.token(victim).unwrap().hp_current,
            21,
            "replay rebuilt the damage"
        );
    }
    // The replayed undo stack holds ONE merged group for the tx (the
    // redo arm's inverse capture is on top of it; the merged group
    // sits beneath). Undo after replay reverts the whole turn again.
    a2.handle(session, &cmd(CommandPayload::Undo {}));
    {
        let e = &a2.world.encounters[&enc];
        assert_eq!(
            e.token(victim).unwrap().pos,
            Pos(5, 5),
            "replay's group reverts atomically"
        );
        assert!(e.zone(zone).is_none(), "zone gone again after replay-undo");
        assert_eq!(
            e.token(victim).unwrap().hp_current,
            30,
            "HP back after replay-undo"
        );
    }

    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&corpus_dir).ok();
}

fn caster_tok(id: &TokenId) -> Token {
    Token {
        id: *id,
        encounter: EncounterId::new_v4(), // overwritten below by the fresh encounter id
        label: "Dorian".into(),
        pos: Pos(5, 5),
        faction: Faction::Party,
        hp_current: 30,
        hp_max: 30,
        temp_hp: 0,
        decoy_hp: None,
        slots: vec![(1, 4), (2, 3)],
        conditions: vec![],
        concentrating: true,
        exhaustion: 0,
        death_saves: (0, 0),
        light: None,
        combat_revision: 0,
        sheet: None,
    }
}

fn mark_tok(id: &TokenId) -> Token {
    let mut t = caster_tok(id);
    t.label = "Brutus".into();
    t.concentrating = false;
    t.decoy_hp = Some((30, 30));
    t
}

fn victim_tok(id: &TokenId) -> Token {
    let mut t = caster_tok(id);
    t.label = "Rell".into();
    t.concentrating = false;
    t
}
