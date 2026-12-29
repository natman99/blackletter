//! Sheet mode: the editable character document + three-column layout.
//!
//! Layout (plan Task 3.1): left = section nav, center = the section form,
//! right = an always-visible summary card. The view never recomputes
//! modifiers — every number on screen comes from the engine's derived
//! getters (`armor_class_total()`, `skill_check()`, `passive_senses()`, …).

mod combat;
mod companions;
mod conditions;
mod doc;
mod features;
mod fields;
mod inventory;
mod levelup;
mod library;
mod render;
mod rolls;
mod spells;

use std::path::PathBuf;
use std::sync::Arc;

use blackletter_types::{
    Item, Score,
    class::CastingMechanic,
    condition::{Condition, ConditionKind},
    damage::DamageType,
    database::corpus::Corpus,
    database::grants::{grant_for, name_eq},
    library::Library,
    roll::Advantage,
    sheet::companion::CompanionStats,
    sheet::feature::Effect,
    sheet::grant::Modifiers,
    sheet::proficiencies::{ArmorProf, WeaponProf},
    skills::Skill,
    wiki::WikiKind,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    KeyBinding, SharedString, StatefulInteractiveElement, WeakEntity, Window, actions, div,
    prelude::*,
};

pub use doc::SheetDoc;

use crate::asi_view::{ASI_CTX, AsiOutcome, AsiView};
use crate::class_view::{CLASS_CTX, ClassInfoView, ClassNext, ClassPrev, CloseClassInfo};
use crate::design;
use crate::field::{Field, FieldElement, FieldOwner};
use crate::picker::{PickKind, Picker, PickerOutcome};
use crate::root::RootView;
use crate::theme;

pub const SHEET_CTX: &str = "Sheet";

actions!(
    sheet,
    [
        WikiLookUp,
        Save,
        Undo,
        Redo,
        NextSection,
        PrevSection,
        EditName,
        SelectClassUp,
        SelectClassDown,
        LevelUp,
        LevelDown,
        AddClass,
        ToggleRow,
        QuickDamage,
        QuickHeal,
        RestoreSlot,
        CycleDamageType,
        RollDeathSave,
        ShortRest,
        LongRest,
        TrayAttack,
        TraySave,
        TrayCheck,
        TrayDamage,
        OpenPicker,
        NewCustom,
        ExpandRow,
        UseCharge,
        DeleteGrant,
        RemoveClass,
        SwapSpell,
        SwapCompanionForm,
        SwapCompanionFormBack,
        CycleChoiceBack,
    ]
);

pub fn keybindings() -> Vec<KeyBinding> {
    let ctx = Some(SHEET_CTX);
    let mut kb: Vec<KeyBinding> = Vec::new();
    macro_rules! bind {
        ($($key:literal => $action:ident),* $(,)?) => {
            $( kb.push(KeyBinding::new($key, $action, ctx)); )*
        };
    }
    bind!(
        // NB: not tab/shift-tab — gpui's default focus traversal fires even
        // when a context binding matches, which silently steals input focus
        // from the view's Field. Brackets keep the keyboard contract honest.
        "]" => NextSection,
        "[" => PrevSection,
        "j" => SelectClassDown,
        "k" => SelectClassUp,
        // NB: symbol keys are bound by the CHARACTER gpui's Wayland layer
        // produces ("=", "+", "-", not =/+/"minus") — a named
        // keysym never matches live keystrokes (found live 2026-11-24).
        // "add"/"subtract" are the numpad keys (KP_Add -> "add").
        "+" => LevelUp,
        "=" => LevelUp,
        "add" => LevelUp,
        "-" => LevelDown,
        "subtract" => LevelDown,
        "m" => AddClass,
        // enter is the READ key (expand description / class details);
        // rename lives on `e` and only does anything on the Basic tab.
        "enter" => ExpandRow,
        "e" => EditName,
        "space" => ToggleRow,
        "u" => UseCharge,
        "shift-d" => DeleteGrant,
        "shift-r" => SwapSpell,
        "shift-m" => RemoveClass,
        "g" => SwapCompanionForm,
        "shift-g" => SwapCompanionFormBack,
        "shift-t" => CycleChoiceBack,
        "d" => QuickDamage,
        "f" => QuickHeal,
        "z" => RestoreSlot,
        "t" => CycleDamageType,
        "r" => RollDeathSave,
        "s" => ShortRest,
        "shift-s" => LongRest,
        "a" => TrayAttack,
        "v" => TraySave,
        "c" => TrayCheck,
        "x" => TrayDamage,
        "/" => OpenPicker,
        "n" => NewCustom,
        "w" => WikiLookUp,
        "ctrl-z" => Undo,
        "ctrl-shift-z" => Redo,
        "ctrl-s" => Save,
    );
    kb
}

/// The left-nav sections (plan Task 3.1 list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Basic,
    Abilities,
    Skills,
    Combat,
    Spells,
    Inventory,
    Purse,
    Companions,
    Features,
    Conditions,
    Notes,
}

impl Section {
    const ALL: [Section; 11] = [
        Section::Basic,
        Section::Abilities,
        Section::Skills,
        Section::Combat,
        Section::Spells,
        Section::Inventory,
        Section::Purse,
        Section::Companions,
        Section::Features,
        Section::Conditions,
        Section::Notes,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Basic => "Basic",
            Section::Abilities => "Abilities",
            Section::Skills => "Skills & Saves",
            Section::Combat => "Combat",
            Section::Spells => "Spells",
            Section::Inventory => "Inventory",
            Section::Purse => "Purse",
            Section::Companions => "Companions",
            Section::Features => "Features & Feats",
            Section::Conditions => "Conditions",
            Section::Notes => "Notes",
        }
    }

    fn next(self) -> Section {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap();
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    fn prev(self) -> Section {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap();
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// What the one-line field is currently editing.
#[derive(Debug, Clone, Copy)]
enum FieldTarget {
    Name,
    /// Numeric prompt: damage or heal amount.
    Amount(bool),
    /// New inventory item name prompt.
    NewItem,
    /// Dice-tray roll prompt.
    Roll(RollKind),
    /// Purse: add coins (credit).
    PurseAdd,
    /// Purse: spend coins (smart change).
    PurseSpend,
    /// Purse: set one denomination exactly.
    PurseSet,
    /// Purse: new gem / art object name.
    NewGem,
}

/// What the dice tray is prompting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollKind {
    Attack,
    Save,
    Check,
    Damage,
}

/// The six ability rows in the Abilities section.
const SCORE_ROWS: [Score; 6] = [
    Score::Str,
    Score::Dex,
    Score::Con,
    Score::Int,
    Score::Wis,
    Score::Cha,
];

/// The action rows in the Combat section.
const COMBAT_ROWS: usize = 14;
const COMBAT_LABELS: [&str; COMBAT_ROWS] = [
    "apply damage (amount via d)",
    "heal (amount via enter)",
    "HP bonus (+/-)",
    "AC flat override (space toggles)",
    "gold (+/-)",
    "exhaustion (+/-)",
    "short rest (space)",
    "long rest (space)",
    "spend hit die (space)",
    "roll death save (space)",
    "xp (+/- by 100)",
    "death save successes (+/-)",
    "death save failures (+/-)",
    "stable (space toggles)",
];

/// The six toggleable proficiency categories (Skills section rows
/// 24..30); specific/tool proficiencies display below, read-only.
const PROF_LABELS: [(&str, ProfKind); 6] = [
    ("light armor", ProfKind::Armor(ArmorProf::Light)),
    ("medium armor", ProfKind::Armor(ArmorProf::Medium)),
    ("heavy armor", ProfKind::Armor(ArmorProf::Heavy)),
    ("shields", ProfKind::Armor(ArmorProf::Shields)),
    ("simple weapons", ProfKind::Weapon(WeaponProf::Simple)),
    ("martial weapons", ProfKind::Weapon(WeaponProf::Martial)),
];

#[derive(Debug, Clone, Copy)]
enum ProfKind {
    Armor(ArmorProf),
    Weapon(WeaponProf),
}

/// A level-up confirmed in the overlay but not yet applied: the ASI
/// decision (feat or ability bumps) has to land first, and cancelling
/// it drops this so the sheet is never left half-improved.
struct PendingLevelUp {
    class_pos: usize,
    hp_gain: i64,
    subclass: Option<(String, String)>,
}

pub struct SheetView {
    doc: SheetDoc,
    /// The campaign's `characters/` dir for first-saves of new sheets.
    characters_dir: Option<PathBuf>,
    /// The SRD corpus for the pickers (plan Task 4.2); `None` disables them.
    corpus: Option<Arc<Corpus>>,
    /// The custom-content library (plan Task 4.3), merged into every picker.
    library: Entity<Library>,
    root: WeakEntity<RootView>,
    section: Section,
    focus_handle: FocusHandle,
    /// Index of the class the +/- keys act on (multiclass editing).
    class_sel: usize,
    /// Row selection inside the active section (reset on section change).
    sel: usize,
    /// Damage type the quick-damage keys cycle through (for resistances).
    damage_type: DamageType,
    field: Option<(FieldTarget, Field)>,
    /// The open SRD picker overlay, if any.
    picker: Option<Entity<Picker>>,
    /// The open level-up overlay (plan Task 5.2).
    levelup: Option<Entity<crate::levelup_view::LevelUpView>>,
    /// The open custom-entry form overlay, if any (plan Task 4.3).
    form: Option<Entity<crate::form::Form>>,
    /// The class-detail popup opened by enter on the Basic tab.
    class_info: Option<Entity<ClassInfoView>>,
    asi: Option<Entity<AsiView>>,
    /// A level-up that granted an ASI, waiting on the feat-or-ASI
    /// decision before anything touches the sheet (see `on_levelup_done`).
    pending_levelup: Option<PendingLevelUp>,
    /// Row whose full description is expanded for reading (enter toggles).
    expanded: Option<(Section, usize)>,
    /// Row armed for deletion by the two-keystroke `D` confirm.
    armed_delete: Option<usize>,
    /// Dice-tray result log, newest first (max 5).
    roll_log: Vec<String>,
    log_scroll: gpui::ScrollHandle,
    /// Meter name of the slot spent by the most recent cast (for `z`).
    last_cast_slot: Option<String>,
    /// The last hit die spent: (class slot, HP healed). `z` on the
    /// Combat hit-die row refunds the die and takes back the heal —
    /// the tooltip promises z restores, and it now does (user bug
    /// 2026-12-13).
    last_hit_die: Option<(usize, i64)>,
    /// Meter name of the grant charge spent most recently (for `z` on
    /// the Features tab, mirroring last_cast_slot; user ask 2026-11-29).
    last_spent_charge: Option<String>,
    blank: Field,
    /// Scroll viewport for the center column's section (user ruling
    /// 2026-11-24: every section tab must scroll at short window heights).
    scroll: gpui::ScrollHandle,
}

impl SheetView {
    pub fn new(
        doc: SheetDoc,
        characters_dir: Option<PathBuf>,
        corpus: Option<Arc<Corpus>>,
        library: Entity<Library>,
        root: WeakEntity<RootView>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            doc,
            characters_dir,
            corpus,
            library,
            root,
            section: Section::Basic,
            focus_handle: cx.focus_handle(),
            class_sel: 0,
            sel: 0,
            damage_type: DamageType::Bludgeoning,
            field: None,
            picker: None,
            levelup: None,
            form: None,
            class_info: None,
            asi: None,
            pending_levelup: None,
            expanded: None,
            armed_delete: None,
            roll_log: Vec::new(),
            log_scroll: gpui::ScrollHandle::new(),
            last_cast_slot: None,
            last_hit_die: None,
            last_spent_charge: None,
            blank: Field::new(""),
            scroll: gpui::ScrollHandle::new(),
        }
    }

    pub fn doc(&self) -> &SheetDoc {
        &self.doc
    }

    /// Replace the whole character in ONE undo snapshot (workshop
    /// Planner commit: the branch build becomes the sheet).
    pub fn replace_character(&mut self, c: blackletter_types::sheet::Character) {
        self.doc.edit(|ch| *ch = c);
    }

    #[allow(dead_code)] // read by tests
    pub fn section(&self) -> Section {
        self.section
    }

    /// Current vertical scroll offset of the center column (negative =
    /// scrolled down). Read by the scroll test.
    #[allow(dead_code)] // read by tests
    pub fn scroll_offset_y(&self) -> f32 {
        self.scroll.offset().y.as_f32()
    }

    fn report(&self, line: impl Into<SharedString>, cx: &mut Context<Self>) {
        let line = line.into();
        let root = self.root.clone();
        cx.defer(move |cx| {
            root.update(cx, |root, cx| root.set_status(line, cx)).ok();
        });
    }

    // ---- mutations: snapshot -> mutate -> notify -> dirty (plan ruling) ----

    /// The wiki entry (kind, name) the selected row refers to, if any.
    /// Features rows carry no kind tag (feat/feature/trait share the list),
    /// so they match by name across kinds.
    fn wiki_row_name(&self) -> Option<(Option<WikiKind>, String)> {
        match self.section {
            // A Basic-tab class row names a class: w opens its wiki
            // entry (user ask: class list -> wiki).
            Section::Basic => self
                .doc
                .character
                .classes
                .classes
                .get(self.class_sel)
                .map(|cl| {
                    let name = match &cl.class {
                        blackletter_types::sheet::class::ClassType::Other(n) => n.clone(),
                        c => format!("{c:?}"),
                    };
                    (Some(WikiKind::Class), name)
                }),
            Section::Spells => self
                .spell_rows()
                .get(self.sel)
                .map(|(n, _)| (Some(WikiKind::Spell), n.clone())),
            // Kind-agnostic: the sheet's inventory mixes plain items and
            // magic items, which are separate wiki kinds.
            Section::Inventory => self
                .doc
                .character
                .inventory
                .0
                .keys()
                .nth(self.sel)
                .map(|n| (None, n.clone())),
            Section::Features => self
                .grant_rows()
                .get(self.sel)
                .map(|(n, _)| (None, n.clone())),
            Section::Companions => {
                let held = self.companion_rows();
                if let Some((index, name)) = held.get(self.sel) {
                    // A monster-backed companion is standing inside a
                    // wiki entry: jump to the block (Imp, Zombie), not
                    // to the companion row's display name. A
                    // formula-backed one (drake, steel defender, the
                    // druid's beasts) has no monster row, so fall back
                    // to a kind-agnostic name search that a campaign
                    // `#monster` note could still answer.
                    use blackletter_types::database::companion::StatBlock;
                    let monster = self.companion_def(index).and_then(|d| match &d.stat_block {
                        StatBlock::Monster(mi) => self
                            .corpus
                            .as_ref()?
                            .monsters
                            .iter()
                            .find(|m| m.index == *mi)
                            .map(|m| m.name.clone()),
                        StatBlock::Own => None,
                    });
                    return Some(match monster {
                        Some(m) => (Some(WikiKind::Monster), m),
                        None => (None, name.clone()),
                    });
                }
                // A cast row names a summoning spell.
                self.companion_cast_rows()
                    .get(self.sel.saturating_sub(held.len()))
                    .map(|(spell, _)| {
                        let name = self
                            .corpus
                            .as_ref()
                            .and_then(|c| c.spell(spell))
                            .map_or_else(|| spell.clone(), |s| s.name.clone());
                        (Some(WikiKind::Spell), name)
                    })
            }
            Section::Conditions => {
                let customs: Vec<String> = self
                    .doc
                    .character
                    .conditions
                    .conditions
                    .iter()
                    .filter(|c| matches!(c.kind, ConditionKind::Custom(_)))
                    .map(|c| c.kind.to_string())
                    .collect();
                if self.sel < customs.len() {
                    Some((Some(WikiKind::Condition), customs[self.sel].clone()))
                } else {
                    Self::KIND_ROWS
                        .get(self.sel - customs.len())
                        .map(|k| (Some(WikiKind::Condition), k.to_string()))
                }
            }
            _ => None,
        }
    }

    /// Character name for the root status bar.
    pub fn character_name(&self) -> String {
        self.doc.character.name.clone()
    }

    fn on_wiki_lookup(&mut self, _: &WikiLookUp, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, name)) = self.wiki_row_name() else {
            self.report("nothing to look up on this row", cx);
            return;
        };
        let root = self.root.clone();
        // build_wiki mutates root, but root is NOT on the update stack
        // here (this handler runs inside the sheet's update), so it's safe.
        let Ok(Some(wiki)) = root.update(cx, |root, cx| root.build_wiki(cx)) else {
            return; // build_wiki reported why to the status bar
        };
        // open_by_name -> sync_detail reads root AND this sheet for the
        // known-badge; both are on the stack right now (crash 2026-12-01:
        // "cannot read RootView while it is already being updated").
        // Defer the jump until the stack unwinds — same trick
        // RootView::render uses for note_sheet.
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            // The sheet tab becomes a jump-list mark BEFORE the entry
            // push, so ctrl-o from the wiki hops back to the sheet.
            wiki.update(cx, |view, _cx| view.push_sheet_mark());
            let found = wiki.update(cx, |view, cx| view.open_by_name(kind, &name, cx));
            if !found {
                let _ = me.update(cx, |sheet, cx| {
                    sheet.report(format!("wiki has no entry matching {name}"), cx);
                });
                return;
            }
            // active_window() is focus-based and None in headless tests;
            // scan the window list for the RootView window instead.
            let win = cx
                .windows()
                .into_iter()
                .find_map(|w| w.downcast::<crate::root::RootView>());
            if let Some(win) = win {
                let _ = win.update(cx, |root, window, cx| {
                    root.set_mode(crate::root::Mode::Wiki, window, cx);
                });
            }
        });
    }

    fn on_next_section(&mut self, _: &NextSection, _: &mut Window, cx: &mut Context<Self>) {
        self.section = self.section.next();
        self.sel = 0;
        self.armed_delete = None;
        // Top strategy (not minimal-scroll): the stale child_bounds from
        // the outgoing section make a FirstVisible pass a no-op.
        self.scroll.scroll_to_top_of_item(0);
        cx.notify();
    }

    fn on_prev_section(&mut self, _: &PrevSection, _: &mut Window, cx: &mut Context<Self>) {
        self.section = self.section.prev();
        self.sel = 0;
        self.armed_delete = None;
        self.scroll.scroll_to_top_of_item(0);
        cx.notify();
    }

    /// Number of selectable rows in the active section.
    fn rows(&self) -> usize {
        match self.section {
            Section::Basic => self.doc.character.classes.classes.len(),
            Section::Abilities => 6,
            Section::Skills => 30,
            Section::Combat => COMBAT_ROWS,
            Section::Spells => self.spell_rows().len(),
            Section::Conditions => self.condition_rows(),
            Section::Inventory => self.doc.character.inventory.0.len() + 1,
            Section::Purse => self.purse_rows(),
            Section::Companions => self.companion_rows().len() + self.companion_cast_rows().len(),
            Section::Features => self.grant_rows().len(),
            _ => 0,
        }
    }

    fn on_select_class_up(&mut self, _: &SelectClassUp, _: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Basic => self.class_sel = self.class_sel.saturating_sub(1),
            _ => self.sel = self.sel.saturating_sub(1),
        }
        self.scroll_sel_into_view();
        cx.notify();
    }

    fn on_select_class_down(
        &mut self,
        _: &SelectClassDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.section {
            Section::Basic => {
                let n = self.doc.character.classes.classes.len();
                if n > 0 {
                    self.class_sel = (self.class_sel + 1).min(n - 1);
                }
            }
            _ => {
                let n = self.rows();
                if n > 0 {
                    self.sel = (self.sel + 1).min(n - 1);
                }
            }
        }
        self.scroll_sel_into_view();
        cx.notify();
    }

    // ---- dice tray (Task 3.3) ----

    fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.undo() {
            self.report("undo", cx);
        }
        cx.notify();
    }

    fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.redo() {
            self.report("redo", cx);
        }
        cx.notify();
    }

    fn on_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        match self.characters_dir.clone() {
            Some(dir) => match self.doc.save_to_dir(&dir) {
                Ok(Some(p)) => self.report(
                    format!(
                        "saved {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    cx,
                ),
                Ok(None) => self.report("nothing to save", cx),
                Err(e) => self.report(format!("save failed: {e}"), cx),
            },
            None => self.report("no campaign open (ctrl-O)", cx),
        }
    }

    /// Autosave hook: write if dirty and a campaign dir is known.
    pub fn save_if_dirty(&mut self) -> bool {
        if !self.doc.dirty {
            return false;
        }
        let Some(dir) = self.characters_dir.clone() else {
            return false;
        };
        self.doc.save_to_dir(&dir).is_ok_and(|p| p.is_some())
    }

    // ---- rendering ----

    fn abilities_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        self.section_frame(
            None,
            SCORE_ROWS
                .iter()
                .enumerate()
                .map(|(i, score)| self.row(i, ability_row_text(c, *score), cx))
                .collect::<Vec<_>>(),
            vec![],
        )
    }

    fn skills_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let skills: Vec<_> = Skill::ALL
            .iter()
            .enumerate()
            .map(|(i, skill)| {
                let prof = c.skills.proficiencies.contains(*skill);
                let total = c.skill_check(skill);
                self.row_gutter(
                    i,
                    Some((
                        if prof { "\u{25c6}" } else { "\u{25c7}" },
                        if prof {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    skill.to_string(),
                    vec![
                        div()
                            .text_color(theme::text())
                            .child(format!("{total:+}"))
                            .into_any_element(),
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(format!("({})", c.skills.score_for(skill)))
                            .into_any_element(),
                    ],
                    cx,
                )
            })
            .collect();
        let saves: Vec<_> = SCORE_ROWS
            .iter()
            .enumerate()
            .map(|(i, score)| {
                let on = match score {
                    Score::Str => c.saving_throws.str,
                    Score::Dex => c.saving_throws.dex,
                    Score::Con => c.saving_throws.con,
                    Score::Int => c.saving_throws.int,
                    Score::Wis => c.saving_throws.wis,
                    Score::Cha => c.saving_throws.cha,
                };
                self.row_gutter(
                    18 + i,
                    Some((
                        if on { "\u{25c6}" } else { "\u{25c7}" },
                        if on {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    format!("{score} save"),
                    Vec::new(),
                    cx,
                )
            })
            .collect();
        let profs: Vec<_> = PROF_LABELS
            .iter()
            .enumerate()
            .map(|(i, (label, kind))| {
                let on = match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.contains(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.contains(*w),
                };
                self.row_gutter(
                    24 + i,
                    Some((
                        if on { "\u{25c6}" } else { "\u{25c7}" },
                        if on {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    label.to_string(),
                    Vec::new(),
                    cx,
                )
            })
            .collect();
        let mut rows = skills;
        rows.push(
            div()
                .mt_2()
                .text_sm()
                .text_color(theme::dim())
                .child("SAVING THROWS")
                .into_any_element(),
        );
        rows.extend(saves);
        rows.push(
            div()
                .mt_2()
                .text_sm()
                .text_color(theme::dim())
                .child("PROFICIENCIES")
                .into_any_element(),
        );
        rows.extend(profs);
        self.section_frame(
            None,
            rows,
            vec![
                div()
                    .px_2()
                    .pb_1()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(if c.proficiencies.specific.is_empty() {
                        "specific: —".to_string()
                    } else {
                        format!(
                            "specific: {}",
                            c.proficiencies
                                .specific
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
                    .into_any_element(),
            ],
        )
    }
}
impl FieldOwner for SheetView {
    fn field(&self) -> &Field {
        self.field.as_ref().map_or(&self.blank, |(_, f)| f)
    }

    fn field_mut(&mut self) -> &mut Field {
        match &mut self.field {
            Some((_, f)) => f,
            None => &mut self.blank,
        }
    }

    fn family(&self) -> SharedString {
        crate::design::MONO.into()
    }

    fn size(&self) -> f32 {
        12.0
    }

    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for SheetView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (_, f) = self.field.as_ref()?;
        let (text, used) = f.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.as_ref()?.1.caret_selection())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, f)) = self.field.as_mut() {
            f.replace_utf16(range_utf16, new_text);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }
}

impl Focusable for SheetView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SheetView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field_active = self.field.is_some();
        let picker_open = self.picker.is_some();
        let form_open = self.form.is_some();
        div()
            .track_focus(&self.focus_handle)
            // While the picker is open its context replaces SHEET_CTX at the
            // root too: printable keys bound in SHEET_CTX (`a`, `d`, `r`)
            // would otherwise steal keystrokes from the picker's field.
            .key_context(if picker_open {
                crate::picker::PICKER_CTX
            } else if self.levelup.is_some() {
                crate::levelup_view::LEVELUP_CTX
            } else if form_open {
                crate::form::FORM_CTX
            } else if self.class_info.is_some() {
                CLASS_CTX
            } else if self.asi.is_some() {
                ASI_CTX
            } else if field_active {
                crate::dungeon_view::FIELD_CTX
            } else {
                SHEET_CTX
            })
            .size_full()
            .flex()
            .gap_2()
            .p_2()
            .on_action(cx.listener(Self::on_wiki_lookup))
            .on_action(cx.listener(Self::on_next_section))
            .on_action(cx.listener(Self::on_prev_section))
            .on_action(cx.listener(Self::on_select_class_up))
            .on_action(cx.listener(Self::on_select_class_down))
            .on_action(cx.listener(Self::on_level_up))
            .on_action(cx.listener(Self::on_level_down))
            .on_action(cx.listener(Self::on_add_class))
            .on_action(cx.listener(Self::on_edit_name))
            .on_action(cx.listener(Self::on_field_submit))
            .on_action(cx.listener(Self::on_field_cancel))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_toggle_row))
            .on_action(cx.listener(Self::on_quick_damage))
            .on_action(cx.listener(Self::on_quick_heal))
            .on_action(cx.listener(Self::on_restore_slot))
            .on_action(cx.listener(Self::on_cycle_damage_type))
            .on_action(cx.listener(Self::on_roll_death_save))
            .on_action(cx.listener(Self::on_short_rest))
            .on_action(cx.listener(Self::on_long_rest))
            .on_action(cx.listener(Self::on_tray_attack))
            .on_action(cx.listener(Self::on_tray_save))
            .on_action(cx.listener(Self::on_tray_check))
            .on_action(cx.listener(Self::on_tray_damage))
            .on_action(cx.listener(Self::on_open_picker))
            .on_action(cx.listener(Self::on_new_custom))
            .on_action(cx.listener(Self::on_expand_row))
            .on_action(cx.listener(Self::on_use_charge))
            .on_action(cx.listener(Self::on_delete_grant))
            .on_action(cx.listener(Self::on_swap_spell))
            .on_action(cx.listener(Self::on_swap_companion_form))
            .on_action(cx.listener(Self::on_swap_companion_form_back))
            .on_action(cx.listener(Self::on_cycle_choice_back))
            .on_action(cx.listener(Self::on_remove_class))
            .on_action(cx.listener(Self::on_class_next))
            .on_action(cx.listener(Self::on_class_prev))
            .on_action(cx.listener(Self::on_close_class_info))
            .child(self.nav(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // Stretch to the root's height: gpui flex defaults to
                    // start-alignment on the cross axis, so without this the
                    // column grows to its content and the section's
                    // overflow_y_scroll viewport never engages.
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .when_some(self.field.as_ref(), |d, _| {
                        d.child(
                            div()
                                .mb_1()
                                .w(gpui::px(320.))
                                .child(FieldElement::new(cx.entity())),
                        )
                    })
                    .child(self.center(cx))
                    .child(self.tray(cx)),
            )
            .child(self.summary())
            .when(field_active, |this| {
                let this = crate::field_key_actions!(this, cx, after_sheet_field_change);
                this.on_action(
                    cx.listener(|this, _: &crate::field::FieldBackspace, _, cx| {
                        if let Some((_, f)) = this.field.as_mut() {
                            f.backspace();
                            cx.notify();
                        }
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::field::FieldDelete, _, cx| {
                    if let Some((_, f)) = this.field.as_mut() {
                        f.delete_forward();
                        cx.notify();
                    }
                }))
                .on_action(
                    cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _, cx| {
                        if let Some((_, f)) = this.field.as_mut() {
                            f.delete_word_back();
                            cx.notify();
                        }
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::field::FieldLeft, _, cx| {
                    if let Some((_, f)) = this.field.as_mut() {
                        f.step_caret(-1);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(
                    |this, _: &crate::field::FieldRight, _, cx| {
                        if let Some((_, f)) = this.field.as_mut() {
                            f.step_caret(1);
                            cx.notify();
                        }
                    },
                ))
            })
            // The SRD picker paints last over a dim scrim, centered: the
            // scrim says "modal", the centering says what it belongs to.
            .when_some(self.picker.clone(), |d, p| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(p),
                )
            })
            // The level-up overlay rides the same scrim treatment.
            .when_some(self.levelup.clone(), |d, l| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(l),
                )
            })
            // The class-detail popup rides the same scrim treatment.
            .when_some(self.class_info.clone(), |d, v| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(v),
                )
            })
            // ...and so does the ASI menu.
            .when_some(self.asi.clone(), |d, v| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(v),
                )
            })
            // The custom-entry form rides the same scrim treatment.
            .when_some(self.form.clone(), |d, f| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(f),
                )
            })
    }
}

/// Added/removed entries of one list field, debug-formatted.
fn diff_list<T: PartialEq + std::fmt::Debug>(
    out: &mut Vec<String>,
    label: &str,
    before: &[T],
    after: &[T],
) {
    for x in after.iter().filter(|x| !before.contains(x)) {
        out.push(format!("+{label} {x:?}"));
    }
    for x in before.iter().filter(|x| !after.contains(x)) {
        out.push(format!("-{label} {x:?}"));
    }
}

/// One Abilities row: the EFFECTIVE score beside the effective modifier,
/// with provenance tags. The row used to print `base` beside the
/// effective modifier, so a Human's +1 (a `modifiers()` bonus, never in
/// base) read as "19 (+5)" — score and bonus disagreed on screen
/// (2026-12-04, Aldric's sheet). `[ASI +n]` marks level-up bumps baked
/// into base; `[+m bonus]` marks the modifiers() layer (racial, item,
/// feature) that base does not show.
fn ability_row_text(c: &blackletter_types::Character, score: Score) -> String {
    let from_asi: i64 = c
        .level_grants
        .iter()
        .flat_map(|g| g.deltas.iter())
        .filter(|(s, _)| *s == score)
        .map(|(_, n)| *n)
        .sum();
    let bonus = c.modifiers().score_bonus(score);
    let effective = c.ability_scores.get(&score).get() + bonus;
    let mut tag = String::new();
    if from_asi > 0 {
        tag.push_str(&format!("  [ASI +{from_asi}]"));
    }
    if bonus != 0 {
        tag.push_str(&format!("  [{bonus:+} bonus]"));
    }
    format!(
        "{:<14} {:>3}  ({:+}){tag}",
        format!("{score}"),
        effective,
        c.ability_modifier_for(score),
    )
}

/// Human-readable diff of two modifier aggregates: only what changed.
/// Text-first lines; `{:?}` on the list entries is deliberate (Score and
/// Skill debug forms read fine).
fn diff_modifiers(before: &Modifiers, after: &Modifiers) -> Vec<String> {
    let mut out = Vec::new();
    for (label, b, a) in [
        ("AC", before.ac, after.ac),
        ("initiative", before.initiative, after.initiative),
        ("speed", before.speed, after.speed),
        (
            "HP per level",
            before.health_bonus_per_level,
            after.health_bonus_per_level,
        ),
        (
            "exhaustion",
            i64::from(before.exhaustion_level),
            i64::from(after.exhaustion_level),
        ),
    ] {
        if a != b {
            out.push(format!("{label} {:+}", a - b));
        }
    }
    diff_list(
        &mut out,
        "score bonus",
        &before.score_bonuses,
        &after.score_bonuses,
    );
    diff_list(
        &mut out,
        "skill bonus",
        &before.skill_bonuses,
        &after.skill_bonuses,
    );
    diff_list(
        &mut out,
        "save bonus",
        &before.save_bonuses,
        &after.save_bonuses,
    );
    diff_list(
        &mut out,
        "proficiency",
        &before.proficiencies,
        &after.proficiencies,
    );
    diff_list(&mut out, "expertise", &before.expertise, &after.expertise);
    diff_list(&mut out, "sense", &before.senses, &after.senses);
    diff_list(&mut out, "meter", &before.meters, &after.meters);
    diff_list(&mut out, "granted spell", &before.spells, &after.spells);
    diff_list(
        &mut out,
        "condition immunity",
        &before.condition_immunities,
        &after.condition_immunities,
    );
    diff_list(
        &mut out,
        "resistance",
        &before.resistances,
        &after.resistances,
    );
    diff_list(&mut out, "immunity", &before.immunities, &after.immunities);
    diff_list(
        &mut out,
        "vulnerability",
        &before.vulnerabilities,
        &after.vulnerabilities,
    );
    diff_list(
        &mut out,
        "armor base",
        &before.armor_bases,
        &after.armor_bases,
    );
    diff_list(
        &mut out,
        "ability adds to AC",
        &before.ability_ac_bonuses,
        &after.ability_ac_bonuses,
    );
    for (label, b, a) in [
        (
            "check disadvantage",
            before.check_disadvantage,
            after.check_disadvantage,
        ),
        (
            "attack disadvantage",
            before.attack_disadvantage,
            after.attack_disadvantage,
        ),
        (
            "attacks against you: advantage",
            before.attacks_against_advantage,
            after.attacks_against_advantage,
        ),
        (
            "attacks against you: disadvantage",
            before.attacks_against_disadvantage,
            after.attacks_against_disadvantage,
        ),
        (
            "can't take actions",
            before.cant_take_actions,
            after.cant_take_actions,
        ),
        ("speed zero", before.speed_zero, after.speed_zero),
        (
            "melee auto-critical",
            before.melee_auto_critical,
            after.melee_auto_critical,
        ),
        (
            "own attacks: advantage",
            before.own_attack_advantage,
            after.own_attack_advantage,
        ),
        ("speed halved", before.speed_halved, after.speed_halved),
        (
            "all saves disadvantaged",
            before.all_saves_disadvantaged,
            after.all_saves_disadvantaged,
        ),
        ("max HP halved", before.max_hp_halved, after.max_hp_halved),
        (
            "nonmagical weapon resistance",
            before.nonmagical_weapon_resistance,
            after.nonmagical_weapon_resistance,
        ),
        (
            "all damage resistant",
            before.all_damage_resistant,
            after.all_damage_resistant,
        ),
    ] {
        if a != b {
            out.push(format!("{}{label}", if a { "+" } else { "-" }));
        }
    }
    out
}

/// `$after` hook for `field_key_actions!`: cut/paste change the text, but
/// sheet fields only commit on submit, so there is nothing to recompute.
pub fn after_sheet_field_change(_v: &mut SheetView, _cx: &mut Context<SheetView>) {}

/// The rows each custom-entry kind asks for, with defaults. Kept flat and
/// text-first: parsing is forgiving (bad numbers fall back, unknown schools
/// default), because the form is a quick capture tool, not a rules validator.
fn form_specs(kind: PickKind) -> Vec<(&'static str, String)> {
    let spec = |pairs: &[(&'static str, &str)]| {
        pairs.iter().map(|(l, v)| (*l, (*v).to_string())).collect()
    };
    match kind {
        PickKind::Spell => spec(&[
            ("name", ""),
            ("level", "1"),
            ("school", "Evocation"),
            ("cast time", "1 action"),
            ("range", "30 ft."),
            ("duration", "Instantaneous"),
            ("description", ""),
        ]),
        PickKind::Item => spec(&[("name", ""), ("quantity", "1"), ("description", "")]),
        PickKind::Feat => spec(&[("name", ""), ("description", "")]),
        PickKind::Feature => spec(&[("name", ""), ("description", "")]),
        PickKind::Trait => spec(&[("name", ""), ("description", "")]),
        PickKind::Race
        | PickKind::Class
        | PickKind::Background
        | PickKind::Subrace
        | PickKind::Character
        | PickKind::Ability
        | PickKind::Subclass => Vec::new(),
    }
}

/// Constructor used by the root view.
pub fn build(
    doc: SheetDoc,
    characters_dir: Option<PathBuf>,
    corpus: Option<Arc<Corpus>>,
    library: Entity<Library>,
    root: WeakEntity<RootView>,
    cx: &mut Context<RootView>,
) -> Entity<SheetView> {
    cx.new(|cx| SheetView::new(doc, characters_dir, corpus, library, root, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autosave::Autosave;
    use crate::root::Mode;
    use crate::session::Session;
    use gpui::{Entity, TestAppContext, WindowHandle};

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
    fn level_keys_change_levels_and_derived_numbers(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        let pb0 = cx.read(|cx| view.read(cx).doc().character.skills.proficiency_bonus);
        cx.simulate_keystrokes(window.into(), "= = = =");
        cx.run_until_parked();
        let (level, pb) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.classes.total_level(), c.skills.proficiency_bonus)
        });
        assert_eq!(level, 5);
        assert_eq!((pb0, pb), (2, 3), "PB derives from total level");
        // Undo walks the snapshots back one keystroke at a time.
        cx.simulate_keystrokes(window.into(), "ctrl-z ctrl-z ctrl-z ctrl-z");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.classes.total_level()),
            1
        );
    }

    #[gpui::test]
    fn level_up_overlay_walks_a_fighter_from_1_to_2(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "=");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).levelup.is_some()),
            "the overlay opens on + in Basic"
        );
        // HP step: enter accepts the fixed gain; confirm: enter applies.
        cx.simulate_keystrokes(window.into(), "enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.levelup.is_none(), "overlay closed after confirm");
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 2);
            // CON 10 (mod 0): fixed gain is d10/2 + 1 + 0 = 6.
            assert_eq!(c.health.max, hp0 + 6);
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Action Surge")),
                "level-2 grant landed"
            );
        });
        // One ctrl-z walks the whole level-up back (single undo snapshot).
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 1, "undo reverts the level");
            assert_eq!(c.health.max, hp0, "undo reverts the HP");
        });
    }

    #[gpui::test]
    fn level_up_overlay_esc_cancels_without_touching_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "= r escape");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.levelup.is_none(), "esc closes the overlay");
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 1, "level untouched");
            assert_eq!(c.health.max, hp0, "HP untouched");
        });
        // Keyboard focus came back to the sheet: `]` moves sections.
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).section),
            Section::Abilities,
            "focus is back on the sheet after cancel"
        );
    }

    #[gpui::test]
    fn level_up_overlay_prompts_subclass_at_3_and_asi_at_4(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // L1 -> L2 (HP, confirm).
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        // L2 -> L3: HP enter, subclass step accepts the first option
        // (champion, per the corpus order the engine tests rely on),
        // confirm enter.
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert_eq!(c.classes[0].subclass, "champion", "subclass applied");
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Improved Critical")),
                "champion level-3 feature granted"
            );
        });
        // L3 -> L4: HP enter, confirm enter — the ASI level chains the
        // feat picker (ASI row first) and the sheet stays untouched
        // until the feat-or-ASI decision lands.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.doc.character.classes[0].get_level(),
                3,
                "the level is held until the ASI/feat decision"
            );
            assert_eq!(
                v.picker.as_ref().unwrap().read(cx).row_indexes()[0],
                "asi",
                "the chained picker leads with the ASI row"
            );
        });
        // Pick the ASI row: the ASI menu opens; `l` bumps STR twice.
        cx.simulate_keystrokes(window.into(), "enter l l enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 4);
            assert_eq!(c.ability_scores.str.base, 12, "STR +2 from the ASI");
        });
    }

    #[gpui::test]
    fn level_down_past_the_archetype_unpicks_the_subclass(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).doc().character.classes[0].subclass,
                "champion",
                "archetype picked at 3"
            );
        });
        // `-` peels L3: the ledger revokes the champion grants, and the
        // archetype pick must be cleared with them (the bug: a stale
        // subclass string suppressed the overlay's archetype step
        // forever after a level-down).
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 2);
            assert_eq!(c.classes[0].subclass, "", "the archetype pick revoked");
        });
        // L2 -> L3 again: the overlay prompts the archetype once more.
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert_eq!(
                c.classes[0].subclass, "champion",
                "the archetype step re-appeared"
            );
        });
    }

    #[gpui::test]
    fn level_up_feat_pick_applies_level_and_feat_in_one_snapshot(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        // L4: the feat picker chains open; pick the first feat row
        // (row 1, under the ASI row) — picker movement is arrows,
        // printables go to the filter field.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "down enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 4, "level applied with the feat");
            assert_eq!(
                c.ability_scores.str.base, 10,
                "no ASI bumps with feat chosen"
            );
            assert_eq!(c.feats.len(), 1, "the picked feat landed");
        });
        // One ctrl-z walks level + feat back together.
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(v.doc().character.classes[0].get_level(), 3);
            assert!(v.doc().character.feats.is_empty(), "undo took the feat too");
            assert!(v.doc().character.health.max < hp0, "undo took the HP too");
        });
    }

    #[gpui::test]
    fn asi_menu_offers_two_points_capped_per_stat_and_applies(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Walk to L4: the ASI level chains the feat picker open with
        // the ASI row, so the points are never silently lost.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.doc.character.classes[0].get_level(),
                3,
                "held for the decision"
            );
            assert_eq!(
                v.picker.as_ref().unwrap().read(cx).row_indexes()[0],
                "asi",
                "the ASI level offers the ASI row through the picker"
            );
        });
        // Pick the ASI row: the standalone menu opens.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).asi.is_some()));
        // Three bumps on STR: the third is refused (max +2 per stat).
        cx.simulate_keystrokes(window.into(), "l l l");
        cx.run_until_parked();
        cx.read(|cx| {
            let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
            assert_eq!(asi.deltas(), vec![(Score::Str, 2)], "PHB +2 cap");
        });
        // Splitting past the budget is refused too.
        cx.simulate_keystrokes(window.into(), "j l");
        cx.run_until_parked();
        cx.read(|cx| {
            let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
            assert_eq!(asi.deltas(), vec![(Score::Str, 2)], "budget of 2 total");
        });
        // `h` takes a bump back off the selected score (walk `k` back
        // to STR first — `j` had moved selection to DEX).
        cx.simulate_keystrokes(window.into(), "k h");
        cx.run_until_parked();
        cx.read(|cx| {
            let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
            assert_eq!(asi.deltas(), vec![(Score::Str, 1)], "h decreases");
        });
        // Reset, split 1/1, apply.
        cx.simulate_keystrokes(window.into(), "r l j l enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.asi.is_none(), "the menu closed on confirm");
            let c = &v.doc.character;
            assert_eq!(
                c.classes[0].get_level(),
                4,
                "the level applied with the ASI"
            );
            assert_eq!(c.ability_scores.str.base, 11);
            assert_eq!(c.ability_scores.dex.base, 11);
        });
    }

    #[gpui::test]
    fn cancelling_the_chained_asi_menu_cancels_the_whole_level_up(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        // L3 -> L4: the feat picker chains; pick the ASI row.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).asi.is_some()));
        // Esc in the ASI menu cancels the ENTIRE level-up: an
        // incomplete character improvement must not land on the sheet.
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.asi.is_none(), "esc closes the ASI menu");
            assert!(
                v.pending_levelup.is_none(),
                "the pending level-up was dropped"
            );
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 3, "the level was NOT applied");
            assert_eq!(c.health.max, hp0, "HP untouched");
            assert_eq!(c.ability_scores.str.base, 10, "no bumps");
        });
    }

    #[gpui::test]
    fn level_down_revokes_asi_bumps_from_the_ledger(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Walk to L4 taking the ASI: +2 STR via the chained menu.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter l l enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.ability_scores.str.base, 12);
            assert_eq!(c.level_grants.len(), 3, "one entry per level entered");
        });
        // `-` down from 4: the ledger revokes exactly the L4 bumps.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert_eq!(c.ability_scores.str.base, 10, "ASI bumps revoked");
            assert!(c.level_grants.len() == 2, "only the L4 entry was consumed");
        });
        // `-` again (L3, no ASI level): nothing else changes.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 2);
            assert_eq!(c.ability_scores.str.base, 10);
        });
    }

    #[gpui::test]
    fn level_down_revokes_an_asi_swap_feat(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Walk to L4 taking a FEAT instead of the bumps.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "down enter");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).doc().character.feats.len()), 1);
        // `-` down from 4: the ledger's feat is revoked with the level.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert!(c.feats.is_empty(), "the ASI-swap feat was revoked");
            assert!(c.level_grants.iter().all(|g| g.level != 4));
        });
    }

    #[gpui::test]
    fn level_down_revokes_hp_and_granted_features(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        // L1 -> L2: Action Surge (with its charge meter) + fixed HP.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 2);
            assert!(c.health.max > hp0);
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Action Surge"))
            );
        });
        // `-`: HP and the level-2 feature come back off.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 1);
            assert_eq!(c.health.max, hp0, "the level's HP was revoked");
            assert!(
                !c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Action Surge")),
                "the granted feature was revoked"
            );
            assert!(!c.meters.meters.contains_key("Action Surge (1 use)"));
        });
    }

    #[gpui::test]
    fn the_first_class_can_never_be_removed(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Give the sheet a multiclass directly (wizard second, with one
        // ledgered level of its own).
        view.update(cx, |v, _| {
            let mut w = v.doc.character.classes.classes[0].clone();
            w.set_class("wizard");
            w.set_level(1);
            w.subclass = String::new();
            v.doc.character.classes.classes.push(w);
            v.doc
                .character
                .level_grants
                .push(blackletter_types::sheet::LevelGrant {
                    class_pos: 1,
                    class_index: "wizard".into(),
                    level: 1,
                    hp: 6,
                    feature_names: vec!["Spellcasting: Wizard".into()],
                    subclass_feature_names: Vec::new(),
                    deltas: Vec::new(),
                    feat: None,
                    superseded_features: Vec::new(),
                });
        });
        // `M` with the FIRST class selected: refused, stack intact.
        view.update(cx, |v, _| v.class_sel = 0);
        cx.simulate_keystrokes(window.into(), "M");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.doc().character.classes.classes.len(),
                2,
                "first class kept"
            );
            assert_eq!(v.doc().character.level_grants.len(), 1, "ledger untouched");
        });
        // `M` with the SECOND class selected: removed, and its ledger
        // entries drop with it.
        view.update(cx, |v, _| v.class_sel = 1);
        cx.simulate_keystrokes(window.into(), "M");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            let c = &v.doc().character;
            assert_eq!(
                c.classes.classes.len(),
                1,
                "the multiclass class was removed"
            );
            assert_eq!(c.classes.classes[0].class.to_string(), "Fighter");
            assert!(c.level_grants.iter().all(|g| g.class_pos == 0));
            assert!(c.level_grants.iter().all(|g| g.class_index != "wizard"));
        });
    }

    #[gpui::test]
    fn cancelling_the_chained_feat_picker_cancels_the_whole_level_up(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).picker.is_some()));
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.picker.is_none(), "esc closes the picker");
            assert!(
                v.pending_levelup.is_none(),
                "the pending level-up was dropped"
            );
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 3, "the level was NOT applied");
            assert_eq!(c.health.max, hp0, "HP untouched");
        });
    }

    #[gpui::test]
    fn add_class_is_gated_by_multiclass_prerequisites(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // All-10 default sheet: wizard needs INT 13 — the pick is refused.
        cx.simulate_keystrokes(window.into(), "m");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).picker.is_some()),
            "m opens the class picker"
        );
        cx.simulate_input(window.into(), "wizard");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(v.doc.character.classes.classes.len(), 1);
            assert!(v.picker.is_none(), "picker closed after the refusal");
        });
    }

    #[gpui::test]
    fn add_class_grants_the_reduced_multiclass_package(cx: &mut TestAppContext) {
        use blackletter_types::sheet::class::ClassType;
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Meet the wizard's INT 13 multiclass prerequisite.
        view.update(cx, |v, _| v.doc.character.ability_scores.int.base = 13);
        let profs0 = cx.read(|cx| view.read(cx).doc().character.proficiencies.specific.len());
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "m");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "wizard");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            let c = &v.doc.character;
            assert_eq!(c.classes.classes.len(), 2);
            assert_eq!(c.classes.classes[1].class, ClassType::Wizard);
            assert_eq!(c.classes.classes[1].get_level(), 1);
            assert_eq!(c.classes.total_level(), 2);
            // Level-1 HP rule: full d6 + CON mod 0.
            assert_eq!(c.health.max, hp0 + 6);
            // PHB: a new class grants no skill proficiencies; the
            // wizard's multiclass proficiency set is empty anyway.
            assert_eq!(c.proficiencies.specific.len(), profs0);
            // SRD wizard level 1 feature lands.
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name == "Spellcasting: Wizard")
                    && c.features.inner.iter().any(|f| f.name == "Arcane Recovery"),
                "SRD wizard level-1 features land"
            );
            // Multiclass caster level 1 -> two 1st-level slots.
            let slot = &c.meters.meters["spell_slot_1"];
            assert_eq!(slot.slot_number, 2);
        });
        // One ctrl-z reverts the whole multiclass.
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes.classes.len(), 1);
            assert_eq!(c.health.max, hp0);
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

    #[gpui::test]
    fn damage_respects_concentration_and_rest_restores(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.start_concentration("Haste", 13);
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).field.is_some()),
            "d opens the damage field"
        );
        cx.simulate_keystrokes(window.into(), "4");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).field.as_ref().unwrap().1.text().to_string()),
            "4"
        );
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let (hp, conc) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.health.current,
                c.concentrating.as_ref().map(|k| k.spell_name.clone()),
            )
        });
        assert_eq!(hp, 6, "4 bludgeoning against nothing resisted");
        // The concentration save is a real d20 roll: Haste survives on a save,
        // is broken otherwise. Either is consistent; anything else is not.
        assert!(
            conc.as_deref().is_none_or(|s| s == "Haste"),
            "concentration is kept or broken, never renamed"
        );

        // Long rest brings HP back to full.
        cx.simulate_keystrokes(window.into(), "shift-s");
        cx.run_until_parked();
        let full = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.health.current, c.max_health_total())
        });
        assert_eq!(full.0, full.1);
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
    fn spells_section_casts_and_toggles_prepared(cx: &mut TestAppContext) {
        use blackletter_types::{
            class::{Class, Level},
            spells::Spell,
        };
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.classes.classes.push(Class::new(Level(1), "wizard"));
                c.ability_scores.wis.base = 16;
                c.ability_modifier = Score::Wis;
                c.sync_proficiency_bonus();
                c.sync_spell_slots();
                let sp = Spell {
                    name: "shield".into(),
                    level: 1,
                    concentration: true,
                    ..Spell::default()
                };
                c.spells.spells.insert("shield".into(), sp);
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        // Slot meters live in the LEVEL 1 header now, not in rows: spend
        // both through the document so the cast below must fail.
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                if let Some(m) = c.meters.meters.get_mut("spell_slot_1") {
                    m.spent = 2;
                }
            });
        });
        cx.run_until_parked();
        // Row 0 is the shield spell row; cast with no slots left.
        cx.simulate_keystrokes(window.into(), "t");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.concentrating.is_none()),
            "a failed cast must not start concentration"
        );
        // Restore the pips, then cast: shield concentrates at DC 13.
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                if let Some(m) = c.meters.meters.get_mut("spell_slot_1") {
                    m.spent = 0;
                }
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "t");
        cx.run_until_parked();
        let snap = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.meters.meters["spell_slot_1"].spent,
                c.concentrating.as_ref().map(|k| k.spell_name.clone()),
                c.concentrating.as_ref().map(|k| k.save_dc),
            )
        });
        assert_eq!(snap.0, 1, "casting spends a slot");
        assert_eq!(snap.1.as_deref(), Some("shield"));
        assert_eq!(snap.2, Some(13), "8 + PB 2 + WIS 3");
        // Prepared toggle on the spell row (wizard = PreparedWithSpellbook).
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.spells.spells["shield"].prepared),
            "space toggles prepared for prepared casters"
        );
    }

    #[gpui::test]
    fn f_heals_through_the_amount_field(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.current);
        // Take 4 damage first so the heal isn't clamped at max HP.
        cx.simulate_keystrokes(window.into(), "d 4 enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "f 3 enter");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(view.read(cx).doc().character.health.current, hp0 - 4 + 3);
        });
    }

    #[gpui::test]
    fn wiki_preview_shows_the_item_delta_without_touching_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ] w");
        cx.run_until_parked();
        let wiki = cx
            .read(|cx| root.read(cx).wiki().cloned())
            .expect("wiki built");
        let (delta, known) = wiki.update(cx, |v, cx| {
            assert!(v.open_by_name(Some(WikiKind::Item), "breastplate", cx));
            let d = v.selected_detail(cx).expect("detail");
            (d.delta.clone(), d.on_sheet)
        });
        assert_eq!(known, Some(false));
        assert!(
            delta.iter().any(|l| l.contains("armor base")),
            "expected an armor-base delta, got {delta:?}"
        );
        // The live sheet is untouched: preview never mutates.
        let view = sheet(cx, &root);
        cx.read(|cx| {
            assert!(view.read(cx).doc().character.inventory.0.is_empty());
        });
    }

    #[gpui::test]
    fn wiki_f2_adds_the_entry_to_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        // Reach the wiki through the sheet-side jump (Conditions row).
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ] w");
        cx.run_until_parked();
        let wiki = cx
            .read(|cx| root.read(cx).wiki().cloned())
            .expect("wiki built");
        wiki.update(cx, |v, cx| {
            assert!(v.open_by_name(Some(WikiKind::Spell), "fireball", cx));
            v.add_selected(cx);
        });
        cx.run_until_parked();
        let view = sheet(cx, &root);
        cx.read(|cx| {
            assert!(
                view.read(cx)
                    .doc()
                    .character
                    .spells
                    .spells
                    .iter()
                    .any(|(_, s)| s.name == "Fireball"),
                "fireball imported onto the character"
            );
        });
    }

    #[gpui::test]
    fn w_jumps_the_wiki_to_the_row_entry(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        // Basic class rows jump to the class's wiki entry (user ask:
        // w on the class list opens it in the wiki).
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Wiki);
        let wiki = cx
            .read(|cx| root.read(cx).wiki().cloned())
            .expect("wiki built");
        cx.read(|cx| {
            assert_eq!(
                wiki.read(cx).selected_entry(),
                Some((blackletter_types::wiki::WikiKind::Class, "fighter".into())),
                "the sheet's class row opened its class entry"
            );
        });
        // Back to the sheet for the Conditions leg.
        cx.simulate_keystrokes(window.into(), "ctrl-1");
        cx.run_until_parked();
        // Walk to Conditions; the first row is the SRD Blinded condition.
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Wiki);
    }

    #[gpui::test]
    fn w_finds_magic_items_and_stays_on_misses(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.inventory
                    .0
                    .insert("Bag of Holding".into(), Default::default());
                c.inventory
                    .0
                    .insert("Flimflam Widget".into(), Default::default());
            });
            v.section = Section::Inventory;
            v.sel = 1; // BTree order: Flimflam Widget — no wiki entry.
        });
        // A miss must NOT switch tabs: the report lives on the sheet bar.
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Sheet);
        // A magic item resolves: the sheet's Item guess used to miss it.
        view.update(cx, |v, _cx| v.sel = 0); // Bag of Holding
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(root.read(cx).mode(), Mode::Wiki);
            let wiki = root.read(cx).wiki().expect("wiki built").read(cx);
            assert_eq!(
                wiki.selected_entry(),
                Some((WikiKind::MagicItem, "bag-of-holding".into()))
            );
        });
    }

    #[gpui::test]
    fn z_restores_the_slot_drained_by_the_last_cast(cx: &mut TestAppContext) {
        use blackletter_types::sheet::meter::Meter;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        // Seed the state a cast leaves behind: one spent slot + the
        // remembered meter name.
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.meters.meters.insert(
                    "spell_slot_1".into(),
                    Meter {
                        name: "spell_slot_1".into(),
                        slot_number: 1,
                        spent: 1,
                        ..Default::default()
                    },
                );
            });
            v.last_cast_slot = Some("spell_slot_1".into());
        });
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.meters.meters["spell_slot_1"].spent, 0);
        });
        // A second z has nothing to undo but must not panic.
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
    }

    #[gpui::test]
    fn z_in_spells_restores_the_cursors_level_slot(cx: &mut TestAppContext) {
        use blackletter_types::sheet::meter::Meter;
        use blackletter_types::sheet::spells::Spell;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        // A level-1 spell on the sheet, one spent L1 slot, and a
        // remembered L2 meter: z on the L1 row must restore L1 (the
        // cursor's section), not the remembered L2 (user bug
        // 2026-12-13: z restored the LAST cast regardless of section).
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                let sp = Spell {
                    name: "Magic Missile".into(),
                    level: 1,
                    ..Default::default()
                };
                c.spells.spells.insert("Magic Missile".into(), sp);
                c.meters.meters.insert(
                    "spell_slot_1".into(),
                    Meter {
                        name: "spell_slot_1".into(),
                        slot_number: 1,
                        spent: 1,
                        ..Default::default()
                    },
                );
                c.meters.meters.insert(
                    "spell_slot_2".into(),
                    Meter {
                        name: "spell_slot_2".into(),
                        slot_number: 1,
                        spent: 1,
                        ..Default::default()
                    },
                );
            });
            v.last_cast_slot = Some("spell_slot_2".into());
        });
        // Walk to the Spells section (Basic..Spells = 4 gates).
        cx.simulate_keystrokes(window.into(), "] ] ] ]");
        cx.run_until_parked();
        // Cursor on the first spell row (row 0 is the L1 spell).
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.meters.meters["spell_slot_1"].spent, 0, "L1 restored");
            assert_eq!(c.meters.meters["spell_slot_2"].spent, 1, "L2 untouched");
        });
    }

    #[gpui::test]
    fn purse_plus_minus_nudge_the_selected_coin(cx: &mut TestAppContext) {
        // Regression (user bug 2026-12-13): +/- did nothing on the
        // Purse tab — on_level_up's section whitelist predated the
        // section and fell through to "+ does nothing on this tab".
        use blackletter_types::sheet::purse::Purse;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| v.doc.edit(|c| c.purse = Purse::from_gold(10)));
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
        cx.run_until_parked();
        // Down to the gp row (pp, gp), then nudge.
        cx.simulate_keystrokes(window.into(), "j + + -");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.gp, 11, "+ + - on the gp row: 10 -> 11");
            assert_eq!(p.pp, 0, "the cursor is on gp, not pp");
        });
    }

    #[gpui::test]
    fn purse_spend_breaks_a_coin_with_smart_change(cx: &mut TestAppContext) {
        use blackletter_types::sheet::purse::Purse;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| v.doc.edit(|c| c.purse = Purse::from_gold(1)));
        // Walk to the Purse tab (Basic..Purse = 6 gates).
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section), Section::Purse);
        // Spend 1 sp (10 cp): the gp breaks, change comes back in
        // silver (the user's smart-change ruling).
        cx.simulate_keystrokes(window.into(), "x 1s enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.gp, 0);
            assert_eq!(p.sp, 9, "smart change: 9 sp, not 90 cp");
            assert_eq!(p.ledger.last().unwrap().note, "Spent");
        });
        // Spend more than the purse holds: refused, nothing moves.
        cx.simulate_keystrokes(window.into(), "x 5g enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.sp, 9, "a refused payment pays nothing");
        });
    }

    #[gpui::test]
    fn purse_break_consolidate_and_gem_sale(cx: &mut TestAppContext) {
        use blackletter_types::sheet::purse::{Coin, Purse};
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.purse = Purse {
                    gp: 2,
                    sp: 145,
                    ..Default::default()
                };
                c.purse.add_treasure("Bloodstone", 2, 50 * 100);
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
        cx.run_until_parked();
        // Row 3 = sp: space breaks one silver into ten copper.
        cx.simulate_keystrokes(window.into(), "j j j space");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.sp, 144);
            assert_eq!(p.cp, 10, "one sp broke into ten cp");
        });
        // c consolidates every full stack.
        cx.simulate_keystrokes(window.into(), "c");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            // Full cascade: 10 cp -> 1 sp; 145 sp -> 14 gp + 5 sp;
            // 16 gp -> 1 pp + 6 gp. Breaking never changed the value.
            assert_eq!(p.pp, 1);
            assert_eq!(p.gp, 6);
            assert_eq!(p.sp, 5);
            assert_eq!(p.cp, 0);
            assert_eq!(p.total_cp(), 2 * 100 + 145 * 10, "value preserved");
        });
        // Walk to the Bloodstone row (5 coins + header row index 5 is
        // the first gem) and sell one with s.
        cx.simulate_keystrokes(window.into(), "j j");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "s");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.treasures.len(), 1);
            assert_eq!(p.gp, 56, "50 gp credited onto the 6 gp held");
            assert_eq!(p.ledger.last().unwrap().note, "Sold 1x Bloodstone");
        });
        let _ = Coin::Gp;
    }

    #[gpui::test]
    fn dice_tray_rolls_all_kinds(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        // Attack with advantage: "a" opens the prompt, "a" marks adv.
        cx.simulate_keystrokes(window.into(), "a a enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert_eq!(log.len(), 1, "{log:?}");
        // NB: a natural 20 appends " CRIT!" after the (adv) marker, so
        // match the marker with contains, not ends_with (flaky otherwise).
        assert!(
            log[0].starts_with("attack ") && log[0].contains("(adv)"),
            "{log:?}"
        );
        // Save.
        cx.simulate_keystrokes(window.into(), "v d e x enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert!(
            log.last().is_some_and(|l| l.starts_with("Dex save")),
            "{log:?}"
        );
        // Check by skill prefix.
        cx.simulate_keystrokes(window.into(), "c p e r enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert!(
            log.last()
                .is_some_and(|l| l.starts_with("Perception check")),
            "{log:?}"
        );
        // Damage expression with a type: resisted/vulnerable/no effect.
        cx.simulate_keystrokes(window.into(), "x 2 d 6 enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert!(log.last().is_some_and(|l| l.starts_with("2d6:")), "{log:?}");
        assert_eq!(log.len(), 4);
    }

    #[gpui::test]
    fn inventory_add_equip_and_quantity(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ]"); // Inventory
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Inventory);
        // Row 0 is the add-item row on an empty inventory.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d a g g e r enter");
        cx.run_until_parked();
        let items = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .inventory
                .0
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert_eq!(items, vec!["dagger".to_string()]);
        // +/- adjusts quantity; - back to zero removes.
        cx.simulate_keystrokes(window.into(), "+");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.inventory.0["dagger"].quantity),
            2
        );
        // space on the item equips it.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).doc().character.inventory.0["dagger"].equipped));
        cx.simulate_keystrokes(window.into(), "- -");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).doc().character.inventory.0.is_empty()));
    }

    #[gpui::test]
    fn massive_overflow_kills_instantly(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        // Default sheet: 10 max HP. 30 damage -> overflow 20 >= 10: dead.
        cx.simulate_keystrokes(window.into(), "d 3 0 enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).doc().character.is_dead()));
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            0
        );
        // Undo revives the whole event.
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        assert!(!cx.read(|cx| view.read(cx).doc().character.is_dead()));
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            10
        );
    }

    #[gpui::test]
    fn combat_hit_dice_and_death_saves(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        // Damage down to 4/10, then spend the single d10 hit die.
        cx.simulate_keystrokes(window.into(), "d 4 enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            6
        );
        // Add 5 temp HP, apply 6 damage, health should be 6 (prev test) - 1 and temp HP should be zero
        cx.simulate_keystrokes(window.into(), "j j + + + + +");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d 6 enter");
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            5
        );
        assert_eq!(cx.read(|cx| view.read(cx).doc().character.health.bonus), 0);
        // Row 8 = spend hit die (j x6 from row 2).
        cx.simulate_keystrokes(window.into(), "j j j j j j");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 8);
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let (hp, dice) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.health.current, c.classes.classes[0].healing_die_remaining)
        });
        assert!(hp > 5, "hit die healed ({hp})");
        assert_eq!(dice, 0, "the L1 die is spent");
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.classes.classes[0].healing_die_remaining),
            0,
            "no dice left to spend"
        );
        // z on the hit-die row refunds the last die and takes back the
        // heal (user bug 2026-12-13: the tooltip promised this, it
        // never worked).
        let healed_hp = cx.read(|cx| view.read(cx).doc().character.health.current);
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        let (hp2, dice2) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.health.current, c.classes.classes[0].healing_die_remaining)
        });
        assert_eq!(dice2, 1, "the die comes back");
        assert!(
            hp2 < healed_hp,
            "the heal is taken back ({hp2} < {healed_hp})"
        );
        // Row 9 = death save roll. While standing (HP > 0) the roll is
        // REFUSED (2026-11-29: the engine resets pips at HP > 0, which
        // looked like a flip-flopping counter), so pips stay at zero.
        cx.simulate_keystrokes(window.into(), "j");
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(
                c.death_saves.successes + c.death_saves.failures,
                0,
                "no pips from a death save rolled while standing"
            );
            assert!(c.health.current > 0, "the refused roll changed nothing");
        });
        // Down at 0 HP: the roll records a pip (or a nat 20 revives, or
        // a third success stabilizes — any of those is consistent).
        view.update(cx, |v, _| v.doc.edit(|c| c.health.current = 0));
        let hp_before = cx.read(|cx| view.read(cx).doc().character.health.current);
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let (ds, hp_after) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.death_saves, c.health.current)
        });
        // RNG branches: a pip is recorded; a nat 20 revives (regain 1 HP,
        // pips reset) or stabilizes — both leave no pips behind, so ANY HP
        // change and `stable` are accepted alternates (flaky-proof).
        assert!(
            ds.successes + ds.failures > 0 || ds.stable || hp_after != hp_before,
            "a save was recorded, a nat 20 moved HP, or stabilized"
        );
        cx.simulate_keystrokes(window.into(), "S"); // shift-S long rest
        cx.run_until_parked();
        let ds = cx.read(|cx| view.read(cx).doc().character.death_saves);
        assert_eq!(
            ds.successes + ds.failures,
            0,
            "long rest clears death saves"
        );
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.classes.classes[0].healing_die_remaining),
            1,
            "long rest regains the spent die"
        );
    }

    #[gpui::test]
    fn conditions_add_tick_and_remove(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]"); // Conditions
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Conditions);
        // Row 0 is Blinded in the picker: apply it, then set a 2-round timer.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 0);
        assert!(cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .iter()
                .any(|c| c.kind.to_string() == "Blinded")
        }));
        cx.simulate_keystrokes(window.into(), "+ +");
        cx.run_until_parked();
        // Two ticks expire it; the third tick would leave nothing to remove.
        cx.simulate_keystrokes(window.into(), "t t");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view
                .read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .is_empty()),
            "expired conditions are removed by tick_conditions"
        );
        // Space again removes the condition.
        cx.simulate_keystrokes(window.into(), "space t");
        cx.run_until_parked();
        assert!(cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .iter()
                .any(|c| c.kind.to_string() == "Blinded")
        }));
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .is_empty()
        }));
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

    // ---- SRD pickers (plan Task 4.2) ----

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

    #[gpui::test]
    fn spell_picker_adds_a_spell_via_the_conversion(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).picker.is_some()),
            "/ opens the spell picker"
        );
        cx.simulate_input(window.into(), "water walk");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let spells = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .spells
                .spells
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert!(
            spells.iter().any(|s| s == "Water Walk"),
            "Water Walk must be in the spellbook: {spells:?}"
        );
        assert!(
            cx.read(|cx| view.read(cx).picker.is_none()),
            "picker dismisses after picking"
        );
    }

    #[gpui::test]
    fn shift_r_swaps_a_clockwork_table_spell(cx: &mut TestAppContext) {
        // Blessing of the Clockwork in the sheet: `R` on an expanded-
        // table spell opens a picker of legal same-level replacements,
        // trades the spells, and RECORDS the swap so later retroactive
        // table grants (level-up) never resurrect the traded-away one.
        // The pack fixture lives in a throwaway temp dir the test owns.
        let dir =
            std::env::temp_dir().join(format!("blackletter-swap-pack-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Subclasses.json"),
            r#"[{"index":"clockwork-soul","name":"Clockwork Soul","class":{"index":"warlock","name":"Warlock","url":"/api/2014/classes/warlock"},"subclass_flavor":"Otherworldly Patron","desc":["probe"],"spells":[{"prerequisites":[{"index":"level-1","name":"Level 1","type":"level"}],"spell":{"index":"burning-hands","name":"Burning Hands","url":""}},{"prerequisites":[{"index":"level-1","name":"Level 1","type":"level"}],"spell":{"index":"command","name":"Command","url":""}}],"url":""}]"#,
        )
        .unwrap();
        let mut raw = test_corpus_owned();
        raw.merge_dir(&dir).expect("swap pack merges");
        std::fs::remove_dir_all(&dir).ok();
        let corpus = Arc::new(raw);
        let (window, root) = open_sheet_with(cx, Some(corpus.clone()));
        let view = sheet(cx, &root);
        // Seat the character as a Clockwork Soul warlock with the table
        // spells granted (the level-up flow's own grant call).
        view.update(cx, |v, _| {
            v.doc.edit(move |c| {
                c.classes.classes[0].set_class("warlock");
                c.classes.classes[0].set_level(2);
                c.classes.classes[0].subclass = "clockwork-soul".into();
                let _ = c.grant_subclass_spells(&corpus, "clockwork-soul", 2);
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        let row = cx.read(|cx| {
            view.read(cx)
                .spell_rows()
                .iter()
                .position(|(n, _)| n == "Burning Hands")
                .expect("table spell on the sheet")
        });
        view.update(cx, |v, _| v.sel = row);
        cx.simulate_keystrokes(window.into(), "shift-r");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).picker.is_some()),
            "R opens the replacement picker on a table spell"
        );
        let rows = cx.read(|cx| {
            view.read(cx)
                .picker
                .as_ref()
                .unwrap()
                .read(cx)
                .row_indexes()
        });
        assert!(
            rows.iter().any(|r| r == "expeditious-retreat"),
            "legal L1 transmutation wizard-list spell offered: {rows:?}"
        );
        assert!(
            !rows.iter().any(|r| r == "command"),
            "already-learned spells stay out of the replacement list"
        );
        assert!(
            !rows.iter().any(|r| r == "fireball"),
            "wrong-level spells stay out"
        );
        cx.simulate_input(window.into(), "expeditious");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let (spells, swaps) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.spells.spells.keys().cloned().collect::<Vec<_>>(),
                c.expanded_swaps.clone(),
            )
        });
        assert!(
            spells.iter().any(|s| s == "Expeditious Retreat"),
            "replacement learned: {spells:?}"
        );
        assert!(
            !spells.iter().any(|s| s == "Burning Hands"),
            "table spell traded away: {spells:?}"
        );
        assert_eq!(
            swaps,
            vec![blackletter_types::sheet::ExpandedSwap {
                from: "Burning Hands".into(),
                to: "expeditious-retreat".into(),
            }],
            "the swap is recorded on the sheet"
        );
    }

    #[gpui::test]
    fn the_custom_form_adds_a_spell_to_the_library(cx: &mut TestAppContext) {
        // Task 4.3 slice C: `n` opens the add-menu, ctrl-s lands the entry
        // in the library entity (and, with a path configured, on disk).
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "n");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).form.is_some()),
            "n opens the custom-entry form in the Spells section"
        );
        // enter edits the name row; type; enter commits; ctrl-s saves.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "Moonfire Bolt");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter ctrl-s");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).form.is_none()),
            "form dismisses after saving"
        );
        let spells = cx.read(|cx| {
            root.read(cx)
                .library()
                .read(cx)
                .spells
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert_eq!(spells, vec!["Moonfire Bolt"], "library holds the new spell");
        // And it shows up in the picker straight away.
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "moonfire");
        cx.run_until_parked();
        let rows = cx.read(|cx| {
            view.read(cx)
                .picker
                .as_ref()
                .map(|p| p.read(cx).row_indexes())
                .unwrap_or_default()
        });
        assert_eq!(rows, vec!["custom:Moonfire Bolt"]);
    }

    #[gpui::test]
    fn the_library_file_caches_added_content(cx: &mut TestAppContext) {
        // The user's rule: anything added is cached and shows up in future
        // sessions. Drive the form with a real library path in a temp dir.
        let dir = std::env::temp_dir().join(format!("bl_form_lib_{}", std::process::id()));
        let path = dir.join("nested/library.json");
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            crate::autosave::Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                Some(path.clone()),
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        let root = window.root(cx).unwrap();
        let _ = window.update(cx, |view, window, cx| view.ensure_sheet(window, cx));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "Ember Lance");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter ctrl-s");
        cx.run_until_parked();
        let back = Library::load(&path).expect("library file was written");
        assert!(
            back.spells.contains_key("Ember Lance"),
            "the add is cached on disk"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = view;
    }

    #[gpui::test]
    fn a_library_spell_flows_through_the_picker(cx: &mut TestAppContext) {
        // Task 4.3: custom content rides the same picker as SRD content.
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        root.update(cx, |root, cx| {
            root.library().update(cx, |lib, _| {
                lib.spells.insert(
                    "Moonfire Bolt".into(),
                    blackletter_types::sheet::spells::Spell {
                        name: "Moonfire Bolt".into(),
                        level: 4,
                        ..Default::default()
                    },
                );
            });
        });
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "moonfire");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let spells = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .spells
                .spells
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert!(
            spells.iter().any(|s| s == "Moonfire Bolt"),
            "library spell must land in the spellbook: {spells:?}"
        );
    }

    #[gpui::test]
    fn race_picker_sets_typed_race_fields_from_the_srd(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "/"); // Basic -> race
        cx.run_until_parked();
        cx.simulate_input(window.into(), "dwarf");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let race = cx.read(|cx| view.read(cx).doc().character.race.clone());
        let race = race.expect("race set from the picker");
        assert_eq!(race.name, "Dwarf");
        assert_eq!(race.speed, Some(25));
        assert!(
            race.ability_bonuses
                .iter()
                .any(|b| b.score == Score::Con && b.bonus == 2),
            "Dwarf carries its typed CON bonus"
        );
    }

    #[gpui::test]
    fn picker_escape_cancels_without_touching_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "dwarf");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).picker.is_none()));
        // The fresh sheet's default Elf race is untouched (no Dwarf import).
        assert_eq!(
            cx.read(|cx| {
                view.read(cx)
                    .doc()
                    .character
                    .race
                    .as_ref()
                    .map(|r| r.name.clone())
            }),
            Some("Elf".to_string())
        );
        // Focus returns to the sheet: a sheet chord still works.
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Abilities);
    }

    #[gpui::test]
    fn inventory_picker_adds_an_srd_item(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ]"); // Inventory
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "flail");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let items = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .inventory
                .0
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert!(items.iter().any(|i| i == "Flail"), "items: {items:?}");
    }

    // ---- live-bug pass 2026-11-29 ----

    #[gpui::test]
    fn feature_charges_spend_and_z_restores(cx: &mut TestAppContext) {
        use blackletter_types::feature::{Effect, Feature};
        use blackletter_types::meter::{Meter, RestoreTime};
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.meters.meters.insert(
                    "test_charge".into(),
                    Meter::new(
                        "test_charge".into(),
                        2,
                        RestoreTime {
                            short_rest: true,
                            long_rest: true,
                        },
                    ),
                );
                c.features.inner.push(Feature {
                    roll_triggers: Vec::new(),
                    name: "Test Charge".into(),
                    source: None,
                    effects: vec![Effect::Meter(c.meters.meters["test_charge"].clone())],
                });
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ]"); // Features
        cx.run_until_parked();
        // Row 0 = Test Charge: space spends one charge.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
            1,
            "space spends a charge"
        );
        // z restores the charge just spent (mirrors the Spells tab).
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
            0,
            "z restores the last spent charge"
        );
        // A second z has nothing left to restore (one restore per spend).
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
            0,
            "z does not over-restore"
        );
    }

    #[gpui::test]
    fn level_up_only_opens_from_the_basic_tab(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "=");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(
                v.levelup.is_none(),
                "no level-up screen opens from another tab"
            );
            assert_eq!(
                v.doc.character.classes[0].get_level(),
                1,
                "no silent level bump outside Basic"
            );
        });
    }

    #[gpui::test]
    fn manual_death_saves_on_the_combat_rows(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        // Row 11: successes via +.
        cx.simulate_keystrokes(window.into(), "j j j j j j j j j j j");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 11);
        cx.simulate_keystrokes(window.into(), "+ +");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.death_saves.successes),
            2,
            "+/- sets successes manually"
        );
        // Row 12: failures via +.
        cx.simulate_keystrokes(window.into(), "j +");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.death_saves.failures),
            1,
            "+/- sets failures manually"
        );
        // Row 13: space toggles stable.
        cx.simulate_keystrokes(window.into(), "j space");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.death_saves.stable),
            "space toggles stable"
        );
        // A third success on row 11 auto-stabilizes.
        cx.simulate_keystrokes(window.into(), "k k +");
        cx.run_until_parked();
        cx.read(|cx| {
            let ds = &view.read(cx).doc().character.death_saves;
            assert_eq!(ds.successes, 3);
            assert!(ds.stable, "three successes stabilize");
        });
        // Undo walks every manual change back.
        cx.simulate_keystrokes(window.into(), "ctrl-z ctrl-z ctrl-z ctrl-z ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let ds = &view.read(cx).doc().character.death_saves;
            assert_eq!(ds.successes, 0);
            assert_eq!(ds.failures, 0);
            assert!(!ds.stable);
        });
    }

    #[gpui::test]
    fn d_removes_a_known_spell(cx: &mut TestAppContext) {
        use blackletter_types::spells::Spell;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.spells.spells.insert(
                    "shield".into(),
                    Spell {
                        name: "shield".into(),
                        level: 1,
                        ..Default::default()
                    },
                );
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        // No slot meters on this sheet (no casting class), so row 0 is
        // the spell row. One D arms, the second removes.
        cx.simulate_keystrokes(window.into(), "shift-d");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view
                .read(cx)
                .doc()
                .character
                .spells
                .spells
                .contains_key("shield")),
            "one D only arms"
        );
        cx.simulate_keystrokes(window.into(), "shift-d");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.spells.spells.is_empty()),
            "the second D removes the spell"
        );
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view
                .read(cx)
                .doc()
                .character
                .spells
                .spells
                .contains_key("shield")),
            "undo restores it"
        );
    }

    #[gpui::test]
    fn conditions_fold_out_their_descriptions(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]"); // Conditions
        cx.run_until_parked();
        // Applying a condition stores the SRD text on it (fold-out source).
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let desc = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .iter()
                .find(|c| c.kind.to_string() == "Blinded")
                .map(|c| c.desc.clone())
                .unwrap_or_default()
        });
        assert!(desc.contains("can't see"), "SRD text stored: {desc:?}");
        // enter folds the description out (and back).
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).expanded),
            Some((Section::Conditions, 0))
        );
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).expanded), None);
    }

    /// The companion steppers are a pair, and the choice keys walk both
    /// ways: `-` wounds, `=` heals, `t`/`T` cycle the caster's runtime
    /// choice forward and back, `u`/`z` spend and restore the
    /// companion's own charge.
    #[gpui::test]
    fn companion_keys_wound_heal_and_cycle_both_ways(cx: &mut TestAppContext) {
        use blackletter_types::database::companion::{
            ActionKind, DatabaseCompanion, StatTerm, SummonRule,
        };
        use blackletter_types::database::reference::Reference;
        use blackletter_types::sheet::companion::Companion;
        use blackletter_types::sheet::meter::Meter;

        let mut corpus = test_corpus_owned();
        corpus.companions.push(DatabaseCompanion {
            index: "gym-spirit".into(),
            name: "Gym Spirit".into(),
            class: Reference {
                index: "wizard".into(),
                name: "Wizard".into(),
                url: String::new(),
            },
            level: 1,
            size: "Tiny".into(),
            creature_type: "beast".into(),
            spirit_choice: true,
            ac: vec![StatTerm::Flat(11)],
            hp: vec![StatTerm::Flat(10)],
            summon: Some(SummonRule {
                action: ActionKind::Bonus,
                range_ft: 30,
                meter: Some("Summon Spirit".into()),
                ..Default::default()
            }),
            meters: vec![Meter::new("Summon Spirit".into(), 1, Default::default())],
            ..Default::default()
        });
        corpus.build_indexes();
        let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                let mut k = Companion {
                    index: "gym-spirit".into(),
                    name: "Gym Spirit".into(),
                    owner_class: "wizard".into(),
                    summoned: true,
                    ..Default::default()
                };
                k.meters.meters.insert(
                    "Summon Spirit".into(),
                    Meter::new("Summon Spirit".into(), 1, Default::default()),
                );
                c.companions.companions.push(k);
            });
            v.section = Section::Companions;
            v.sel = 0;
        });
        let state = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let k = &view.read(cx).doc().character.companions.companions[0];
                (
                    k.damage_taken,
                    k.spirit_type.clone(),
                    k.meters.meters["Summon Spirit"].spent,
                )
            })
        };
        assert_eq!(state(cx), (0, None, 0), "fresh row");
        cx.simulate_keystrokes(window.into(), "- -");
        cx.run_until_parked();
        assert_eq!(state(cx).0, 2, "`-` wounds");
        cx.simulate_keystrokes(window.into(), "=");
        cx.run_until_parked();
        assert_eq!(state(cx), (1, None, 0), "`=` heals");
        cx.simulate_keystrokes(window.into(), "t");
        cx.run_until_parked();
        assert_eq!(state(cx).1.as_deref(), Some("Celestial"), "`t` steps up");
        cx.simulate_keystrokes(window.into(), "shift-t shift-t");
        cx.run_until_parked();
        assert_eq!(
            state(cx).1.as_deref(),
            Some("Fiend"),
            "`T` walks the list backwards"
        );
        cx.simulate_keystrokes(window.into(), "u");
        cx.run_until_parked();
        assert_eq!(state(cx).2, 1, "`u` spends the charge");
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        assert_eq!(state(cx).2, 0, "`z` restores it");
    }

    /// g / G reshape a spell-granted minion through the forms open to
    /// this caster, in both directions.
    #[gpui::test]
    fn g_and_shift_g_cycle_the_summoned_form(cx: &mut TestAppContext) {
        use blackletter_types::database::companion::{DatabaseCompanion, StatTerm};
        use blackletter_types::database::reference::Reference;
        use blackletter_types::sheet::class::{Class, Level};
        use blackletter_types::sheet::companion::Companion;

        let mut corpus = test_corpus_owned();
        for (ix, nm) in [("gym-form-a", "Form A"), ("gym-form-b", "Form B")] {
            corpus.companions.push(DatabaseCompanion {
                index: ix.into(),
                name: nm.into(),
                class: Reference {
                    index: "wizard".into(),
                    name: "Wizard".into(),
                    url: String::new(),
                },
                level: 1,
                spell: Some("find-familiar".into()),
                size: "Tiny".into(),
                creature_type: "beast".into(),
                ac: vec![StatTerm::Flat(11)],
                hp: vec![StatTerm::Flat(10)],
                ..Default::default()
            });
        }
        corpus.build_indexes();
        let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.classes.classes.push(Class::new(Level(1), "wizard"));
                c.sync_spell_slots();
                c.companions.companions.push(Companion {
                    index: "gym-form-a".into(),
                    name: "Form A".into(),
                    owner_class: "wizard".into(),
                    spell: Some("find-familiar".into()),
                    summoned: true,
                    ..Default::default()
                });
            });
            v.section = Section::Companions;
            v.sel = 0;
        });
        let held = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                view.read(cx).doc().character.companions.companions[0]
                    .index
                    .clone()
            })
        };
        cx.simulate_keystrokes(window.into(), "g");
        cx.run_until_parked();
        assert_eq!(held(cx), "gym-form-b", "`g` adopts the next form");
        cx.simulate_keystrokes(window.into(), "shift-g");
        cx.run_until_parked();
        assert_eq!(held(cx), "gym-form-a", "`G` walks back");
    }

    /// `w` on a companion row lands on the monster block the sheet is
    /// standing in, not on the companion row's display name.
    #[gpui::test]
    fn w_on_a_companion_row_opens_its_monster_block(cx: &mut TestAppContext) {
        use blackletter_types::database::companion::{DatabaseCompanion, StatBlock, StatTerm};
        use blackletter_types::database::reference::Reference;
        use blackletter_types::sheet::companion::Companion;

        let mut corpus = test_corpus_owned();
        corpus.companions.push(DatabaseCompanion {
            index: "gym-zombie".into(),
            name: "Gym Zombie".into(),
            class: Reference {
                index: "wizard".into(),
                name: "Wizard".into(),
                url: String::new(),
            },
            level: 3,
            spell: Some("animate-dead".into()),
            stat_block: StatBlock::Monster("zombie".into()),
            ac: vec![StatTerm::Flat(8)],
            hp: vec![StatTerm::Flat(22)],
            ..Default::default()
        });
        corpus.build_indexes();
        let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.companions.companions.push(Companion {
                    index: "gym-zombie".into(),
                    name: "Gym Zombie".into(),
                    owner_class: "wizard".into(),
                    spell: Some("animate-dead".into()),
                    summoned: true,
                    ..Default::default()
                });
            });
            v.section = Section::Companions;
            v.sel = 0;
        });
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(root.read(cx).mode(), Mode::Wiki);
            let wiki = root.read(cx).wiki().expect("wiki built").read(cx);
            assert_eq!(
                wiki.selected_entry(),
                Some((WikiKind::Monster, "zombie".into())),
                "the SRD Zombie block, not \"Gym Zombie\""
            );
        });
    }
}
