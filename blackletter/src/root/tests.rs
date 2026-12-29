//! Root view tests.

use super::*;
use gpui::TestAppContext;

fn open(cx: &mut TestAppContext) -> (gpui::WindowHandle<RootView>, gpui::Entity<RootView>) {
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        crate::autosave::Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session::default(),
            None,
            None,
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
        .unwrap();
    let root = window.root(cx).unwrap();
    (window, root)
}

fn mode(cx: &TestAppContext, root: &gpui::Entity<RootView>) -> Mode {
    cx.read(|cx| root.read(cx).mode())
}

#[gpui::test]
fn library_watch_picks_up_external_writes(cx: &mut TestAppContext) {
    // The MCP server (agent scrape) writes library.json behind the
    // app's back; the watcher reloads the shared entity. Temp dir
    // only — never real config paths.
    let dir = std::env::temp_dir().join(format!("bl_libwatch_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.json");
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        crate::autosave::Autosave::init(cx);
    });
    let root = cx.update(|cx| {
        cx.new(|cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                None,
                Library::default(),
                Some(path.clone()),
                None,
            )
        })
    });
    root.update(cx, |r, cx| r.start_library_watch(cx));
    let mut lib = Library::default();
    lib.spells.insert(
        "Scraped Spark".into(),
        blackletter_types::sheet::spells::Spell {
            name: "Scraped Spark".into(),
            level: 1,
            ..Default::default()
        },
    );
    lib.save(&path).unwrap();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    let has = root.read_with(cx, |r, cx| {
        r.library().read(cx).spells.contains_key("Scraped Spark")
    });
    assert!(has, "the external library.json write was picked up");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn question_mark_toggles_help_and_esc_closes_it(cx: &mut TestAppContext) {
    let (window, root) = open(cx);
    assert!(!cx.read(|cx| root.read(cx).help));
    cx.simulate_keystrokes(window.into(), "?");
    cx.run_until_parked();
    assert!(cx.read(|cx| root.read(cx).help));
    cx.simulate_keystrokes(window.into(), "esc");
    cx.run_until_parked();
    assert!(!cx.read(|cx| root.read(cx).help));
}

#[gpui::test]
fn startup_folds_house_rules_into_the_corpus(cx: &mut TestAppContext) {
    let dir =
        std::env::temp_dir().join(format!("blackletter_root_overrides_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rules = dir.join("house-rules.json");
    std::fs::write(
        &rules,
        r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"GM ruling"}]"#,
    )
    .unwrap();
    let srd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let corpus = Arc::new(
        Corpus::load(&srd, blackletter_types::database::reference::Edition::Y2014).unwrap(),
    );
    let root = cx.add_window(|_window, cx| {
        RootView::new(
            cx,
            Session::default(),
            None,
            Some(corpus),
            Library::default(),
            None,
            Some(rules.clone()),
        )
    });
    // The effective corpus carries the ruled value AND the citation;
    // the wiki index stamps the row for the detail badge.
    let root = root.root(cx).unwrap();
    cx.read(|cx| {
        let root = root.read(cx);
        let c = root.corpus().expect("corpus");
        assert_eq!(c.spell("fireball").unwrap().level, 4);
        assert!(c.is_house_ruled("fireball"));
        assert_eq!(c.house_rules["fireball"][0].source, "GM ruling");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn ctrl_t_cycles_theme_and_reports_it(cx: &mut TestAppContext) {
    let (window, root) = open(cx);
    // Theme state is a thread-local; don't assume the fresh default,
    // just that one chord advances the cycle exactly one step.
    let want = crate::theme::setting().next();
    cx.simulate_keystrokes(window.into(), "ctrl-t");
    cx.run_until_parked();
    assert_eq!(crate::theme::setting(), want);
    cx.read(|cx| {
        let line = root.read(cx).status.clone().unwrap_or_default();
        assert!(line.contains(want.label()), "status bar was: {line}");
    });
    let want2 = want.next();
    cx.simulate_keystrokes(window.into(), "ctrl-t");
    cx.run_until_parked();
    assert_eq!(crate::theme::setting(), want2);
}

#[gpui::test]
fn ctrl_chords_switch_modes(cx: &mut TestAppContext) {
    let (window, root) = open(cx);
    assert_eq!(mode(cx, &root), Mode::Sheet);
    cx.simulate_keystrokes(window.into(), "ctrl-2");
    cx.run_until_parked();
    assert_eq!(mode(cx, &root), Mode::Dungeon);
    cx.simulate_keystrokes(window.into(), "ctrl-1");
    cx.run_until_parked();
    assert_eq!(mode(cx, &root), Mode::Sheet);
}

#[gpui::test]
fn mode_change_persists_to_the_session_file(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("bl_session_persist_{}", std::process::id()));
    let path = dir.join("session.json");
    let _ = std::fs::remove_file(&path);
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        crate::autosave::Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session::default(),
            Some(path.clone()),
            None,
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-2");
    cx.run_until_parked();
    let saved = crate::session::load(&path);
    assert_eq!(saved.mode, crate::session::StoredMode::Dungeon);
    assert!(saved.window_size.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Write a minimal sheet JSON into `path`; the name is the marker
/// the assertions read back.
fn write_sheet(path: &std::path::Path, name: &str) {
    let character = blackletter_types::Character::new(
        name.to_string(),
        1,
        blackletter_types::HitPoints {
            current: 8,
            max: 8,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        blackletter_types::class::ClassType::Fighter,
        blackletter_types::AbilityScores::default(),
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&character).unwrap()).unwrap();
}

#[gpui::test]
fn startup_reopens_the_session_sheet_not_the_alphabetical_first(cx: &mut TestAppContext) {
    // Live-check hole: `session.sheets` was written but never read,
    // so every launch opened the campaign's first character.
    let dir = std::env::temp_dir().join(format!("bl_session_sheet_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    crate::campaign::Campaign::create(dir.clone()).unwrap();
    let chars = crate::campaign::Campaign { root: dir.clone() }.characters_dir();
    write_sheet(&chars.join("Aldric.json"), "Aldric");
    write_sheet(&chars.join("Zeda.json"), "Zeda");

    let mut session = Session::default();
    session.campaign = Some(dir.clone());
    session.sheets = vec![chars.join("Zeda.json")];
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        crate::autosave::Autosave::init(cx);
    });
    let window = cx
        .add_window(|_, cx| RootView::new(cx, session, None, None, Library::default(), None, None));
    let root = window.root(cx).unwrap();
    window
        .update(cx, |view, window, cx| {
            view.ensure_sheet(window, cx);
        })
        .unwrap();
    let opened = cx.read(|cx| {
        root.read(cx)
            .sheet
            .as_ref()
            .map(|v| v.read(cx).doc().file.clone())
    });
    assert_eq!(
        opened.flatten().as_deref(),
        Some(chars.join("Zeda.json").as_path())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_sheet_outside_the_campaign_folder_can_be_opened(cx: &mut TestAppContext) {
    // Live-check hole: ctrl-p and the cycle keys only reach the
    // campaign's characters/ dir; a stray sheet was unreachable.
    let dir = std::env::temp_dir().join(format!("bl_loose_sheet_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let loose = dir.join("elsewhere").join("Loose.json");
    write_sheet(&loose, "Loose");
    let (window, root) = open(cx);
    window
        .update(cx, |view, window, cx| {
            view.open_sheet_path(&loose, window, cx);
        })
        .unwrap();
    let opened = cx.read(|cx| {
        root.read(cx).sheet.as_ref().map(|v| {
            (
                v.read(cx).doc().file.clone(),
                v.read(cx).doc().character.name.clone(),
            )
        })
    });
    let (file, name) = opened.expect("sheet view built");
    assert_eq!(file.as_deref(), Some(loose.as_path()));
    assert_eq!(name, "Loose");
    // And it lands in the session stack for the next launch.
    assert_eq!(
        cx.read(|cx| root.read(cx).session.sheets.clone()),
        vec![loose.clone()]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn open_campaign_reports_happy_and_error_paths(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("bl_open_campaign_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_window, root) = open(cx);

    // A plain folder is refused; the session keeps no campaign.
    std::fs::create_dir_all(&dir).unwrap();
    root.update(cx, |view, cx| view.open_campaign(dir.clone(), cx));
    assert!(cx.read(|cx| root.read(cx).session.campaign.is_none()));

    // A real campaign folder opens and is remembered in the session.
    // Its `corpus/` pack layers onto the corpus (campaign wins).
    crate::campaign::Campaign::create(dir.clone()).unwrap();
    std::fs::create_dir_all(dir.join("corpus")).unwrap();
    std::fs::write(
        dir.join("corpus").join("5e-SRD-Feats.json"),
        r#"[{"index":"probe-feat","name":"Probe Feat","prerequisites":[],"desc":["probe"],"url":""}]"#,
    )
    .unwrap();
    root.update(cx, |view, cx| view.open_campaign(dir.clone(), cx));
    assert_eq!(
        cx.read(|cx| root.read(cx).session.campaign.clone()),
        Some(dir.clone())
    );
    assert!(
        cx.read(|cx| root
            .read(cx)
            .corpus()
            .is_some_and(|c| c.feats.iter().any(|f| f.index == "probe-feat"))),
        "campaign corpus pack must merge on open"
    );

    // Switching to a campaign without a pack drops the layer — the
    // effective corpus is rebuilt from the base, never stacked.
    let dir2 = std::env::temp_dir().join(format!("bl_open_campaign_{}_two", std::process::id()));
    crate::campaign::Campaign::create(dir2.clone()).unwrap();
    root.update(cx, |view, cx| view.open_campaign(dir2.clone(), cx));
    assert!(
        cx.read(|cx| root
            .read(cx)
            .corpus()
            .is_none_or(|c| c.feats.iter().all(|f| f.index != "probe-feat"))),
        "campaign corpus layer must not leak into other campaigns"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// A root with the fixture vault configured, a campaign folder of
/// `campaign_name` open, and the SRD corpus loaded (the wiki needs
/// it). Everything lives under one temp dir — never external paths.
fn wiki_layer_env(
    cx: &mut TestAppContext,
    campaign_name: &str,
) -> (
    gpui::WindowHandle<RootView>,
    gpui::Entity<RootView>,
    PathBuf,
) {
    let dir = std::env::temp_dir().join(format!(
        "bl_wiki_layer_{}_{}",
        std::process::id(),
        campaign_name
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let vault = dir.join("Dnd");
    blackletter_types::campaign::fixture::create_fixture_vault(&vault).expect("fixture vault");
    let campaign = dir.join(campaign_name);
    crate::campaign::Campaign::create(campaign.clone()).expect("campaign folder");
    let srd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let corpus = Arc::new(
        Corpus::load(&srd, blackletter_types::database::reference::Edition::Y2014)
            .expect("vendored corpus loads"),
    );
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        crate::autosave::Autosave::init(cx);
    });
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session {
                vault: Some(vault.clone()),
                ..Session::default()
            },
            None,
            Some(corpus),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
        .unwrap();
    let root = window.root(cx).unwrap();
    root.update(cx, |view, cx| view.open_campaign(campaign.clone(), cx));
    (window, root, dir)
}

#[gpui::test]
fn wiki_tab_loads_the_campaign_layer_scoped_to_the_campaign(cx: &mut TestAppContext) {
    let (window, root, dir) = wiki_layer_env(cx, "Endara");
    // Enter the Wiki tab: the wiki builds with the campaign layer,
    // scoped by the campaign folder's name ("Endara/").
    cx.simulate_keystrokes(window.into(), "ctrl-3");
    cx.run_until_parked();
    cx.read(|cx| {
        let root = root.read(cx);
        assert_eq!(root.vault_status().as_deref(), Some("vault: Dnd"));
        let wiki = root.wiki().expect("wiki built on tab entry");
        let counts = wiki.read(cx).rail_counts();
        assert!(
            counts.contains(&(blackletter_types::wiki::WikiKind::Character, 2)),
            "rail counts must include the campaign Character rows: {counts:?}"
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn campaign_without_a_matching_vault_folder_falls_back_unscoped(cx: &mut TestAppContext) {
    let (window, root, dir) = wiki_layer_env(cx, "Menocht");
    cx.simulate_keystrokes(window.into(), "ctrl-3");
    cx.run_until_parked();
    cx.read(|cx| {
        let root = root.read(cx);
        assert_eq!(
            root.vault_status().as_deref(),
            Some("vault: Dnd (unscoped)"),
            "a campaign named differently than its vault folder keeps the whole layer"
        );
        let wiki = root.wiki().expect("wiki built");
        let counts = wiki.read(cx).rail_counts();
        assert!(
            counts.contains(&(blackletter_types::wiki::WikiKind::Character, 2)),
            "the unscoped fallback still feeds the layer: {counts:?}"
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn no_vault_key_means_no_campaign_layer_and_no_status(cx: &mut TestAppContext) {
    let (window, root) = open(cx);
    cx.simulate_keystrokes(window.into(), "ctrl-3");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| root.read(cx).vault_status()), None);
}

/// The [ / ] sub-tab chords inside the Workshop (workshop plan):
/// bound at the root context and wired to handlers — the missing
/// `.on_action` wiring pitfall makes a bound key silently dead, so
/// this drives the keystrokes, not the methods.
#[gpui::test]
fn the_workshop_sub_tab_chords_cycle_planner_inspector_staging(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(crate::wizard::wizard_keys());
        cx.bind_keys(crate::planner_view::planner_keys());
        cx.bind_keys(crate::monster_workshop::monster_workshop_keys());
        Autosave::init(cx);
    });
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let corpus = std::sync::Arc::new(
        blackletter_types::database::corpus::Corpus::load(
            &dir,
            blackletter_types::database::reference::Edition::Y2014,
        )
        .expect("vendored corpus loads"),
    );
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session::default(),
            None,
            Some(corpus),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "ctrl-4");
    cx.run_until_parked();
    let root = window.root(cx).unwrap();
    assert_eq!(root.read_with(cx, |r, _| r.mode()), Mode::Workshop);
    assert_eq!(
        root.read_with(cx, |r, _| r.workshop_tab()),
        WorkshopTab::Planner,
        "the Planner is the default sub-tab"
    );
    // The Planner took the keyboard on entry; [ and ] are bound at
    // the root context and must still reach the root handlers.
    cx.simulate_keystrokes(window.into(), "]");
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.workshop_tab()),
        WorkshopTab::Inspector,
        "] advances the sub-tab"
    );
    cx.simulate_keystrokes(window.into(), "] ]");
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.workshop_tab()),
        WorkshopTab::Monsters,
        "] reaches the Monsters sub-tab"
    );
    cx.simulate_keystrokes(window.into(), "]");
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.workshop_tab()),
        WorkshopTab::Planner,
        "] wraps back to the Planner"
    );
    cx.simulate_keystrokes(window.into(), "[");
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.workshop_tab()),
        WorkshopTab::Monsters,
        "[ walks backwards"
    );
}

/// Live-GUI finding (2026-12-14 probe): ctrl-shift-n opened the
/// wizard from the Sheet tab but did nothing from the Workshop's
/// Planner sub-tab, where the Planner entity holds focus. This
/// mirrors that exact sequence — the chord must reach the root's
/// NewCharacter handler no matter which view has the keyboard.
#[gpui::test]
fn ctrl_shift_n_opens_the_wizard_from_the_planner(cx: &mut gpui::TestAppContext) {
    use crate::autosave::Autosave;
    use crate::session::Session;
    cx.update(|cx| {
        cx.bind_keys(keybindings());
        cx.bind_keys(crate::sheet_view::keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(crate::wizard::wizard_keys());
        cx.bind_keys(crate::planner_view::planner_keys());
        cx.bind_keys(crate::monster_workshop::monster_workshop_keys());
        Autosave::init(cx);
    });
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    let corpus = std::sync::Arc::new(
        blackletter_types::database::corpus::Corpus::load(
            &dir,
            blackletter_types::database::reference::Edition::Y2014,
        )
        .expect("vendored corpus loads"),
    );
    let window = cx.add_window(|_, cx| {
        RootView::new(
            cx,
            Session {
                mode: crate::session::StoredMode::Workshop,
                ..Session::default()
            },
            None,
            Some(corpus),
            Library::default(),
            None,
            None,
        )
    });
    window
        .update(cx, |view, window, cx| {
            view.init_theme(window);
            // Mirror main.rs's startup path for a restored workshop
            // session: sheet + planner built, keyboard on the
            // Planner — no ctrl-4 chord involved.
            view.ensure_sheet(window, cx);
            view.ensure_planner(window, cx);
        })
        .unwrap();
    let root = window.root(cx).unwrap();
    assert_eq!(root.read_with(cx, |r, _| r.mode()), Mode::Workshop);
    assert!(
        root.read_with(cx, |r, _| r.planner().is_some()),
        "the Planner is built and focused on workshop restore"
    );
    // The chord that silently died in the live probe.
    cx.simulate_keystrokes(window.into(), "ctrl-shift-n");
    cx.run_until_parked();
    assert!(
        root.read_with(cx, |r, _| r.wizard().is_some()),
        "ctrl-shift-n opens the wizard while the Planner holds focus"
    );
    // …and the wizard must HOLD the keyboard: set_mode early-returns
    // when the mode is unchanged (already Workshop), skipping its
    // focus handoff, so the wizard rendered with focus parked on the
    // Planner (live probe: every keystroke logged ctx=[]).
    let focused = window
        .update(cx, |_, window, cx| window.focused(cx))
        .unwrap();
    let wizard_handle = root.read_with(cx, |r, cx| r.wizard().unwrap().read(cx).focus_handle(cx));
    assert_eq!(
        focused.as_ref(),
        Some(&wizard_handle),
        "the wizard holds window focus after ctrl-shift-n from the Planner"
    );
}
