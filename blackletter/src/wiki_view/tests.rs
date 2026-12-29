//! Wiki view tests.

use super::*;
use blackletter_types::database::reference::Edition;
use gpui::TestAppContext;

fn corpus() -> Arc<Corpus> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
}

#[gpui::test]
fn spell_detail_carries_save_and_conc(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    view.update(cx, |v, _window, cx| {
        let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
        v.sel = v.hits.iter().position(|&i| i == fb).unwrap();
        let d = v.selected_detail(cx).unwrap();
        assert_eq!(d.save.as_deref(), Some("Dex"), "fireball: Dex save");
        assert!(!d.conc, "fireball: no concentration");
        let hp = v.index.find(WikiKind::Spell, "hold-person").unwrap();
        v.sel = v.hits.iter().position(|&i| i == hp).unwrap();
        let d = v.selected_detail(cx).unwrap();
        assert_eq!(d.save.as_deref(), Some("Wis"), "hold person: Wis save");
        assert!(d.conc, "hold person: concentration");
    })
    .ok();
}

#[gpui::test]
fn detail_badges_house_rules_with_citation(cx: &mut TestAppContext) {
    let corpus = {
        let mut c = (*corpus()).clone();
        let ov: blackletter_types::overrides::Overrides = serde_json::from_str(
            r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"Endara GM ruling"}]"#,
        )
        .unwrap();
        ov.apply(&mut c).unwrap();
        Arc::new(c)
    };
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus, library, None, None, None, cx)
    });
    view.update(cx, |v, _window, cx| {
        let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
        v.sel = v.hits.iter().position(|&i| i == fb).unwrap();
        let d = v.selected_detail(cx).unwrap();
        assert_eq!(
            d.house_rules,
            vec![(
                "level".to_string(),
                "4".to_string(),
                "Endara GM ruling".to_string()
            )]
        );
        // Untouched rows carry no badge data.
        let hp = v.index.find(WikiKind::Spell, "hold-person").unwrap();
        v.sel = v.hits.iter().position(|&i| i == hp).unwrap();
        let d = v.selected_detail(cx).unwrap();
        assert!(d.house_rules.is_empty());
    })
    .ok();
}

#[gpui::test]
fn search_ranks_and_links_jump(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        // Default gate: spells only.
        assert!(v.hits.len() > 300);
        assert!(
            v.hits
                .iter()
                .all(|&i| v.index.row(i).id.kind == WikiKind::Spell)
        );
        // Text filter finds fireball and ranks it early.
        v.field.insert("fire ball");
        after_wiki_change(v, cx);
        let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
        let pos = v.hits.iter().position(|&i| i == fb).expect("fireball hits");
        assert!(pos < 5, "fireball ranked {pos}");
        // Detail carries the wizard link; clicking it lands on the class.
        v.sel = pos;
        let d = v.selected_detail(cx).unwrap();
        let wiz = d
            .links
            .iter()
            .find(|(k, _, n)| *k == WikiKind::Class && n == "Wizard")
            .expect("fireball links to wizard");
        v.jump(&(wiz.0, wiz.1.clone()), cx);
        assert_eq!(v.index.row(v.hits[v.sel]).id.kind, WikiKind::Class);
    });
}

#[gpui::test]
fn backspace_and_friends_edit_the_search_field(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(wiki_keys()));
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    view.update(cx, |v, window, cx| {
        v.insert = true;
        window.focus(&v.focus_handle, cx);
    })
    .unwrap();
    let _ = view.update(cx, |v, _window, cx| {
        v.field.insert("fire ball");
        after_wiki_change(v, cx);
        assert!(!v.hits.is_empty());
    });
    cx.simulate_keystrokes(view.into(), "ctrl-backspace");
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, _cx| assert_eq!(v.field.text(), "fire "));
    cx.simulate_keystrokes(view.into(), "backspace");
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, _cx| assert_eq!(v.field.text(), "fire"));
    cx.simulate_keystrokes(view.into(), "escape");
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, _cx| {
        assert_eq!(v.field.text(), "fire", "esc leaves insert, keeps text");
        assert!(!v.insert, "esc drops to normal");
    });
}

#[gpui::test]
fn jump_list_resumes_the_overlay_and_walks_back(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, cx| {
        // Open the paladin class, pick an overlay, then click a
        // ledger feature (jump to the feature row).
        assert!(v.open_by_name(Some(WikiKind::Class), "paladin", cx));
        v.on_overlay_pick(
            &OverlayPick(Some("oath-of-devotion".to_string())),
            _window,
            cx,
        );
        assert!(v.open_by_name(Some(WikiKind::Feature), "lay-on-hands", cx));
        // ctrl-o: back to the paladin WITH the overlay restored —
        // the exact thing the user was looking at.
        v.history_step(-1, _window, cx);
        assert_eq!(
            v.selected_entry(),
            Some((WikiKind::Class, "paladin".to_string()))
        );
        assert_eq!(
            v.overlay.as_deref(),
            Some("oath-of-devotion"),
            "back resumes the subclass preview"
        );
        // ctrl-i: forward to the feature again.
        v.history_step(1, _window, cx);
        assert_eq!(
            v.selected_entry(),
            Some((WikiKind::Feature, "lay-on-hands".to_string()))
        );
        // The list round-trips through the session shape.
        let marks = v.jump_marks_for_session();
        v.load_jumps(&marks);
        assert_eq!(v.history, marks_to_marks(&marks));
    });
}

fn marks_to_marks(marks: &[(String, String)]) -> Vec<JumpMark> {
    marks
        .iter()
        .map(|(k, idx)| {
            if k.is_empty() {
                JumpMark::Sheet
            } else {
                JumpMark::Entry {
                    target: (WikiKind::from_key(k).expect("kind"), idx.clone()),
                    overlay: None,
                }
            }
        })
        .collect()
}

#[gpui::test]
fn row_clicks_push_marks_and_dedup(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    let _ = view.update(cx, |v, window, cx| {
        // The RowSelected handler's logic (the action dispatch
        // itself needs focus plumbing headless tests don't have):
        // select row 1 and push, as the click handler does.
        let first = v.selected_entry();
        // The entry the user was on before clicking (e.g. reached
        // via a link) is already a mark.
        if let Some((k, idx)) = &first {
            v.push_jump_mark(&(*k, idx.clone()));
        }
        v.sel = 1;
        let target = {
            let row = v.index.row(v.hits[1]);
            (row.id.kind, row.id.index.clone())
        };
        v.push_jump_mark(&target);
        let second = v.selected_entry();
        assert_ne!(first, second, "the click moved the selection");
        // Repeat click: dedup collapses it.
        v.push_jump_mark(&target);
        assert_eq!(v.history.len(), 2, "repeat click does not double-record");
        // ctrl-o walks back through the clicked entries.
        v.history_step(-1, window, cx);
        assert_eq!(v.selected_entry(), first, "ctrl-o returns to row 0");
    });
}

#[gpui::test]
fn pin_jump_leaves_the_rail_working(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, cx| {
        // Pin the selected spell, then jump via the pin chip's path.
        let target = {
            let row = v.index.row(v.hits[v.sel]);
            (row.id.kind, row.id.index.clone())
        };
        v.pin_selected(cx);
        v.jump(&target, cx);
        assert!(v.pinned.contains(&target));
        // The rail must still work: gate to Class, then back off.
        v.select_kind(WikiKind::Class, cx);
        assert!(
            v.hits
                .iter()
                .all(|&h| v.index.row(h).id.kind == WikiKind::Class)
        );
        assert!(!v.hits.is_empty());
        // The query strip must re-print too: a jump synced it once,
        // and a stale strip would silently clobber the filter on
        // next edit. (The strip IS the DSL mirror now.)
        let bar = v.field.text().to_string();
        assert!(
            bar.contains("class"),
            "rail click re-prints the strip: {bar}"
        );
        v.select_kind(WikiKind::Class, cx);
        assert!(v.hits.len() > 300, "gate cleared back to all spells");
    });
}

#[gpui::test]
#[ignore]
fn bench_render_frames(cx: &mut TestAppContext) {
    use std::time::Instant;
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    let t = Instant::now();
    for _ in 0..50 {
        view.update(cx, |v, window, cx| {
            let _ = v.render(window, cx);
        })
        .unwrap();
    }
    eprintln!("render x50 (element build only): {:?}", t.elapsed());
    // With a search narrowing + detail pane open.
    let _ = view.update(cx, |v, _w, cx| {
        v.field.insert("fireball");
        after_wiki_change(v, cx);
    });
    cx.run_until_parked();
    let t = Instant::now();
    for _ in 0..50 {
        view.update(cx, |v, window, cx| {
            let _ = v.render(window, cx);
        })
        .unwrap();
    }
    eprintln!("render x50 (detail open): {:?}", t.elapsed());
    // Full frames (layout + paint) via the test compositor.
    view.update(cx, |v, window, cx| {
        v.insert = true;
        window.focus(&v.focus_handle, cx);
    })
    .unwrap();
    cx.run_until_parked();
    for label in ["idle", "keystroke"] {
        let t = Instant::now();
        for _ in 0..10 {
            if label == "keystroke" {
                cx.simulate_keystrokes(view.into(), "backspace");
            } else {
                view.update(cx, |_v, _w, cx| cx.notify()).unwrap();
            }
            cx.run_until_parked();
        }
        eprintln!("full frame {label} x10: {:?}", t.elapsed());
    }
    // The real pain: typing a query one char at a time.
    let _ = view.update(cx, |v, _w, _cx| {
        v.field_mut().select_all();
        v.field_mut().delete_selection();
        after_wiki_change(v, _cx);
    });
    cx.run_until_parked();
    let t = Instant::now();
    for ch in "fireball".chars() {
        cx.simulate_keystrokes(view.into(), ch.to_string().as_str());
        cx.run_until_parked();
    }
    eprintln!("type 'fireball' (8 frames): {:?}", t.elapsed());
    // Bisect the idle frame: bare rail gate, empty list, no detail.
    let _ = view.update(cx, |v, _w, cx| {
        v.filter.kinds = vec![WikiKind::RuleSection];
        v.filter.text = vec!["zzzzz".into()];
        v.refilter(cx);
    });
    cx.run_until_parked();
    let t = Instant::now();
    for _ in 0..10 {
        view.update(cx, |_v, _w, cx| cx.notify()).unwrap();
        cx.run_until_parked();
    }
    eprintln!("idle frame, empty list+no detail x10: {:?}", t.elapsed());
    // Chips-heavy gate: spells (many facet groups) but list emptied.
    let _ = view.update(cx, |v, _w, cx| {
        v.filter.kinds = vec![WikiKind::Spell];
        v.filter.text = vec!["zzzzz".into()];
        v.refilter(cx);
    });
    cx.run_until_parked();
    let t = Instant::now();
    for _ in 0..10 {
        view.update(cx, |_v, _w, cx| cx.notify()).unwrap();
        cx.run_until_parked();
    }
    eprintln!(
        "idle frame, spell chips + empty list x10: {:?}",
        t.elapsed()
    );
    // Headless breakdown of the typing path: filter scan vs detail
    // build (no character here, so no add-preview delta).
    let _ = view.update(cx, |v, _w, cx| {
        let t = Instant::now();
        for _ in 0..200 {
            let hits = apply_owned(&v.index, &v.filter, None);
            std::hint::black_box(hits.len());
        }
        eprintln!("apply_owned x200 (spell gate): {:?}", t.elapsed());
        let t = Instant::now();
        for _ in 0..200 {
            let d = v.selected_detail(cx);
            std::hint::black_box(d.map(|d| d.paragraphs.len()));
        }
        eprintln!("selected_detail x200 (no char): {:?}", t.elapsed());
    });
}

#[gpui::test]
fn vim_mode_j_k_scroll_and_tab_hops_bars(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(wiki_keys()));
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    // Normal mode: j/k scroll the list.
    let _ = view.update(cx, |v, window, cx| window.focus(&v.focus_handle, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "j j");
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, _cx| assert_eq!(v.sel, 2));
    // i: insert mode — j becomes a letter again.
    cx.simulate_keystrokes(view.into(), "i");
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "f i r e");
    cx.run_until_parked();
    let _ = view.update(cx, |v, window, _cx| {
        assert_eq!(v.field.text(), "fire");
        assert!(v.focus_handle.is_focused(window));
        // Typing refilters (sel resets to 0); a typed `i` must not
        // have fired the normal-mode chord.
        assert_eq!(v.sel, 0, "typing refilters, it does not chord");
    });
    // The unified strip: typing goes to the one field; esc leaves
    // insert mode with the text intact, and i returns to the strip.
    cx.simulate_keystrokes(view.into(), "escape i");
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "space b a l l");
    cx.run_until_parked();
    let _ = view.update(cx, |v, window, _cx| {
        assert_eq!(v.field.text(), "fire ball", "the strip keeps its text");
        assert!(v.focus_handle.is_focused(window), "i finds the strip");
    });
    // esc: back to normal — j scrolls again, text survives.
    cx.simulate_keystrokes(view.into(), "escape");
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "j");
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, _cx| {
        assert_eq!(v.field.text(), "fire ball", "esc preserves the text");
        assert!(!v.insert);
        assert!(v.sel >= 1, "j scrolls the fire-ball hits");
    });
    // esc out, p pins the selected entry.
    cx.simulate_keystrokes(view.into(), "escape p");
    cx.run_until_parked();
    let _ = view.update(cx, |v, _window, _cx| {
        assert!(!v.pinned.is_empty(), "p pins the selection");
    });
}

#[gpui::test]
fn sheet_lens_chip_toggles_the_lens_and_the_mirror(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    view.update(cx, |v, window, cx| {
        let _ = v.render(window, cx); // builds the DSL bar
        // The lens chips only exist with a sheet in hand.
        assert!(!v.visible_groups(false).contains(&Group::Sheet));
        assert!(v.visible_groups(true).contains(&Group::Sheet));
        v.toggle(Group::Sheet, "owned", cx);
        assert_eq!(v.filter.lens, Some(Lens::Owned));
        assert!(v.hits.is_empty(), "lens with no sheet matches nothing");
        assert!(
            v.field.text().contains("owned:yes"),
            "the strip mirrors the lens"
        );
        v.toggle(Group::Sheet, "owned", cx);
        assert_eq!(v.filter.lens, None);
        v.toggle(Group::Sheet, "eligible", cx);
        assert_eq!(v.filter.lens, Some(Lens::Eligible));
        v.toggle(Group::Sheet, "owned", cx);
        assert_eq!(v.filter.lens, Some(Lens::Owned), "one lens at a time");
    })
    .unwrap();
}

#[gpui::test]
fn note_sheet_lights_the_lens_row_and_owned_hits(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    view.update(cx, |v, window, cx| {
        let _ = v.render(window, cx); // builds the chip panel, as live
        // The root pushes the open sheet's character; that alone
        // must light the sheet chip row and feed the lens hits.
        let mut c = blackletter_types::sheet::Character::default();
        c.inventory
            .0
            .insert("Bag of Holding".into(), Default::default());
        v.note_sheet(Some(c), cx);
        assert!(v.has_sheet, "the push records the sheet");
        // The lens lives in the query strip's pills only: the
        // drawer never repeats the sheet row (one control per
        // filter), but the lens state must still be settable.
        let panel = v.chips.clone().expect("chips built by first render");
        let has_row = panel.read(cx).rows.iter().any(|(g, _)| *g == Group::Sheet);
        assert!(!has_row, "the drawer never carries the sheet row");
        // The DSL path leaves kinds empty (no kind: token); the
        // lens must survive that gate too.
        v.filter.kinds = Vec::new();
        v.refilter(cx);
        v.filter.kinds = vec![WikiKind::MagicItem];
        v.toggle(Group::Sheet, "owned", cx);
        let names: Vec<String> = v
            .hits
            .iter()
            .map(|h| v.index.row(*h).name.clone())
            .collect();
        assert!(
            names.iter().any(|n| n == "Bag of Holding"),
            "owned sees the inventory: {names:?}"
        );
        v.note_sheet(None, cx);
        assert!(v.hits.is_empty(), "closing the sheet empties the lens list");
    })
    .unwrap();
}

#[gpui::test]
fn rail_pick_from_the_cached_panel_gates_the_kind(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    view.update(cx, |v, window, cx| {
        let _ = v.render(window, cx); // builds the rail panel
        window.focus(&v.focus_handle, cx);
    })
    .unwrap();
    // The rail's buttons dispatch RailPick; the wiki's handler must
    // gate the list exactly like a direct select_kind would.
    view.update(cx, |_v, window, cx| {
        window.dispatch_action(
            Box::new(RailPick {
                kind: WikiKind::Class,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |v, _w, _cx| {
        assert_eq!(v.filter.kinds, vec![WikiKind::Class]);
        assert!(
            v.hits
                .iter()
                .all(|&h| v.index.row(h).id.kind == WikiKind::Class)
        );
        let panel = v.rail_panel.clone().expect("rail built");
        assert_eq!(panel.read(_cx).selected, vec![WikiKind::Class]);
    })
    .unwrap();
}

#[gpui::test]
fn library_changes_rebuild_the_wiki_index(cx: &mut TestAppContext) {
    // The agent-scrape path: an MCP write lands a custom spell in
    // the shared library entity; the wiki must show the row without
    // any manual refresh.
    let lib = cx.update(|cx| cx.new(|_| Library::default()));
    let view = cx.update(|cx| {
        cx.new(|cx| {
            let mut v = WikiView::new(corpus(), lib.clone(), None, None, None, cx);
            v.follow_library(cx);
            v
        })
    });
    cx.run_until_parked();
    lib.update(cx, |l, cx| {
        l.spells.insert(
            "Scraped Spark".into(),
            blackletter_types::sheet::spells::Spell {
                name: "Scraped Spark".into(),
                level: 1,
                ..Default::default()
            },
        );
        cx.notify();
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _cx| {
        assert!(
            v.index.rows().iter().any(|r| r.name == "Scraped Spark"),
            "the custom row entered the index"
        );
        assert!(
            v.counts
                .iter()
                .any(|(k, n)| *k == WikiKind::Spell && *n > 0),
            "rail counts followed"
        );
    });
}

#[gpui::test]
fn the_rail_scrolls_to_keep_the_active_kind_visible(cx: &mut TestAppContext) {
    // A window too short for all 22 rail kinds: gating a late kind
    // must scroll the rail, and the rail must be a scroll viewport
    // at all (mouse wheel lands on `wiki-rail`).
    let view = cx.open_window(gpui::size(gpui::px(900.), gpui::px(300.)), |_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    view.update(cx, |v, window, cx| window.focus(&v.focus_handle, cx))
        .unwrap();
    // WikiView::new gates on Spell; the first RailPick clears the
    // gate, the second sets Monster (deep in the CORPUS section).
    for _ in 0..2 {
        view.update(cx, |_v, window, cx| {
            window.dispatch_action(
                Box::new(RailPick {
                    kind: WikiKind::Monster,
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    }
    let panel = view
        .update(cx, |v, _w, _cx| v.rail_panel.clone())
        .unwrap()
        .expect("rail built");
    // Two parked frames: the gate change re-renders the rail (which
    // arms scroll-to-active), and the following frame's layout
    // consumes it against the child bounds.
    cx.run_until_parked();
    assert!(
        panel.read_with(cx, |p, _| p.scroll_offset_y()) < 0.,
        "the rail scrolled to bring the gated kind into view"
    );
}

#[gpui::test]
fn detail_panel_tracks_selection_and_filter(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    cx.run_until_parked();
    view.update(cx, |v, window, cx| {
        let _ = v.render(window, cx); // builds the panel + first push
    })
    .unwrap();
    let panel = view
        .update(cx, |v, _w, _cx| v.detail_panel.clone())
        .unwrap()
        .expect("panel built by render");
    let shown = |cx: &mut TestAppContext| {
        panel.update(cx, |p, _cx| p.detail.as_ref().map(|d| d.name.clone()))
    };
    let selected = |v: &mut WikiView| v.index.row(v.hits[v.sel]).name.clone();

    let want = view.update(cx, |v, _w, _cx| selected(v)).unwrap();
    assert_eq!(shown(cx).as_deref(), Some(want.as_str()), "initial push");

    view.update(cx, |v, _w, cx| v.move_sel(1, cx)).unwrap();
    let want = view.update(cx, |v, _w, _cx| selected(v)).unwrap();
    assert_eq!(shown(cx).as_deref(), Some(want.as_str()), "j follows");

    view.update(cx, |v, _w, cx| v.select_kind(WikiKind::Class, cx))
        .unwrap();
    let want = view.update(cx, |v, _w, _cx| selected(v)).unwrap();
    assert_eq!(shown(cx).as_deref(), Some(want.as_str()), "rail follows");
}

#[gpui::test]
fn open_by_name_selects_the_entry(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        // Kind-gated: a spell name finds the spell row.
        assert!(v.open_by_name(Some(WikiKind::Spell), "Acid Arrow", cx));
        let row = v.index.row(v.hits[v.sel]);
        assert_eq!(
            (row.id.kind, row.id.index.as_str()),
            (WikiKind::Spell, "acid-arrow")
        );
        // No kind: feature names resolve across kinds (hyphens fold).
        assert!(v.open_by_name(None, "action surge", cx));
        assert_eq!(v.index.row(v.hits[v.sel]).id.kind, WikiKind::Feature);
        // Unknown names report failure and leave the view alone.
        assert!(!v.open_by_name(None, "xyzzy", cx));
        // `[`/`]` walk the kind gate along the rail, wrapping.
        // (Gate is [Feature] after the action-surge lookup above.)
        v.cycle_kind(1, cx);
        assert_eq!(v.filter.kinds.as_slice(), [WikiKind::Item]);
        v.cycle_kind(-1, cx);
        v.cycle_kind(-1, cx);
        v.cycle_kind(-1, cx);
        assert_eq!(v.filter.kinds.as_slice(), [WikiKind::Spell]);
        // Class detail carries the 1-20 progression matrix.
        assert!(v.open_by_name(Some(WikiKind::Class), "wizard", cx));
        let d = v.selected_detail(cx).unwrap();
        assert_eq!(d.progression.len(), 20);
        assert_eq!(d.progression[0].level, 1);
        assert_eq!(
            d.progression[2].slots[0], 4,
            "wizard L3: four 1st-level slots"
        );
        // Fighters don't cast; their ledger names Action Surge at 2.
        assert!(v.open_by_name(Some(WikiKind::Class), "fighter", cx));
        let d = v.selected_detail(cx).unwrap();
        assert!(d.progression[1].slots.iter().all(|&n| n == 0));
        assert!(
            d.progression[1]
                .features
                .iter()
                .any(|(n, _, _)| n.contains("Action Surge")),
            "fighter L2 names Action Surge"
        );
        // Pinning: the button toggles; order and unpin hold.
        v.pin_selected(cx);
        v.open_by_name(Some(WikiKind::Spell), "fireball", cx);
        v.pin_selected(cx);
        assert_eq!(v.pinned.len(), 2);
        assert_eq!(v.pinned[0].0, WikiKind::Class);
        assert_eq!(v.pinned[1].1, "fireball");
        v.pin_selected(cx); // already pinned -> unpin
        assert_eq!(v.pinned.len(), 1);
        assert_eq!(v.pinned[0].1, "fighter");
        v.unpin(0, cx);
        assert!(v.pinned.is_empty());
    });
}

#[gpui::test]
fn chips_mutate_the_same_ast_the_dsl_mirrors(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        // Level 3 + evocation chips narrow the spell list exactly.
        v.toggle(Group::Levels, "3", cx);
        v.toggle(Group::Schools, "evocation", cx);
        assert!(v.hits.iter().all(|&i| {
            let r = v.index.row(i);
            r.id.kind == WikiKind::Spell
                && r.facets.spell.as_ref().unwrap().level == 3
                && r.facets.spell.as_ref().unwrap().school == "evocation"
        }));
        assert!(v.hits.iter().any(|&i| v.index.row(i).name == "Fireball"));
        // Tri-state cycle: yes -> no -> any.
        v.toggle(Group::Concentration, "yes", cx);
        assert_eq!(v.filter.facets.concentration, Tri::Yes);
        v.toggle(Group::Concentration, "yes", cx);
        assert_eq!(v.filter.facets.concentration, Tri::Any);
        // Re-clicking a multi-select chip clears it.
        v.toggle(Group::Levels, "3", cx);
        assert!(v.filter.facets.levels.is_empty());
    });
}

#[gpui::test]
fn monster_cr_and_type_chips_gate_the_monster_list(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        v.select_kind(WikiKind::Monster, cx);
        // The CR vocabulary is dynamic and numeric-sorted: fractions
        // first, integers ascending (lexicographic would sort 10 < 2).
        let crs = v.values_for(Group::ChallengeRating);
        assert!(crs.contains(&"1/4".to_string()));
        assert!(crs.contains(&"3".to_string()));
        assert!(crs.iter().position(|c| c == "2") < crs.iter().position(|c| c == "10"));
        // type:undead chip.
        v.toggle(Group::CreatureTypes, "undead", cx);
        assert!(
            v.hits
                .iter()
                .all(|&i| { v.index.row(i).facets.monster.as_ref().unwrap().r#type == "undead" })
        );
        // cr:3 chip narrows to CR-3 undead (SRD: Mummy, Wight).
        v.toggle(Group::ChallengeRating, "3", cx);
        let mut names: Vec<String> = v
            .hits
            .iter()
            .map(|&i| v.index.row(i).name.clone())
            .collect();
        names.sort();
        assert_eq!(names, vec!["Mummy".to_string(), "Wight".to_string()]);
        // The DSL mirror prints what the chips produced, and a
        // re-click clears the CR pin.
        assert_eq!(
            print_filter(&v.filter),
            "kind:monster cr:3 type:undead".to_string()
        );
        v.toggle(Group::ChallengeRating, "3", cx);
        assert!(v.filter.facets.cr.is_none());
    });
}

#[gpui::test]
fn the_strip_parses_dsl_into_the_same_ast(cx: &mut TestAppContext) {
    let library = cx.new(|_| Library::default());
    let wiki = cx.add_window(|_window, cx| WikiView::new(corpus(), library, None, None, None, cx));
    let _ = wiki.update(cx, |v, _window, cx| {
        v.field.insert("kind:spell level:3 school:evocation");
        after_wiki_change(v, cx);
        assert!(v.dsl_error.is_none());
        assert_eq!(v.filter.kinds, vec![WikiKind::Spell]);
        assert!(v.hits.iter().all(|&i| {
            let s = v.index.row(i).facets.spell.as_ref().unwrap();
            s.level == 3 && s.school == "evocation"
        }));
        assert!(v.hits.iter().any(|&i| v.index.row(i).name == "Fireball"));
    });
    // Bad syntax: inline error, last good filter untouched.
    let _ = wiki.update(cx, |v, _window, cx| {
        v.field = Field::new("colour:red");
        after_wiki_change(v, cx);
        assert!(v.dsl_error.is_some());
        assert_eq!(v.filter.kinds, vec![WikiKind::Spell]);
    });
}

#[gpui::test]
fn kind_rail_gates_the_list(cx: &mut TestAppContext) {
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, None, None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        v.select_kind(WikiKind::Condition, cx);
        assert_eq!(v.hits.len(), 15);
        // Clicking the active kind opens the gate back to all kinds.
        v.select_kind(WikiKind::Condition, cx);
        assert!(v.hits.len() > 1_000);
    });
}

/// A fixture vault (Shale v7 index + note bodies) as the campaign
/// layer — temp-dir only, never external paths.
fn campaign_layer(tag: &str) -> (Arc<CampaignIndex>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "bl_wiki_view_campaign_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    blackletter_types::campaign::fixture::create_fixture_vault(&dir).expect("fixture vault");
    (Arc::new(CampaignIndex::load(&dir)), dir)
}

#[gpui::test]
fn campaign_detail_renders_body_with_clickable_wikilinks(cx: &mut TestAppContext) {
    let (ci, dir) = campaign_layer("body");
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, Some(ci), None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        v.select_kind(WikiKind::Character, cx);
        let wash = v
            .hits
            .iter()
            .position(|&i| v.index.row(i).id.index == "Endara/Wash.md")
            .expect("Wash character row");
        v.sel = wash;
        let d = v.selected_detail(cx).unwrap();
        let text: String = d
            .campaign_body
            .iter()
            .flatten()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Wash Ranger"), "body text renders: {text}");
        assert!(
            !d.campaign_body
                .iter()
                .flatten()
                .any(|s| s.text.contains("---")),
            "frontmatter stripped"
        );
        assert!(
            d.campaign_body
                .iter()
                .flatten()
                .any(|s| s.link.as_deref() == Some("Fire Bolt")),
            "[[Fire Bolt]] is a clickable span: {text}"
        );
        // Clicking the body wikilink moves the cursor: the SRD spell
        // row takes the selection (open_by_name path).
        v.open_campaign_link("Fire Bolt", cx);
        assert_eq!(
            v.selected_entry(),
            Some((WikiKind::Spell, "fire-bolt".to_string()))
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn srd_detail_lists_campaign_citations_and_jumps(cx: &mut TestAppContext) {
    let (ci, dir) = campaign_layer("cites");
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, Some(ci), None, cx)
    });
    let _ = view.update(cx, |v, _window, cx| {
        assert!(v.open_by_name(Some(WikiKind::Spell), "Fire Bolt", cx));
        let d = v.selected_detail(cx).unwrap();
        assert!(
            d.citations
                .iter()
                .any(|(k, path)| *k == WikiKind::Character && path == "Endara/Wash.md"),
            "the campaign mention shows as a citation: {:?}",
            d.citations
        );
        // Campaign backlines ride the citations block, not the
        // 'linked from' chips (no duplicate surface).
        assert!(
            !d.back.iter().any(|(_, index, _)| index == "Endara/Wash.md"),
            "campaign backlinks moved to citations"
        );
        // The citation click jumps to the campaign row.
        v.jump(&(WikiKind::Character, "Endara/Wash.md".to_string()), cx);
        assert_eq!(
            v.selected_entry(),
            Some((WikiKind::Character, "Endara/Wash.md".to_string()))
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Campaign layer + an open campaign folder (both tempdir, never
/// external paths) for the `r` rulings feeder (plan D1).
fn campaign_pair(tag: &str) -> (Arc<CampaignIndex>, std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("bl_wiki_rule_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let vault = dir.join("vault");
    let campaign = dir.join("campaign");
    std::fs::create_dir_all(&campaign).unwrap();
    blackletter_types::campaign::fixture::create_fixture_vault(&vault).expect("fixture vault");
    (Arc::new(CampaignIndex::load(&vault)), vault, campaign)
}

fn select_wash(v: &mut WikiView, cx: &mut Context<WikiView>) {
    v.select_kind(WikiKind::Character, cx);
    v.sel = v
        .hits
        .iter()
        .position(|&i| v.index.row(i).id.index == "Endara/Wash.md")
        .expect("Wash character row");
}

fn rule_pairs(field: &str, value: &str, anchor: &str) -> Vec<(String, String)> {
    vec![
        ("kind".to_string(), "spell".to_string()),
        ("index".to_string(), "fire-bolt".to_string()),
        ("field".to_string(), field.to_string()),
        ("value".to_string(), value.to_string()),
        ("anchor".to_string(), anchor.to_string()),
    ]
}

#[gpui::test]
fn r_on_a_campaign_row_opens_a_prefilled_ruling_form(cx: &mut TestAppContext) {
    let (ci, _vault, campaign) = campaign_pair("form");
    cx.update(|cx| {
        cx.bind_keys(wiki_keys());
        cx.bind_keys(crate::form::form_keys());
    });
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, Some(ci), Some(campaign), cx)
    });
    view.update(cx, |v, window, cx| {
        window.focus(&v.focus_handle, cx);
        select_wash(v, cx);
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "r");
    cx.run_until_parked();
    // Wash links exactly one SRD entry ([[Fire Bolt]]) — the target
    // prefills; field/value/anchor start empty.
    let rows = view
        .update(cx, |v, _window, cx| {
            let form = v.ruling.clone().expect("r opens the ruling form");
            form.read(cx).row_values()
        })
        .unwrap();
    assert_eq!(
        rows[0],
        ("kind", "spell".to_string()),
        "kind prefilled: {rows:?}"
    );
    assert_eq!(rows[1], ("index", "fire-bolt".to_string()));
    assert_eq!(rows[2], ("field", String::new()));
    // escape closes the form without saving anything.
    cx.simulate_keystrokes(view.into(), "escape");
    cx.run_until_parked();
    assert!(
        view.update(cx, |v, _window, _cx| v.ruling.is_none())
            .unwrap(),
        "escape dismisses the ruling form"
    );
    let status = view
        .update(cx, |v, _, _| v.status.clone().unwrap().to_string())
        .unwrap();
    assert!(status.contains("nothing saved"), "{status}");
}

#[gpui::test]
fn r_on_a_non_campaign_row_refuses(cx: &mut TestAppContext) {
    let (ci, _vault, campaign) = campaign_pair("refuse-row");
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(corpus(), library, None, Some(ci), Some(campaign), cx)
    });
    view.update(cx, |v, _window, cx| {
        // Default gate is spells: the selection is an SRD row.
        assert_ne!(v.index.row(v.hits[v.sel]).id.layer, SourceLayer::Campaign);
        v.on_wiki_rule(&WikiRule, _window, cx);
        assert!(v.ruling.is_none(), "no form for an SRD row");
        let status = v.status.clone().unwrap().to_string();
        assert!(status.contains("campaign row"), "{status}");
    })
    .ok();
}

#[gpui::test]
fn rulings_append_merge_and_cite_the_note(cx: &mut TestAppContext) {
    let (ci, _vault, campaign) = campaign_pair("merge");
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(
            corpus(),
            library,
            None,
            Some(ci),
            Some(campaign.clone()),
            cx,
        )
    });
    view.update(cx, |v, _window, cx| {
        select_wash(v, cx);
        // Empty file: the first ruling lands as one entry, cited to
        // the note path (no anchor -> no '#').
        v.save_ruling(&rule_pairs("level", "4", ""), "Endara/Wash.md", cx);
    })
    .ok();
    let path = crate::session::campaign_overrides_path(&campaign);
    let ov = blackletter_types::overrides::Overrides::load(&path).expect("file written");
    assert_eq!(ov.entries.len(), 1);
    assert_eq!(ov.entries[0].kind, WikiKind::Spell);
    assert_eq!(ov.entries[0].index, "fire-bolt");
    assert_eq!(
        ov.entries[0].field,
        blackletter_types::overrides::RuleField::Level(4)
    );
    assert_eq!(ov.entries[0].source, "Endara/Wash.md");
    view.update(cx, |v, _window, cx| {
        // A second field appends; the anchor rides the citation.
        v.save_ruling(
            &rule_pairs("range", "150 feet", "fireball"),
            "Endara/Wash.md",
            cx,
        );
    })
    .ok();
    let ov = blackletter_types::overrides::Overrides::load(&path).expect("still parses");
    assert_eq!(ov.entries.len(), 2, "a new field appends");
    assert_eq!(ov.entries[1].source, "Endara/Wash.md#fireball");
    view.update(cx, |v, _window, cx| {
        // Re-ruling the SAME (kind, index, field) replaces in place.
        v.save_ruling(&rule_pairs("level", "3", ""), "Endara/Wash.md", cx);
        // A bad field value is refused, file untouched.
        v.save_ruling(&rule_pairs("level", "huge", ""), "Endara/Wash.md", cx);
        let status = v.status.clone().unwrap().to_string();
        assert!(status.contains("not saved"), "{status}");
    })
    .ok();
    let ov = blackletter_types::overrides::Overrides::load(&path).expect("still parses");
    assert_eq!(ov.entries.len(), 2, "same-key ruling replaces, not appends");
    assert_eq!(
        ov.entries[0].field,
        blackletter_types::overrides::RuleField::Level(3)
    );
    assert_eq!(ov.entries[0].source, "Endara/Wash.md");
    let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
}

#[gpui::test]
fn ruling_feeder_refuses_without_an_open_campaign(cx: &mut TestAppContext) {
    let (ci, _vault, campaign) = campaign_pair("nocampaign");
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        // campaign_root None: the layer is browsable, but rulings
        // have nowhere to go — refuse, never write.
        WikiView::new(corpus(), library, None, Some(ci), None, cx)
    });
    view.update(cx, |v, _window, cx| {
        select_wash(v, cx);
        v.save_ruling(&rule_pairs("level", "4", ""), "Endara/Wash.md", cx);
        let status = v.status.clone().unwrap().to_string();
        assert!(status.contains("no campaign open"), "{status}");
    })
    .ok();
    assert!(
        !crate::session::campaign_overrides_path(&campaign).exists(),
        "refusal writes nothing"
    );
    let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
}

#[gpui::test]
fn ruling_form_keystrokes_fill_and_save_a_ruling(cx: &mut TestAppContext) {
    // End-to-end: r opens the form, FORM_CTX owns the keyboard (the
    // wiki's search field stays untouched), ctrl-s writes the file.
    let (ci, _vault, campaign) = campaign_pair("keys");
    cx.update(|cx| {
        cx.bind_keys(wiki_keys());
        cx.bind_keys(crate::form::form_keys());
    });
    let view = cx.add_window(|_window, cx| {
        let library = cx.new(|_| Library::default());
        WikiView::new(
            corpus(),
            library,
            None,
            Some(ci),
            Some(campaign.clone()),
            cx,
        )
    });
    view.update(cx, |v, window, cx| {
        window.focus(&v.focus_handle, cx);
        select_wash(v, cx);
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "r");
    cx.run_until_parked();
    // Rows: kind(0) index(1) field(2) value(3) anchor(4). Walk to
    // the field row, type it, commit, then the value row.
    cx.simulate_keystrokes(view.into(), "down down enter");
    cx.run_until_parked();
    cx.simulate_input(view.into(), "level");
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "enter down enter");
    cx.run_until_parked();
    cx.simulate_input(view.into(), "4");
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "enter ctrl-s");
    cx.run_until_parked();
    let path = crate::session::campaign_overrides_path(&campaign);
    let ov = blackletter_types::overrides::Overrides::load(&path).expect("ctrl-s saved the ruling");
    assert_eq!(ov.entries.len(), 1, "{ov:?}");
    assert_eq!(ov.entries[0].index, "fire-bolt", "prefill rode through");
    assert_eq!(
        ov.entries[0].field,
        blackletter_types::overrides::RuleField::Level(4)
    );
    assert_eq!(ov.entries[0].source, "Endara/Wash.md");
    view.update(cx, |v, _window, _cx| {
        assert!(v.ruling.is_none(), "form dismisses after saving");
        // The strip mirrors the kind gate the test set; what must
        // stay out of it is the form's own keystrokes.
        let text = v.field.text();
        assert!(
            !text.contains("level") && !text.contains('4'),
            "form keystrokes never reached the strip: {text:?}"
        );
    })
    .ok();
    let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
}
