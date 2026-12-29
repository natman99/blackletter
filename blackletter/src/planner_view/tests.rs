//! Planner tests.

use super::*;
use blackletter_types::build::{BuildSpec, ClassEntry};
use blackletter_types::database::reference::Edition;
use gpui::TestAppContext;

fn test_corpus() -> Arc<Corpus> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
}

fn spec() -> BuildSpec {
    BuildSpec {
        name: "Testey".into(),
        race: "elf".into(),
        subrace: Some("high-elf".into()),
        classes: vec![ClassEntry {
            class: "wizard".into(),
            levels: 1,
            subclass: Some("evocation".into()),
        }],
        background: "acolyte".into(),
        scores: [
            ("str", 13),
            ("dex", 14),
            ("con", 15),
            ("int", 16),
            ("wis", 12),
            ("cha", 8),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect(),
        choices: blackletter_types::build::Choices {
            skills: ["arcana", "history"].map(String::from).to_vec(),
            equipment: ["quarterstaff", "component-pouch", "scholars-pack", "amulet"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        },
        spells: blackletter_types::build::SpellPicks {
            cantrips: ["fire-bolt", "light", "mage-hand"]
                .map(String::from)
                .to_vec(),
            known: [
                "magic-missile",
                "shield",
                "detect-magic",
                "burning-hands",
                "charm-person",
                "feather-fall",
            ]
            .map(String::from)
            .to_vec(),
            ..Default::default()
        },
        ..Default::default()
    }
}

thread_local! {
    static COMMIT: std::cell::RefCell<Option<Character>> =
        const { std::cell::RefCell::new(None) };
}

fn planner(cx: &mut TestAppContext) -> gpui::WindowHandle<PlannerView> {
    planner_with(cx, test_corpus())
}

fn planner_with(cx: &mut TestAppContext, c: Arc<Corpus>) -> gpui::WindowHandle<PlannerView> {
    cx.update(|cx| {
        cx.bind_keys(planner_keys());
        cx.bind_keys(crate::picker::picker_keys());
    });
    let window = cx.add_window(|_, cx| {
        PlannerView::new(
            c.clone(),
            move |ch, _w, _cx| COMMIT.with(|s| *s.borrow_mut() = Some(ch)),
            cx,
        )
    });
    window
        .update(cx, |view, window, cx| {
            window.focus(&view.focus_handle(cx), cx)
        })
        .unwrap();
    window
}

fn press(window: &gpui::WindowHandle<PlannerView>, key: &str, cx: &mut TestAppContext) {
    cx.simulate_keystrokes((*window).into(), key);
    cx.run_until_parked();
}

#[gpui::test]
fn forking_leveling_and_building_a_branch_diffs_against_the_sheet(cx: &mut TestAppContext) {
    let view = planner(cx);
    let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
    view.update(cx, |p, _w, cx| p.load(&base, None, cx))
        .unwrap();
    assert!(view.read_with(cx, |p, _| p.spec.is_some()).unwrap());
    press(&view, "f", cx);
    assert!(view.read_with(cx, |p, _| p.branch.is_some()).unwrap());
    for _ in 0..4 {
        press(&view, "+", cx);
    }
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        assert_eq!(b.classes[0].levels, 5);
        assert!(
            b.progression.levels.iter().any(|lc| lc.level == 4),
            "ASI autofilled at 4"
        );
        assert!(b.spells.known.len() >= 7, "spellbook autofilled");
    })
    .unwrap();
    press(&view, "r", cx);
    view.update(cx, |p, _, _| {
        assert!(!p.busy, "compute settled");
        let bc = p.branch_char.clone().unwrap_or_else(|| {
            panic!("build failed: {}", p.status);
        });
        assert_eq!(bc.classes.total_level(), 5);
        assert!(!p.deltas.is_empty(), "diff populated");
        assert!(p.deltas.iter().any(|d| d.field == "level"));
    })
    .unwrap();
    press(&view, "c", cx);
    let committed = COMMIT.with(|s| s.borrow_mut().take());
    assert_eq!(committed.unwrap().classes.total_level(), 5);
}

#[gpui::test]
fn cursor_edits_swap_an_asi_for_a_feat_and_cycle_the_subclass(cx: &mut TestAppContext) {
    let view = planner(cx);
    let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
    view.update(cx, |p, _w, cx| p.load(&base, None, cx))
        .unwrap();
    press(&view, "f", cx);
    for _ in 0..4 {
        press(&view, "+", cx);
    }
    // Cursor to character level 4 (the autofilled ASI row), swap it
    // for a feat: the SRD corpus's only feat is Grappler (STR 13).
    for _ in 0..3 {
        press(&view, "j", cx);
    }
    press(&view, "t", cx);
    // `t` opens the feat picker; enter takes the highlighted row.
    assert!(
        view.read_with(cx, |p, _| p.picker.is_some()).unwrap(),
        "t opened the feat picker"
    );
    press(&view, "enter", cx);
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        let lc = b
            .progression
            .levels
            .iter()
            .find(|lc| lc.level == 4)
            .unwrap();
        assert_eq!(lc.feat.as_deref(), Some("Grappler"), "feat pick landed");
        assert!(lc.asi.is_empty(), "ASI cleared by the feat");
    })
    .unwrap();
    press(&view, "r", cx);
    view.update(cx, |p, _, _| {
        let bc = p
            .branch_char
            .clone()
            .unwrap_or_else(|| panic!("build failed: {}", p.status));
        assert!(
            bc.feats.iter().any(|f| f.name == "Grappler"),
            "feat granted on the branch sheet"
        );
    })
    .unwrap();
    // `a` on the same level: the ability picker replaces the feat
    // with +2 to the filtered pick.
    press(&view, "a", cx);
    assert!(
        view.read_with(cx, |p, _| p.picker.is_some()).unwrap(),
        "a opened the ability picker"
    );
    press(&view, "i n t enter", cx);
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        let lc = b
            .progression
            .levels
            .iter()
            .find(|lc| lc.level == 4)
            .unwrap();
        assert_eq!(lc.asi.get("int").copied(), Some(2), "ability pick landed");
        assert!(lc.feat.is_none(), "the feat cleared by the ASI");
    })
    .unwrap();
    // Subclass picking on the same branch. The SRD publishes one
    // wizard school (Evocation), so the picker has one row — what
    // must be visible is that the pick landed and reported.
    press(&view, "s", cx);
    assert!(
        view.read_with(cx, |p, _| p.picker.is_some()).unwrap(),
        "s opened the subclass picker"
    );
    press(&view, "enter", cx);
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        assert_eq!(b.classes[0].subclass.as_deref(), Some("evocation"));
        assert!(
            p.status.contains("subclass set"),
            "pick reported: {}",
            p.status
        );
        assert!(p.picker.is_none(), "the picker closed on the pick");
    })
    .unwrap();
}

#[gpui::test]
fn x_pins_assertions_beside_the_sheet_and_edits_turn_them_red(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("blackletter-assert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sheet_path = dir.join("testey.json");
    let view = planner(cx);
    let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
    view.update(cx, |p, _w, cx| p.load(&base, Some(&sheet_path), cx))
        .unwrap();
    press(&view, "x", cx);
    let expect_path = dir.join("testey-expect.json");
    assert!(expect_path.exists(), "pin wrote the expect file");
    view.update(cx, |p, _, _| {
        assert!(p.assert_broken.is_empty(), "fresh pin holds")
    })
    .unwrap();
    // An edit that breaks a pin turns the line red on the next load.
    let mut bumped = base.clone();
    bumped.health.max += 5;
    view.update(cx, |p, _w, cx| p.load(&bumped, Some(&sheet_path), cx))
        .unwrap();
    view.update(cx, |p, _, _| {
        assert!(!p.assert_broken.is_empty(), "broken pin surfaces");
        assert!(p.assert_broken.iter().any(|m| m.starts_with("hp_total")));
    })
    .unwrap();
    press(&view, "shift-x", cx);
    assert!(!expect_path.exists(), "shift-x cleared the file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_subrace_level_prerequisite_resolves_against_the_subrace_row() {
    // SCAG battlerager's gate is "Mountain Dwarf": the parent race
    // (Dwarf) does NOT satisfy it, the SUBRACE row does. The
    // vendored SRD only ships hill-dwarf, so the gate is modeled
    // with that subrace (the pack corpus covers mountain-dwarf in
    // the CLI suite).
    let mut corpus = Corpus::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
        Edition::Y2014,
    )
    .expect("vendored corpus loads");
    if let Some(ev) = corpus
        .subclasses
        .iter_mut()
        .find(|s| s.index == "evocation")
    {
        ev.prerequisite = "Hill Dwarf".into();
    }
    assert!(race_prereq_ok(
        &corpus,
        "evocation",
        "dwarf",
        Some("hill-dwarf")
    ));
    assert!(!race_prereq_ok(&corpus, "evocation", "dwarf", None));
    assert!(!race_prereq_ok(
        &corpus,
        "evocation",
        "elf",
        Some("high-elf")
    ));
}

#[gpui::test]
fn multiclass_level_bumps_keep_level_order_and_stay_buildable(cx: &mut TestAppContext) {
    // The 2026-12-11 live-check hole: `+` grew classes[0] but left
    // progression.level_order stale, so every multiclass branch
    // rebuilt invalid. The order list must move in lockstep.
    let view = planner(cx);
    let s = BuildSpec {
        name: "McTest".into(),
        race: "human".into(),
        classes: vec![
            ClassEntry {
                class: "wizard".into(),
                levels: 3,
                subclass: Some("evocation".into()),
            },
            ClassEntry {
                class: "fighter".into(),
                levels: 1,
                subclass: None,
            },
        ],
        background: "acolyte".into(),
        scores: [
            ("str", 14),
            ("dex", 14),
            ("con", 14),
            ("int", 15),
            ("wis", 10),
            ("cha", 8),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect(),
        choices: blackletter_types::build::Choices {
            skills: ["arcana", "history"].map(String::from).to_vec(),
            equipment: ["quarterstaff", "component-pouch", "scholars-pack", "amulet"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        },
        spells: blackletter_types::build::SpellPicks {
            cantrips: ["fire-bolt", "light", "mage-hand"]
                .map(String::from)
                .to_vec(),
            known: [
                "magic-missile",
                "shield",
                "detect-magic",
                "burning-hands",
                "charm-person",
                "feather-fall",
                "identify",
                "illusory-script",
                "jump",
                "longstrider",
            ]
            .map(String::from)
            .to_vec(),
            ..Default::default()
        },
        progression: blackletter_types::build::Progression {
            level_order: Some(["wizard", "wizard", "fighter"].map(String::from).to_vec()),
            ..Default::default()
        },
        ..Default::default()
    };
    let base = execute_build(&test_corpus(), &s, Some(7)).expect("mc base builds");
    view.update(cx, |p, _w, cx| p.load(&base, None, cx))
        .unwrap();
    press(&view, "f", cx);
    press(&view, "+", cx);
    press(&view, "+", cx);
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        assert_eq!(b.classes[0].levels, 5, "cursor-less + grows entry 0");
        let order = b.progression.level_order.clone().unwrap();
        assert_eq!(order.len(), 5, "order grew in lockstep: {order:?}");
        assert_eq!(order[4], "wizard");
        assert_eq!(b.classes[0].subclass.as_deref(), Some("evocation"));
        assert_eq!(b.spells.cantrips.len(), 4);
        assert_eq!(b.spells.known.len(), 14);
    })
    .unwrap();
    press(&view, "r", cx);
    view.update(cx, |p, _, _| {
        assert!(p.branch_char.is_some(), "branch builds: {}", p.status);
    })
    .unwrap();
    // Four peels from level 6: three wizard levels, then the
    // fighter's only level, which drops the entry and its order
    // mention outright.
    for _ in 0..4 {
        press(&view, "-", cx);
    }
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        assert_eq!(b.classes.len(), 1, "fighter entry peeled away");
        assert_eq!(b.classes[0].levels, 2);
        assert_eq!(b.progression.level_order.clone().unwrap().len(), 1);
        assert_eq!(b.spells.cantrips.len(), 3, "spell counts shrink");
        assert_eq!(b.spells.known.len(), 8);
    })
    .unwrap();
    press(&view, "r", cx);
    view.update(cx, |p, _, _| {
        assert!(p.branch_char.is_some(), "peeled stack builds: {}", p.status)
    })
    .unwrap();
}

#[gpui::test]
fn asi_autofill_tracks_the_sequence_and_the_score_cap(cx: &mut TestAppContext) {
    // Live check 2026-12-12 (mc_sorlock peel): autofill seeded its
    // ASI walk with each entry's TOTAL levels, so ASI levels came
    // out of class levels like 17..20 — the real ASI levels lost
    // their entries ("level 18 grants an ASI — the spec must give
    // feat or asi for it") and the retained ones were dropped.
    // Grow a level-1 wizard to 12: ASIs must land at 4/8/12, and
    // after peeling to 10 at 4/8, building both times. The cap
    // matters too: INT 16 -> 18 -> 20 -> 22 is rejected, so the
    // third ASI must spill to the next score below 20.
    let view = planner(cx);
    let base = execute_build(&test_corpus(), &spec(), Some(3)).expect("base builds");
    view.update(cx, |p, _w, cx| p.load(&base, None, cx))
        .unwrap();
    press(&view, "f", cx);
    for _ in 0..11 {
        press(&view, "+", cx);
    }
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        assert_eq!(b.classes[0].levels, 12);
        let mut rows: Vec<i64> = b
            .progression
            .levels
            .iter()
            .filter(|lc| !lc.asi.is_empty() || lc.feat.is_some())
            .map(|lc| lc.level)
            .collect();
        rows.sort();
        assert_eq!(rows, vec![4, 8, 12], "ASI rows track the sequence");
        let third = b
            .progression
            .levels
            .iter()
            .find(|lc| lc.level == 12)
            .unwrap();
        assert!(
            third
                .asi
                .iter()
                .all(|(k, v)| { b.scores.get(k).is_none_or(|base| base + v <= 20) }),
            "ASI respects the 20 cap: {:?}",
            third.asi
        );
    })
    .unwrap();
    press(&view, "r", cx);
    view.update(cx, |p, _, _| {
        assert!(p.branch_char.is_some(), "grown stack builds: {}", p.status)
    })
    .unwrap();
    for _ in 0..2 {
        press(&view, "-", cx);
    }
    view.update(cx, |p, _, _| {
        let b = p.branch.clone().unwrap();
        assert_eq!(b.classes[0].levels, 10);
        let mut rows: Vec<i64> = b
            .progression
            .levels
            .iter()
            .filter(|lc| !lc.asi.is_empty() || lc.feat.is_some())
            .map(|lc| lc.level)
            .collect();
        rows.sort();
        assert_eq!(rows, vec![4, 8], "the ungranted ASI row is dropped");
    })
    .unwrap();
    press(&view, "r", cx);
    view.update(cx, |p, _, _| {
        assert!(p.branch_char.is_some(), "peeled stack builds: {}", p.status)
    })
    .unwrap();
}

#[gpui::test]
fn subclass_race_prerequisite_gates_autofill_and_cycling(cx: &mut TestAppContext) {
    // TCE bladesinging's "Prerequisite: Elf or Half-Elf" modeled as
    // the subclass row's `prerequisite`. A gated race's branch must
    // (a) never cycle INTO the gated subclass via `s`, and (b) if
    // the archetype is forced (only option), rebuild with the
    // validator NAMING the violation.
    let mut corpus = Corpus::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
        Edition::Y2014,
    )
    .expect("vendored corpus loads");
    if let Some(ev) = corpus
        .subclasses
        .iter_mut()
        .find(|s| s.index == "evocation")
    {
        ev.prerequisite = "Elf or Half-Elf".into();
    }
    let corpus = std::sync::Arc::new(corpus);
    // Base sheet is the (legal) high elf; the DWARF only appears as
    // a branch race mutation — execute_build enforces the gate, so
    // a dwarf+evocation base could not be built at all.
    let mut s = spec();
    s.classes[0].levels = 2;
    s.spells.known.extend(
        ["identify", "illusory-script"]
            .map(String::from)
            .into_iter(),
    );
    let base = execute_build(&corpus, &s, Some(7)).expect("elf wizard 2 builds");
    let window = planner_with(cx, corpus.clone());
    window
        .update(cx, |p, _w, cx| p.load(&base, None, cx))
        .unwrap();
    press(&window, "f", cx);
    window
        .update(cx, |p, _, _| {
            let mut b = p.branch.clone().unwrap();
            b.race = "dwarf".into();
            b.subrace = None;
            b.choices.race_cantrips.clear();
            b.choices.tools = ["smiths-tools"].map(String::from).to_vec();
            p.branch = Some(b);
        })
        .unwrap();
    press(&window, "+", cx); // to level 3: archetype prompt at 2
    window
        .update(cx, |p, _, _| {
            let b = p.branch.clone().unwrap();
            assert_eq!(
                b.classes[0].subclass.as_deref(),
                Some("evocation"),
                "forced pick so validation can name the gate"
            );
        })
        .unwrap();
    press(&window, "r", cx);
    window
        .update(cx, |p, _, _| {
            assert!(
                p.branch_char.is_none() && p.status.contains("requires prerequisite"),
                "validator names the gate: {}",
                p.status
            );
        })
        .unwrap();
    // `s` on an ungated race still cycles normally; on the dwarf
    // the gated option never enters the cycle list.
    window
        .update(cx, |_p, _, _| {
            let elf = spec();
            let dwarf = BuildSpec {
                race: "dwarf".into(),
                subrace: None,
                ..spec()
            };
            assert!(race_prereq_ok(
                &corpus,
                "evocation",
                &elf.race,
                elf.subrace.as_deref()
            ));
            assert!(!race_prereq_ok(
                &corpus,
                "evocation",
                &dwarf.race,
                dwarf.subrace.as_deref()
            ));
        })
        .unwrap();
}

#[gpui::test]
fn a_discarded_branch_and_its_in_flight_build_leave_nothing_behind(cx: &mut TestAppContext) {
    let view = planner(cx);
    let base = execute_build(&test_corpus(), &spec(), Some(7)).unwrap();
    view.update(cx, |p, _w, cx| p.load(&base, None, cx))
        .unwrap();
    press(&view, "f", cx);
    press(&view, "+", cx);
    press(&view, "r", cx); // build in flight
    press(&view, "d", cx); // discard mid-flight
    view.update(cx, |p, _, _| {
        assert!(p.branch.is_none() && p.branch_char.is_none() && p.deltas.is_empty());
        assert!(!p.busy);
    })
    .unwrap();
}
