//! Sheet view tests.

use super::*;
use crate::autosave::Autosave;
use crate::root::Mode;
use crate::session::Session;
use crate::sheet_view::diffs::ability_row_text;
use gpui::{Entity, TestAppContext, WindowHandle};

mod test_combat;
mod test_companions;
mod test_features;
mod test_levelup;
mod test_library;
mod test_purse;
mod test_spells;
mod test_wiki;

fn open_sheet(cx: &mut TestAppContext) -> (WindowHandle<RootView>, Entity<RootView>) {
    open_sheet_with(cx, None)
}

fn test_corpus() -> Arc<Corpus> {
    Arc::new(test_corpus_owned())
}

fn test_corpus_owned() -> Corpus {
    use blackletter_types::database::reference::Edition;
    // The corpus is vendored in-repo under `srd/`.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads")
}

fn open_sheet_with(
    cx: &mut TestAppContext,
    corpus: Option<Arc<Corpus>>,
) -> (WindowHandle<RootView>, Entity<RootView>) {
    open_sheet_sized(cx, corpus, None)
}

/// `window_size: Some(..)` opens a fixed-size window (layout-sensitive
/// tests: the default maximized test window never overflows).
fn open_sheet_sized(
    cx: &mut TestAppContext,
    corpus: Option<Arc<Corpus>>,
    window_size: Option<gpui::Size<gpui::Pixels>>,
) -> (WindowHandle<RootView>, Entity<RootView>) {
    cx.update(|cx| {
        cx.bind_keys(crate::root::keybindings());
        cx.bind_keys(keybindings());
        cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
        cx.bind_keys(crate::picker::picker_keys());
        cx.bind_keys(crate::form::form_keys());
        cx.bind_keys(crate::levelup_view::levelup_keys());
        cx.bind_keys(crate::class_view::class_keys());
        cx.bind_keys(crate::asi_view::asi_keys());
        Autosave::init(cx);
    });
    let window = match window_size {
        Some(size) => cx.open_window(size, |_, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                corpus.clone(),
                Library::default(),
                None,
                None,
            )
        }),
        None => cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                corpus,
                Library::default(),
                None,
                None,
            )
        }),
    };
    window
        .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
        .unwrap();
    // Sheet mode is the default mode; build the view explicitly.
    let root = window.root(cx).unwrap();
    let _ = window.update(cx, |view, window, cx| view.ensure_sheet(window, cx));
    (window, root)
}

fn sheet(cx: &TestAppContext, root: &Entity<RootView>) -> Entity<SheetView> {
    cx.read(|cx| root.read(cx).sheet_view().cloned())
        .expect("sheet view built")
}
#[gpui::test]
#[ignore]
fn bench_sheet_frames(cx: &mut TestAppContext) {
    use std::time::Instant;
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    cx.run_until_parked();
    let t = Instant::now();
    for _ in 0..50 {
        let _ = window.update(cx, |v, window, cx| {
            let _ = v.render(window, cx);
        });
    }
    eprintln!("sheet root render x50 (element build): {:?}", t.elapsed());
    let t = Instant::now();
    for _ in 0..10 {
        root.update(cx, |_v, cx| cx.notify());
        cx.run_until_parked();
    }
    eprintln!("sheet full frame idle x10: {:?}", t.elapsed());
    let t = Instant::now();
    for _ in 0..10 {
        cx.simulate_keystrokes(window.into(), "j");
        cx.run_until_parked();
    }
    eprintln!("sheet full frame keystroke x10: {:?}", t.elapsed());
    // The wiki detail WITH a character loaded: the add-preview delta
    // (clone-and-diff) rides every wiki typing frame in real use.
    let wiki = window
        .update(cx, |_view, _window, cx| {
            let weak = cx.entity().downgrade();
            cx.new(|app| {
                crate::wiki_view::WikiView::new(
                    test_corpus(),
                    app.new(|_| blackletter_types::library::Library::default()),
                    Some(weak),
                    None,
                    None,
                    app,
                )
            })
        })
        .unwrap();
    wiki.update(cx, |w, cx| {
        let t = Instant::now();
        for _ in 0..200 {
            let d = w.selected_detail(cx);
            std::hint::black_box(d.as_ref().map(|d| d.delta.len()));
        }
        eprintln!("selected_detail x200 (with char): {:?}", t.elapsed());
    });
}
#[gpui::test]
fn e_rename_type_enter_commits(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "e");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).field.is_some()),
        "field opens on e (rename moved off enter)"
    );
    cx.simulate_input(window.into(), "Minsc");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.name.clone()),
        "Minsc"
    );
}
#[gpui::test]
fn enter_on_basic_opens_the_class_info_popup(cx: &mut TestAppContext) {
    let (window, root) = open_sheet_with(cx, Some(test_corpus()));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).class_info.is_some()),
        "enter on the Basic tab opens the class popup, not rename"
    );
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).class_info.is_none()),
        "esc closes the class popup"
    );
}
#[gpui::test]
fn space_toggles_skill_proficiency_and_moves_the_check(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ]"); // Skills
    cx.run_until_parked();
    let before = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        c.skills.check(&Skill::Athletics, &c.ability_scores)
    });
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    let (prof, after) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (
            c.skills.proficiencies.contains(Skill::Acrobatics),
            c.skills.check(&Skill::Acrobatics, &c.ability_scores),
        )
    });
    assert!(prof, "row 0 is Acrobatics (Skill::ALL is alphabetical)");
    assert_eq!(after, before + 2, "PB is +2 at level 1");
    cx.simulate_keystrokes(window.into(), "space"); // toggle back
    cx.run_until_parked();
    assert!(!cx.read(|cx| {
        view.read(cx)
            .doc()
            .character
            .skills
            .proficiencies
            .contains(Skill::Acrobatics)
    }));
}
#[test]
fn ability_row_shows_the_effective_score_with_racial_bonus() {
    use blackletter_types::sheet::{feature::AbilityScoreBonus, race::Race};
    // Aldric's shape: cha base 19 (17 + ASI 2) + Human's +1 living in
    // modifiers(), never in base.
    let mut c = blackletter_types::Character::default();
    c.ability_scores.cha.base = 19;
    c.race = Some(Race {
        name: "Human".into(),
        ability_bonuses: vec![AbilityScoreBonus {
            score: Score::Cha,
            bonus: 1,
        }],
        ..Default::default()
    });
    let row = ability_row_text(&c, Score::Cha);
    assert!(row.contains("20"), "effective 19+1 shown: {row}");
    assert!(row.contains("(+5)"), "{row}");
    assert!(row.contains("+1 bonus"), "{row}");
}
#[gpui::test]
fn ability_plus_minus_moves_score_and_modifier(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "]"); // Abilities
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "= = = = = = = = =");
    cx.run_until_parked();
    let (base, modifier) = cx.read(|cx| {
        let c = &view.read(cx).doc().character;
        (
            c.ability_scores.str.base,
            c.ability_modifier_for(Score::Str),
        )
    });
    assert_eq!(base, 19, "default 10 + 9 presses");
    assert_eq!(modifier, 4);
}
#[gpui::test]
fn proficiency_toggles_and_xp_row(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ]"); // Skills & Saves
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Skills);
    // Walk to the first PROFICIENCIES row (24).
    cx.simulate_keystrokes(
        window.into(),
        "j j j j j j j j j j j j j j j j j j j j j j j j",
    );
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).sel), 24);
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert!(
        cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .proficiencies
                .armor
                .contains(ArmorProf::Light)
        }),
        "space toggles light armor on"
    );
    // XP row lives at the bottom of Combat.
    cx.simulate_keystrokes(window.into(), "]"); // Combat
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "j j j j j j j j j j");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "+");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).doc().character.xp), 100);
}
#[gpui::test]
fn selection_scrolls_into_view(cx: &mut TestAppContext) {
    // Short window: the Skills list (~34 rows) cannot fit, so the
    // viewport must follow the selection (user ruling 2026-11-24).
    let (window, root) =
        open_sheet_sized(cx, None, Some(gpui::size(gpui::px(900.), gpui::px(420.))));
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ]"); // Skills & Saves
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).scroll_offset_y()) > -40.,
        "a fresh section starts at the top (within padding slack)"
    );
    // Walk to the first PROFICIENCIES row (24).
    cx.simulate_keystrokes(
        window.into(),
        "j j j j j j j j j j j j j j j j j j j j j j j j",
    );
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).sel), 24);
    assert!(
        cx.read(|cx| view.read(cx).scroll_offset_y()) < 0.,
        "selection past the viewport bottom must scroll the list"
    );
    // Section switches reset the viewport to the top.
    cx.simulate_keystrokes(window.into(), "]"); // Combat
    cx.run_until_parked();
    assert!(
        cx.read(|cx| view.read(cx).scroll_offset_y()) > -40.,
        "section switch resets the viewport to the top"
    );
}
#[gpui::test]
fn focus_survives_section_navigation(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let _view = sheet(cx, &root);
    let before = window
        .update(cx, |_, window, cx| window.focused(cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "]");
    cx.run_until_parked();
    let after = window
        .update(cx, |_, window, cx| window.focused(cx))
        .unwrap();
    assert_eq!(before, after, "focus must not move on section change");
}
#[gpui::test]
fn tab_walks_sections(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Basic);
    cx.simulate_keystrokes(window.into(), "] ]");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Skills);
    cx.simulate_keystrokes(window.into(), "[");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Abilities);
}
#[gpui::test]
fn sheet_field_backspace_edits_the_prompt(cx: &mut TestAppContext) {
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "d"); // damage prompt
    cx.run_until_parked();
    cx.simulate_input(window.into(), "45");
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "backspace"); // "45" -> "4"
    cx.run_until_parked();
    let hp0 = cx.read(|cx| view.read(cx).doc().character.health.current);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    let hp1 = cx.read(|cx| view.read(cx).doc().character.health.current);
    assert_eq!(hp0 - hp1, 4, "backspace must edit the field before commit");
}
